//! `zoekt-simple mirror gitea` (Zoekt cmd/zoekt-mirror-gitea).

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::LazyLock;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC};

use super::clone::{
    ArchiveState, CloneError, CloneOutcome, CloneUrl, ForkState, GitSettings, Privacy,
};
use super::delete::{DeleteError, MirroredRepos};
use super::dest::DestDir;
use super::filter::{Admission, Filter, FilterError};
use super::page::NextPage;
use super::selection::ArchivedRepos;
use crate::bare_repo::BareRepo;
use crate::clean_path::CleanPath;
use crate::secret::{ApiAuth, Secret};

/// Go's default User-Agent; the Gitea SDK sets none.
const USER_AGENT: &str = "Go-http-client/1.1";

/// Bytes Go's `url.PathEscape` leaves alone besides ASCII alphanumerics.
const PATH_SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~')
    .remove(b'$')
    .remove(b'&')
    .remove(b'+')
    .remove(b':')
    .remove(b'=')
    .remove(b'@');

/// hashicorp/go-version's version syntax, as the Gitea SDK parses it.
static VERSION: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(concat!(
        r"^v?([0-9]+(\.[0-9]+)*?)",
        r"(-([0-9]+[0-9A-Za-z\-~]*(\.[0-9A-Za-z\-~]+)*)|(-?([A-Za-z\-~]+[0-9A-Za-z\-~]*(\.[0-9A-Za-z\-~]+)*)))?",
        r"(\+([0-9A-Za-z\-~]+(\.[0-9A-Za-z\-~]+)*))?$",
    ))
    .expect("the version pattern is a valid regex")
});

#[derive(Debug, clap::Args)]
pub struct GiteaArgs {
    #[arg(long, value_name = "DIR", help = "destination directory")]
    dest: DestDir,
    #[arg(
        long,
        value_name = "URL",
        default_value = "https://gitea.com/",
        help = "Gitea url. If not set gitea.com will be used as the host."
    )]
    url: String,
    #[arg(long, value_name = "ORG", help = "organization to mirror")]
    org: Option<String>,
    #[arg(long, value_name = "USER", help = "user to mirror")]
    user: Option<String>,
    #[arg(
        long,
        value_name = "FILE",
        value_parser = clap::builder::TypedValueParser::map(clap::builder::OsStringValueParser::new(), PathBuf::from),
        default_value_os_t = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default().join(".gitea-token"),
        help = "file holding API token."
    )]
    token: PathBuf,
    #[arg(long, help = "also mirror forks.")]
    forks: bool,
    #[arg(long, help = "delete missing repos")]
    delete: bool,
    #[arg(
        long,
        value_name = "REGEXP",
        help = "only clone repos whose name matches the given regexp."
    )]
    name: Option<String>,
    #[arg(
        long,
        value_name = "REGEXP",
        help = "don't mirror repos whose names match this regexp."
    )]
    exclude: Option<String>,
    #[arg(
        long = "topic",
        value_name = "TOPIC",
        help = "only clone repos whose have one of given topics. You can add multiple topics by setting this more than once."
    )]
    topics: Vec<String>,
    #[arg(
        long = "exclude-topic",
        value_name = "TOPIC",
        help = "don't clone repos whose have one of given topics. You can add multiple topics by setting this more than once."
    )]
    exclude_topics: Vec<String>,
    #[arg(long, help = "mirror only projects that are not archived")]
    no_archived: bool,
}

/// A Gitea user or organization id; 0 searches every owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Deserialize)]
#[serde(transparent)]
struct GiteaOwnerId(i64);

