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
                zoekt_index::go_json::from_slice(&body).map_err(DiscoverOrgsError::Parse)?;
            if page_orgs.is_empty() {
                break;
            }
            orgs.extend(page_orgs.into_iter().map(|org| org.login));
            page += 1;
        }
        Ok(orgs)
    }
}
