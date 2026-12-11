//! Go discoverGitHubOrgs: the organizations the token's user belongs to.

use super::credential::{CredentialError, ResolvedCredential};
use super::mirror_entry::GitHubMirror;

#[derive(Debug, serde::Deserialize)]
struct GitHubOrg {
    login: String,
}

#[derive(Debug, thiserror::Error)]
pub enum DiscoverOrgsError {
    #[error("resolve token")]
    Credential(#[source] CredentialError),
    #[error("discover_orgs requires a token")]
    MissingToken,
    #[error("GET {url:?}")]
    Request { url: String, source: reqwest::Error },
    #[error("GET {url:?} returned {status}")]
    Status {
        url: String,
        status: reqwest::StatusCode,
    },
    #[error("parse organizations response")]
    Parse(#[source] serde_json::Error),
}

impl GitHubMirror {
    /// Pages through `/user/orgs` (100 per page) until an empty page, on
    /// github.com or on the GitHub Enterprise instance at `url`.
    pub(crate) async fn discover_orgs(&self) -> Result<Vec<String>, DiscoverOrgsError> {
        let api_base = if self.url.is_empty() {
            "https://api.github.com".to_owned()
        } else {
            format!("{}/api/v3", self.url.trim_end_matches('/'))
        };
        let token = match self
            .token
            .resolve()
            .map_err(DiscoverOrgsError::Credential)?
        {
            ResolvedCredential::Secret(token) => token,
            ResolvedCredential::Empty => return Err(DiscoverOrgsError::MissingToken),
        };
        let http = reqwest::Client::new();
        let mut orgs = Vec::new();
        let mut page = 1u32;
        loop {
            let url = format!("{api_base}/user/orgs?per_page=100&page={page}");
            let response = http
                .get(&url)
                .header(reqwest::header::USER_AGENT, "Go-http-client/1.1")
                .header(
                    reqwest::header::AUTHORIZATION,
                    format!("token {}", token.expose()),
                )
                .send()
                .await
                .map_err(|source| DiscoverOrgsError::Request {
                    url: url.clone(),
                    source,
                })?;
            let status = response.status();
            // Go ignores body read errors here (body, _ := io.ReadAll).
            let body = response.bytes().await.unwrap_or_default();
            if status != reqwest::StatusCode::OK {
                return Err(DiscoverOrgsError::Status { url, status });
            }
            let page_orgs: Vec<GitHubOrg> =
                serde_json::from_slice(&body).map_err(DiscoverOrgsError::Parse)?;
            if page_orgs.is_empty() {
                break;
            }
            orgs.extend(page_orgs.into_iter().map(|org| org.login));
            page += 1;
        }
        Ok(orgs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::config::mirror_entry::MirrorSource;
    use crate::config::yaml::ConfigYaml;
    use crate::test_support::{FakeHost, Reply};

    fn github(yaml: &str) -> GitHubMirror {
        let parsed: ConfigYaml = serde_norway::from_str(yaml).expect("parses");
        let mut mirrors = Config::try_from(parsed).expect("converts").mirrors;
        match mirrors.remove(0).0 {
            MirrorSource::GitHub(github) => github,
            other => panic!("expected GitHub, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn discovery_without_a_token_is_refused() {
        let result = github("mirrors:\n  - github: {discover_orgs: true}\n")
            .discover_orgs()
            .await;
        assert!(
            matches!(result, Err(DiscoverOrgsError::MissingToken)),
            "{result:?}"
        );
    }

    #[tokio::test]
    async fn discovery_with_unreadable_token_is_a_credential_error() {
        let result =
            github("mirrors:\n  - github: {token: \"file:///nonexistent/zoekt-simple/token\"}\n")
                .discover_orgs()
                .await;
        assert!(
            matches!(result, Err(DiscoverOrgsError::Credential(_))),
            "{result:?}"
        );
    }

    #[tokio::test]
    async fn discovery_pages_through_user_orgs_until_an_empty_page() {
        let host = FakeHost::start(vec![
            (
                "/api/v3/user/orgs?per_page=100&page=1",
                Reply::ok(r#"[{"login":"a"},{"login":"b","id":7}]"#),
            ),
            (
                "/api/v3/user/orgs?per_page=100&page=2",
                Reply::ok(r#"[{"login":"c"}]"#),
            ),
            ("/api/v3/user/orgs?per_page=100&page=3", Reply::ok("[]")),
        ])
        .await;

        let orgs = github(&format!(
            "mirrors:\n  - github: {{url: \"{}/\", token: t0k}}\n",
            host.base
        ))
        .discover_orgs()
        .await
        .expect("discovers");
        assert_eq!(orgs, ["a", "b", "c"]);
        assert_eq!(host.targets().len(), 3);
        for index in 0..3 {
            assert_eq!(host.header(index, "authorization"), "token t0k");
        }
    }

    #[tokio::test]
    async fn discovery_reports_a_non_ok_status() {
        let host = FakeHost::start(vec![(
            "/api/v3/user/orgs?per_page=100&page=1",
            Reply {
                status: 401,
                headers: Vec::new(),
                body: String::new(),
            },
        )])
        .await;

        let result = github(&format!(
            "mirrors:\n  - github: {{url: \"{}\", token: t}}\n",
            host.base
        ))
        .discover_orgs()
        .await;
        match result {
            Err(DiscoverOrgsError::Status { url, status }) => {
                assert_eq!(
                    url,
                    format!("{}/api/v3/user/orgs?per_page=100&page=1", host.base)
                );
                assert_eq!(status, reqwest::StatusCode::UNAUTHORIZED);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn discovery_reports_an_unparseable_page() {
        let host = FakeHost::start(vec![(
            "/api/v3/user/orgs?per_page=100&page=1",
            Reply::ok(r#"{"not": "a list"}"#),
        )])
        .await;

        let result = github(&format!(
            "mirrors:\n  - github: {{url: \"{}\", token: t}}\n",
            host.base
        ))
        .discover_orgs()
        .await;
        assert!(
            matches!(result, Err(DiscoverOrgsError::Parse(_))),
            "{result:?}"
        );
    }
}