#[derive(Debug, Clone, serde::Deserialize)]
struct GiteaOwner {
    id: GiteaOwnerId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InternalRepo {
    Internal,
    External,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GiteaRepoView {
    name: String,
    full_name: String,
    html_url: String,
    clone_url: String,
    fork: ForkState,
    archive: ArchiveState,
    privacy: Privacy,
    internal: InternalRepo,
    stars_count: i64,
    watchers_count: i64,
    forks_count: i64,
}

#[derive(Debug, Clone)]
struct GiteaClient {
    http: reqwest::Client,
    base: String,
    auth: ApiAuth,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct GiteaSearchResponse {
    #[serde(default)]
    data: Vec<GiteaRepo>,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct GiteaRepo {
    name: String,
    full_name: String,
    html_url: String,
    clone_url: String,
    #[serde(default)]
    fork: bool,
    #[serde(default)]
    archived: bool,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    internal: bool,
    #[serde(default)]
    stars_count: i64,
    #[serde(default)]
    watchers_count: i64,
    #[serde(default)]
    forks_count: i64,
}

/// The `/version` reply the SDK reads when the client is created.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
struct GiteaServerVersion {
    version: String,
}

#[derive(Debug, thiserror::Error)]
pub enum GiteaError {
    #[error("--org or --user is required when the host is gitea.com")]
    MissingOwner,
    #[error(transparent)]
    CreateDir(std::io::Error),
    #[error(transparent)]
    ReadToken(std::io::Error),
    #[error("GET {url:?}")]
    Request { url: String, source: reqwest::Error },
    #[error("GET {url:?} returned {status}")]
    Status {
        url: String,
        status: reqwest::StatusCode,
    },
    #[error("unsupported gitea server version {version:?} (need 1.11.0 or newer)")]
    UnsupportedVersion { version: String },
    #[error(transparent)]
    Url(#[from] zoekt_index::GoUrlError),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error("clone repositories")]
    Clone(#[from] CloneError),
    #[error("delete repositories")]
    Delete(#[from] DeleteError),
}

impl GiteaArgs {
    pub async fn run(self) -> Result<(), GiteaError> {
        let org = self.org.as_deref().unwrap_or("");
        let user = self.user.as_deref().unwrap_or("");
        if self.url.is_empty() && org.is_empty() && user.is_empty() {
            return Err(GiteaError::MissingOwner);
        }
        // Go joins dest with an empty host: repositories land directly
        // under --dest.
        let dest_dir = self.dest.join("");
        std::fs::create_dir_all(&dest_dir).map_err(GiteaError::CreateDir)?;

        let auth = if self.token.as_os_str().is_empty() {
            ApiAuth::Anonymous
        } else {
            ApiAuth::Token(Secret::read_trimmed(&self.token).map_err(GiteaError::ReadToken)?)
        };
        let client = GiteaClient::new(&self.url, auth);
        client.check_version().await?;

        let archived = if self.no_archived {
            ArchivedRepos::Exclude
        } else {
            ArchivedRepos::Include
        };
        let owner = if !org.is_empty() {
            tracing::info!("fetch repos for org: {org}");
            client.org_id(org).await?
        } else if !user.is_empty() {
            tracing::info!("fetch repos for user: {user}");
            client.user_id(user).await?
        } else {
            tracing::info!("no user or org specified, cloning all repos.");
            GiteaOwnerId(0)
        };
        let mut repos = client.owner_repos(owner, archived).await?;

        if !self.forks {
            repos.retain(|repo| repo.fork != ForkState::Fork);
        }
        let filter = Filter::new(
            self.name.as_deref().unwrap_or(""),
            self.exclude.as_deref().unwrap_or(""),
        )?;
        repos.retain(|repo| {
            let admitted = filter.include(&repo.name) == Admission::Admitted;
            if !admitted {
                tracing::info!("{}", repo.name);
            }
            admitted
        });

        for repo in &repos {
            let settings = repo.settings()?;
            tracing::info!("cloning {}", repo.html_url);
            let name: CleanPath = std::iter::once(repo.full_name.as_str()).collect();
            let outcome = BareRepo::clone_from_url(
                &dest_dir,
                &name,
                &CloneUrl::from(repo.clone_url.clone()),
                &settings,
            )
            .await?;
            if let CloneOutcome::Cloned(dest) | CloneOutcome::Reconfigured(dest) = outcome {
                println!("{}", dest.dir());
            }
        }

        if self.delete {
            // Go deleteStaleRepos(dest, filter, repos, *org+*user).
            let Some(first) = repos.first() else {
                return Ok(());
            };
            let prefix = first
                .html_url
                .parse::<zoekt_index::GoUrl>()?
                .with_path(format!("{org}{user}"));
            let mut keep = HashSet::new();
            for repo in &repos {
                let url = repo.html_url.parse::<zoekt_index::GoUrl>()?;
                let path = format!("{}.git", url.path());
                keep.insert(
                    [url.host(), path.as_str()]
                        .into_iter()
                        .collect::<CleanPath>(),
                );
            }
            MirroredRepos::new(&self.dest, &prefix).delete_stale(&keep, &filter)?;
        }
        Ok(())
    }
}

impl GiteaClient {
    fn new(url: &str, auth: ApiAuth) -> GiteaClient {
        GiteaClient {
            http: reqwest::Client::new(),
            base: url.strip_suffix('/').unwrap_or(url).to_owned(),
            auth,
        }
    }

    /// Go SDK NewClient: the server must report a version that parses and
    /// is at least 1.11.0.
    async fn check_version(&self) -> Result<(), GiteaError> {
        let (reply, _): (GiteaServerVersion, _) = self.get("/version").await?;
        let version = reply.version;
        let Some(captures) = VERSION.captures(&version) else {
            return Err(GiteaError::UnsupportedVersion { version });
        };
        let mut segments: Vec<i64> = Vec::new();
        for segment in captures.get(1).map_or("", |m| m.as_str()).split('.') {
            match segment.parse() {
                Ok(number) => segments.push(number),
                Err(_) => return Err(GiteaError::UnsupportedVersion { version }),
            }
        }
        let prerelease = captures
            .get(7)
            .or_else(|| captures.get(4))
            .is_some_and(|m| !m.as_str().is_empty());
        let minimum = [1i64, 11, 0];
        let width = segments.len().max(minimum.len());
        let ordering = (0..width)
            .map(|i| {
                let ours = segments.get(i).copied().unwrap_or(0);
                let theirs = minimum.get(i).copied().unwrap_or(0);
                ours.cmp(&theirs)
            })
            .find(|ordering| ordering.is_ne())
            .unwrap_or(if prerelease {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            });
        if ordering.is_lt() {
            return Err(GiteaError::UnsupportedVersion { version });
        }
        Ok(())
    }

    /// GET /orgs/{org} (path-escaped) for the owner id.
    async fn org_id(&self, org: &str) -> Result<GiteaOwnerId, GiteaError> {
        let path = format!(
            "/orgs/{}",
            percent_encoding::utf8_percent_encode(org, PATH_SEGMENT)
        );
        let (owner, _): (GiteaOwner, _) = self.get(&path).await?;
        Ok(owner.id)
    }

    /// GET /users/{user} (path-escaped) for the owner id.
    async fn user_id(&self, user: &str) -> Result<GiteaOwnerId, GiteaError> {
        let path = format!(
            "/users/{}",
            percent_encoding::utf8_percent_encode(user, PATH_SEGMENT)
        );
        let (owner, _): (GiteaOwner, _) = self.get(&path).await?;
        Ok(owner.id)
    }

    /// Go searchRepos: every search page until an empty or last page,
    /// dropping archived repositories when they are excluded.
    async fn owner_repos(
        &self,
        owner: GiteaOwnerId,
        archived: ArchivedRepos,
    ) -> Result<Vec<GiteaRepoView>, GiteaError> {
        let mut all = Vec::new();
        let mut page = 0;
        loop {
            let (repos, next) = self.search_page(owner, page).await?;
            if repos.is_empty() {
                break;
            }
            all.extend(repos.into_iter().filter(|repo| {
                archived == ArchivedRepos::Include || repo.archive != ArchiveState::Archived
            }));
            match next {
                NextPage::Page(next) => page = next,
                NextPage::Last => break,
            }
        }
        Ok(all)
    }

    /// GET /repos/search for one page (page 0 means 1; the SDK sends
    /// limit=0, so the server's default page size applies).
    async fn search_page(
        &self,
        owner: GiteaOwnerId,
        page: u32,
    ) -> Result<(Vec<GiteaRepoView>, NextPage), GiteaError> {
        let page = page.max(1);
        let mut values: Vec<(String, String)> = Vec::new();
        if owner.0 > 0 {
            values.push(("exclusive".to_owned(), "true".to_owned()));
        }
        values.push(("limit".to_owned(), "0".to_owned()));
        values.push(("page".to_owned(), page.to_string()));
        if owner.0 > 0 {
            values.push(("uid".to_owned(), owner.0.to_string()));
        }
        let query = values
            .into_iter()
            .collect::<zoekt_index::QueryValues>()
            .to_string();
        let (response, next): (GiteaSearchResponse, _) =
            self.get(&format!("/repos/search?{query}")).await?;
        Ok((
            response.data.into_iter().map(GiteaRepoView::from).collect(),
            next,
        ))
    }

    /// One SDK API call: GET `{base}/api/v1{path}`, non-2xx is an error, the
    /// next page comes from the Link header (the SDK's parseLinkHeader).
    async fn get<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
    ) -> Result<(T, NextPage), GiteaError> {
        let url = format!("{}/api/v1{path}", self.base);
        let mut request = self
            .http
            .get(&url)
            .header(reqwest::header::USER_AGENT, USER_AGENT);
        if let ApiAuth::Token(token) = &self.auth
            && !token.expose().is_empty()
        {
            request = request.header(
                reqwest::header::AUTHORIZATION,
                format!("token {}", token.expose()),
            );
        }
        let response = request.send().await.map_err(|source| GiteaError::Request {
            url: url.clone(),
            source,
        })?;
        let status = response.status();
        if !status.is_success() {
            return Err(GiteaError::Status { url, status });
        }
        let mut next = NextPage::Last;
        if let Some(link) = response
            .headers()
            .get(reqwest::header::LINK)
            .and_then(|value| value.to_str().ok())
        {
            for entry in link.split(',') {
                let Some((href, param)) = entry.split_once(';') else {
                    continue;
                };
                let href = href.trim_matches(|c| c == ' ' || c == '<' || c == '>');
                let Some((key, value)) = param.trim().split_once('=') else {
                    continue;
                };
                if key != "rel" {
                    continue;
                }
                if href.parse::<zoekt_index::GoUrl>().is_err() {
                    continue;
                }
                let raw_query = href
                    .split_once('#')
                    .map_or(href, |(before, _)| before)
                    .split_once('?')
                    .map_or("", |(_, query)| query);
                let query = zoekt_index::QueryValues::from(raw_query);
                let page = query.get("page");
                if page.is_empty() {
                    continue;
                }
                if value.trim_matches('"') == "next" {
                    next = match page.parse::<u32>() {
                        Ok(page) if page > 0 => NextPage::Page(page),
                        _ => NextPage::Last,
                    };
                }
            }
        }
        let body = response
            .json()
            .await
            .map_err(|source| GiteaError::Request { url, source })?;
        Ok((body, next))
    }
}

impl GiteaRepoView {
    /// The zoekt.* settings Go's cloneRepos writes, quirks included:
    /// subscribers repeat the watcher count, and zoekt.public is "1" for
    /// private or internal repositories.
    fn settings(&self) -> Result<GitSettings, zoekt_index::GoUrlError> {
        let url = self.html_url.parse::<zoekt_index::GoUrl>()?;
        let mut settings = GitSettings::default();
        settings.set("zoekt.web-url-type", "gitea".to_owned());
        settings.set("zoekt.web-url", self.html_url.clone());
        let name: CleanPath = [url.hostname(), self.full_name.as_str()]
            .into_iter()
            .collect();
        settings.set("zoekt.name", name.as_str().to_owned());
        settings.set("zoekt.gitea-stars", self.stars_count.to_string());
        settings.set("zoekt.gitea-watchers", self.watchers_count.to_string());
        settings.set("zoekt.gitea-subscribers", self.watchers_count.to_string());
        settings.set("zoekt.gitea-forks", self.forks_count.to_string());
        settings.set_archived(self.archive);
        settings.set_fork(self.fork);
        let hidden = self.privacy == Privacy::Private || self.internal == InternalRepo::Internal;
        settings.set_privacy(if hidden {
            Privacy::Public
        } else {
            Privacy::Private
        });
        Ok(settings)
    }
}

impl From<GiteaRepo> for GiteaRepoView {
    fn from(repo: GiteaRepo) -> GiteaRepoView {
        GiteaRepoView {
            name: repo.name,
            full_name: repo.full_name,
            html_url: repo.html_url,
            clone_url: repo.clone_url,
            fork: if repo.fork {
                ForkState::Fork
            } else {
                ForkState::Source
            },
            archive: if repo.archived {
                ArchiveState::Archived
            } else {
                ArchiveState::Active
            },
            privacy: if repo.private {
                Privacy::Private
            } else {
                Privacy::Public
            },
            internal: if repo.internal {
                InternalRepo::Internal
            } else {
                InternalRepo::External
            },
            stars_count: repo.stars_count,
            watchers_count: repo.watchers_count,
            forks_count: repo.forks_count,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeHost, Reply};

    #[derive(Debug, clap::Parser)]
    struct Cli {
        #[command(flatten)]
        args: GiteaArgs,
    }

    fn args(argv: &[&str]) -> GiteaArgs {
        <Cli as clap::Parser>::try_parse_from(
            ["gitea", "--dest", "/data"]
                .into_iter()
                .chain(argv.iter().copied()),
        )
        .expect("parses")
        .args
    }

    fn repo_json(name: &str, archived: bool) -> String {
        format!(
            r#"{{"name":"{name}","full_name":"acme/{name}","html_url":"https://gitea.example.com/acme/{name}","clone_url":"https://gitea.example.com/acme/{name}.git","archived":{archived}}}"#
        )
    }

    fn expected(pairs: &[(&'static str, &str)]) -> GitSettings {
        let mut settings = GitSettings::default();
        for (key, value) in pairs {
            settings.set(key, (*value).to_owned());
        }
        settings
    }

    #[test]
    fn parses_a_search_result_repository() {
        let response: GiteaSearchResponse = serde_json::from_str(
            r#"{"ok":true,"data":[{"name":"w","full_name":"acme/w","html_url":"https://gitea.example.com/acme/w","clone_url":"https://gitea.example.com/acme/w.git","fork":true,"archived":true,"private":true,"internal":true,"stars_count":3,"watchers_count":4,"forks_count":5}]}"#,
        )
        .expect("parses");
        let views: Vec<GiteaRepoView> =
            response.data.into_iter().map(GiteaRepoView::from).collect();
        assert_eq!(
            views,
            [GiteaRepoView {
                name: "w".to_owned(),
                full_name: "acme/w".to_owned(),
                html_url: "https://gitea.example.com/acme/w".to_owned(),
                clone_url: "https://gitea.example.com/acme/w.git".to_owned(),
                fork: ForkState::Fork,
                archive: ArchiveState::Archived,
                privacy: Privacy::Private,
                internal: InternalRepo::Internal,
                stars_count: 3,
                watchers_count: 4,
                forks_count: 5,
            }]
        );
    }

    #[test]
    fn search_response_without_data_is_empty() {
        let response: GiteaSearchResponse = serde_json::from_str("{}").expect("parses");
        assert!(response.data.is_empty());
    }

    #[test]
    fn settings_repeat_watchers_as_subscribers() {
        let mut repo = GiteaRepoView::from(
            serde_json::from_str::<GiteaRepo>(&repo_json("w", false)).expect("parses"),
        );
        repo.watchers_count = 7;
        repo.stars_count = 2;
        repo.forks_count = 1;
        assert_eq!(
            repo.settings().expect("settings"),
            expected(&[
                ("zoekt.archived", "0"),
                ("zoekt.fork", "0"),
                ("zoekt.gitea-forks", "1"),
                ("zoekt.gitea-stars", "2"),
                ("zoekt.gitea-subscribers", "7"),
                ("zoekt.gitea-watchers", "7"),
                ("zoekt.name", "gitea.example.com/acme/w"),
                ("zoekt.public", "0"),
                ("zoekt.web-url", "https://gitea.example.com/acme/w"),
                ("zoekt.web-url-type", "gitea"),
            ])
        );
    }

    #[test]
    fn settings_mark_private_or_internal_repos_public_like_go() {
        let public = |privacy: Privacy, internal: InternalRepo| {
            let mut repo = GiteaRepoView::from(
                serde_json::from_str::<GiteaRepo>(&repo_json("w", true)).expect("parses"),
            );
            repo.privacy = privacy;
            repo.internal = internal;
            let mut want = expected(&[
                ("zoekt.archived", "1"),
                ("zoekt.fork", "0"),
                ("zoekt.gitea-forks", "0"),
                ("zoekt.gitea-stars", "0"),
                ("zoekt.gitea-subscribers", "0"),
                ("zoekt.gitea-watchers", "0"),
                ("zoekt.name", "gitea.example.com/acme/w"),
                ("zoekt.web-url", "https://gitea.example.com/acme/w"),
                ("zoekt.web-url-type", "gitea"),
            ]);
            let settings = repo.settings().expect("settings");
            for flag in ["0", "1"] {
                want.set("zoekt.public", flag.to_owned());
                if settings == want {
                    return flag;
                }
            }
            panic!("unexpected settings {settings:?}");
        };
        assert_eq!(public(Privacy::Public, InternalRepo::External), "0");
        assert_eq!(public(Privacy::Private, InternalRepo::External), "1");
        assert_eq!(public(Privacy::Public, InternalRepo::Internal), "1");
        assert_eq!(public(Privacy::Private, InternalRepo::Internal), "1");
    }

    #[test]
    fn settings_reject_an_unparseable_web_url() {
        let mut repo = GiteaRepoView::from(
            serde_json::from_str::<GiteaRepo>(&repo_json("w", false)).expect("parses"),
        );
        repo.html_url = "://bad".to_owned();
        assert!(repo.settings().is_err());
    }

    #[test]
    fn client_base_drops_one_trailing_slash() {
        assert_eq!(
            GiteaClient::new("https://gitea.com/", ApiAuth::Anonymous).base,
            "https://gitea.com"
        );
        assert_eq!(
            GiteaClient::new("https://gitea.com", ApiAuth::Anonymous).base,
            "https://gitea.com"
        );
    }

    #[test]
    fn url_defaults_to_gitea_com() {
        assert_eq!(args(&[]).url, "https://gitea.com/");
    }

    #[tokio::test]
    async fn run_without_url_or_owner_is_refused() {
        let result = args(&["--url", ""]).run().await;
        assert!(
            matches!(result, Err(GiteaError::MissingOwner)),
            "{result:?}"
        );
    }

    async fn version_check(version: &str) -> Result<(), GiteaError> {
        let host = FakeHost::start(vec![(
            "/api/v1/version",
            Reply::ok(&format!(r#"{{"version":"{version}"}}"#)),
        )])
        .await;
        GiteaClient::new(&host.base, ApiAuth::Anonymous)
            .check_version()
            .await
    }

    #[tokio::test]
    async fn accepts_server_versions_from_1_11_0() {
        for version in [
            "1.11.0",
            "v1.11.0",
            "1.11",
            "1.21.3",
            "2.0.0",
            "1.11.0+dev-12-gabc",
            "1.12.0-rc1",
        ] {
            assert!(version_check(version).await.is_ok(), "{version}");
        }
    }

    #[tokio::test]
    async fn rejects_older_prerelease_or_unparseable_versions() {
        for version in ["1.10.9", "1.11.0-rc1", "0.9", "", "development", "1.x"] {
            match version_check(version).await {
                Err(GiteaError::UnsupportedVersion { version: got }) => {
                    assert_eq!(got, version)
                }
                other => panic!("{version}: unexpected {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn owner_ids_are_looked_up_with_escaped_names() {
        let host = FakeHost::start(vec![
            (
                "/api/v1/orgs/my%20org%2Fx",
                Reply::ok(r#"{"id":12,"name":"x"}"#),
            ),
            ("/api/v1/users/b@b", Reply::ok(r#"{"id":34}"#)),
        ])
        .await;
        let client = GiteaClient::new(&host.base, ApiAuth::Anonymous);
        assert_eq!(
            client.org_id("my org/x").await.expect("org"),
            GiteaOwnerId(12)
        );
        assert_eq!(client.user_id("b@b").await.expect("user"), GiteaOwnerId(34));
    }

    #[tokio::test]
    async fn search_pages_until_the_last_and_drops_excluded_archives() {
        let host = FakeHost::start(vec![
            (
                "/api/v1/repos/search?exclusive=true&limit=0&page=1&uid=9",
                Reply {
                    status: 200,
                    headers: vec![(
                        "link",
                        r#"<https://gitea.example.com/api/v1/repos/search?page=2&uid=9>; rel="next", <https://gitea.example.com/api/v1/repos/search?page=2>; rel="last""#.to_owned(),
                    )],
                    body: format!(r#"{{"data":[{},{}]}}"#, repo_json("a", false), repo_json("b", true)),
                },
            ),
            (
                "/api/v1/repos/search?exclusive=true&limit=0&page=2&uid=9",
                Reply::ok(&format!(r#"{{"data":[{}]}}"#, repo_json("c", false))),
            ),
        ])
        .await;
        let client = GiteaClient::new(&host.base, ApiAuth::Token(Secret::from("tk".to_owned())));
        let names = |repos: Vec<GiteaRepoView>| -> Vec<String> {
            repos.into_iter().map(|repo| repo.name).collect()
        };
        assert_eq!(
            names(
                client
                    .owner_repos(GiteaOwnerId(9), ArchivedRepos::Exclude)
                    .await
                    .expect("repos")
            ),
            ["a", "c"]
        );
        assert_eq!(
            names(
                client
                    .owner_repos(GiteaOwnerId(9), ArchivedRepos::Include)
                    .await
                    .expect("repos")
            ),
            ["a", "b", "c"]
        );
        assert_eq!(host.header(0, "authorization"), "token tk");
        assert_eq!(host.header(0, "user-agent"), USER_AGENT);
    }

    #[tokio::test]
    async fn search_without_owner_is_not_exclusive_and_stops_at_an_empty_page() {
        let host = FakeHost::start(vec![
            (
                "/api/v1/repos/search?limit=0&page=1",
                Reply {
                    status: 200,
                    headers: vec![(
                        "link",
                        "<https://g/api/v1/repos/search?page=2>; rel=next".to_owned(),
                    )],
                    body: format!(r#"{{"data":[{}]}}"#, repo_json("a", false)),
                },
            ),
            (
                "/api/v1/repos/search?limit=0&page=2",
                Reply::ok(r#"{"data":[]}"#),
            ),
        ])
        .await;
        let client = GiteaClient::new(&host.base, ApiAuth::Token(Secret::from(String::new())));
        let repos = client
            .owner_repos(GiteaOwnerId(0), ArchivedRepos::Include)
            .await
            .expect("repos");
        assert_eq!(repos.len(), 1);
        assert_eq!(
            host.targets(),
            [
                "/api/v1/repos/search?limit=0&page=1",
                "/api/v1/repos/search?limit=0&page=2"
            ]
        );
        assert_eq!(host.header(0, "authorization"), "");
    }

    async fn next_page(link: &str) -> NextPage {
        let host = FakeHost::start(vec![(
            "/api/v1/repos/search?limit=0&page=1",
            Reply {
                status: 200,
                headers: vec![("link", link.to_owned())],
                body: format!(r#"{{"data":[{}]}}"#, repo_json("a", false)),
            },
        )])
        .await;
        GiteaClient::new(&host.base, ApiAuth::Anonymous)
            .search_page(GiteaOwnerId(0), 0)
            .await
            .expect("page")
            .1
    }

    #[tokio::test]
    async fn links_without_a_usable_next_page_end_the_search() {
        for link in [
            r#"<https://g/x?page=2>; rel="prev""#,
            r#"<https://g/x?limit=2>; rel="next""#,
            r#"<https://g/x?page=0>; rel="next""#,
            r#"<https://g/x?page=two>; rel="next""#,
            r#"<https://g/x?page=2>; title="next""#,
            r#"<https://g/x?page=2>"#,
        ] {
            assert_eq!(next_page(link).await, NextPage::Last, "{link}");
        }
        assert_eq!(
            next_page(r#"<https://g/x?page=4>; rel="next""#).await,
            NextPage::Page(4)
        );
    }

    #[tokio::test]
    async fn error_status_is_reported_with_the_url() {
        let host = FakeHost::start(Vec::new()).await;
        match GiteaClient::new(&host.base, ApiAuth::Anonymous)
            .user_id("ghost")
            .await
        {
            Err(GiteaError::Status { url, status }) => {
                assert_eq!(url, format!("{}/api/v1/users/ghost", host.base));
                assert_eq!(status, reqwest::StatusCode::NOT_FOUND);
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
