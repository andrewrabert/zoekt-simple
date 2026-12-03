//! `zoekt-simple mirror bitbucket-server` (Zoekt
//! cmd/zoekt-mirror-bitbucket-server).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use super::clone::{CloneError, CloneOutcome, CloneUrl, GitSettings};
use super::delete::{DeleteError, MirroredRepos};
use super::dest::DestDir;
use super::filter::{Admission, Filter, FilterError};
use crate::bare_repo::BareRepo;
use crate::clean_path::CleanPath;
use crate::secret::Secret;

/// go-bitbucket-v1's default User-Agent.
const USER_AGENT: &str = "go-bitbucket/1.0.0/go";

/// Repositories requested per page.
const PAGE_LIMIT: u32 = 1000;

#[derive(Debug, clap::Args)]
pub struct BitbucketServerArgs {
    #[arg(long, value_name = "DIR", help = "destination directory")]
    dest: DestDir,
    #[arg(long, value_name = "URL", help = "BitBucket Server url")]
    url: Option<String>,
    #[arg(long, help = "disables TLS verification")]
    disable_tls: bool,
    #[arg(
        long,
        value_name = "FILE",
        value_parser = clap::builder::TypedValueParser::map(clap::builder::OsStringValueParser::new(), PathBuf::from),
        default_value = ".bitbucket-credentials",
        help = "file holding BitBucket Server credentials"
    )]
    credentials: PathBuf,
    #[arg(long, value_name = "PROJECT", help = "project to mirror")]
    project: Option<String>,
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
        long = "type",
        value_name = "TYPE",
        help = "only clone repos whose type matches the given string. Type can be either NORMAl or PERSONAL. Clones projects of both types if not set."
    )]
    project_type: Option<ProjectType>,
}

/// A Bitbucket Server project type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProjectType {
    Normal,
    Personal,
}

/// Which repositories to list: every one, or one project's.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ProjectScope {
    All,
    Key(String),
}

/// Whether HTTPS certificates are verified.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TlsVerification {
    #[default]
    Verify,
    Skip,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum HttpCloneLink {
    Found(CloneUrl),
    Missing,
}

#[derive(Debug, Clone)]
struct BitbucketCredentials {
    username: String,
    password: Secret,
}

#[derive(Debug, Clone)]
struct BitbucketClient {
    http: reqwest::Client,
    api_base: zoekt_index::GoUrl,
    credentials: BitbucketCredentials,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct BitbucketPage {
    #[serde(default)]
    values: Vec<BitbucketRepo>,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct BitbucketRepo {
    slug: String,
    project: BitbucketProject,
    links: BitbucketLinks,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct BitbucketProject {
    key: String,
    #[serde(rename = "type", default)]
    kind: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct BitbucketLinks {
    #[serde(default)]
    clone: Vec<BitbucketLink>,
    #[serde(rename = "self", default)]
    self_links: Vec<BitbucketLink>,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct BitbucketLink {
    #[serde(default)]
    href: String,
    #[serde(default)]
    name: String,
}

#[derive(Debug, thiserror::Error)]
pub enum BitbucketServerError {
    #[error("must set --url")]
    MissingUrl,
    #[error("must set --credentials")]
    MissingCredentials,
    #[error(transparent)]
    Url(#[from] zoekt_index::GoUrlError),
    #[error(transparent)]
    CreateDir(std::io::Error),
    #[error(transparent)]
    ReadCredentials(std::io::Error),
    #[error(transparent)]
    Request(reqwest::Error),
    #[error("GET {url:?} returned {status}")]
    Status {
        url: String,
        status: reqwest::StatusCode,
    },
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error("clone repositories")]
    Clone(#[from] CloneError),
    #[error("delete repositories")]
    Delete(#[from] DeleteError),
}

impl BitbucketServerArgs {
    pub async fn run(self) -> Result<(), BitbucketServerError> {
        let url = self
            .url
            .as_deref()
            .filter(|url| !url.is_empty())
            .ok_or(BitbucketServerError::MissingUrl)?;
        let root = url.parse::<zoekt_index::GoUrl>()?;
        let dest_dir = self.dest.join(root.host());
        std::fs::create_dir_all(&dest_dir).map_err(BitbucketServerError::CreateDir)?;

        if self.credentials.as_os_str().is_empty() {
            return Err(BitbucketServerError::MissingCredentials);
        }
        let credentials = BitbucketCredentials::read(&self.credentials)?;
        let password = credentials.password.clone();
        let tls = if self.disable_tls {
            TlsVerification::Skip
        } else {
            TlsVerification::Verify
        };
        let client = BitbucketClient::new(&root, credentials, tls)?;
        let scope = match self.project.as_deref() {
            Some(project) if !project.is_empty() => ProjectScope::Key(project.to_owned()),
            _ => ProjectScope::All,
        };
        let mut repos = client.repos(&scope).await?;

        let filter = Filter::new(
            self.name.as_deref().unwrap_or(""),
            self.exclude.as_deref().unwrap_or(""),
        )?;
        repos.retain(|repo| {
            filter.include(&repo.slug) == Admission::Admitted
                && self
                    .project_type
                    .is_none_or(|kind| repo.project.kind == kind.as_str())
        });

        for repo in &repos {
            let name: CleanPath = [repo.project.key.as_str(), repo.slug.as_str()]
                .into_iter()
                .collect();
            let settings = repo.settings(root.host());
            if let HttpCloneLink::Found(clone_url) = repo.https_clone_url(&password) {
                let outcome =
                    BareRepo::clone_from_url(&dest_dir, &name, &clone_url, &settings).await?;
                if let CloneOutcome::Cloned(dest) | CloneOutcome::Reconfigured(dest) = outcome {
                    println!("{}", dest.dir());
                }
            }
        }

        if self.delete {
            let Some(first) = repos.first() else {
                return Ok(());
            };
            let base = first
                .links
                .self_links
                .first()
                .map_or("", |link| link.href.as_str());
            let prefix = base.parse::<zoekt_index::GoUrl>()?.with_path(String::new());
            let keep: HashSet<CleanPath> = repos
                .iter()
                .map(|repo| {
                    let slug = format!("{}.git", repo.slug);
                    [prefix.host(), repo.project.key.as_str(), slug.as_str()]
                        .into_iter()
                        .collect()
                })
                .collect();
            MirroredRepos::new(&self.dest, &prefix).delete_stale(&keep, &filter)?;
        }
        Ok(())
    }
}

impl ProjectType {
    fn as_str(self) -> &'static str {
        match self {
            ProjectType::Normal => "NORMAL",
            ProjectType::Personal => "PERSONAL",
        }
    }
}

impl BitbucketCredentials {
    /// The first two whitespace-separated fields of the file: username and
    /// password.
    fn read(path: &Path) -> Result<BitbucketCredentials, BitbucketServerError> {
        let content = std::fs::read(path).map_err(BitbucketServerError::ReadCredentials)?;
        let text = String::from_utf8_lossy(&content);
        let mut fields = text.split_whitespace();
        match (fields.next(), fields.next()) {
            (Some(username), Some(password)) => Ok(BitbucketCredentials {
                username: username.to_owned(),
                password: Secret::from(password.to_owned()),
            }),
            _ => Err(BitbucketServerError::ReadCredentials(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("{}: expected a username and a password", path.display()),
            ))),
        }
    }
}

impl BitbucketClient {
    /// The REST API under "/rest" of the root URL, with basic auth, a
    /// 120 second deadline and optionally no certificate verification.
    fn new(
        root: &zoekt_index::GoUrl,
        credentials: BitbucketCredentials,
        tls: TlsVerification,
    ) -> Result<BitbucketClient, BitbucketServerError> {
        let api_base = root.resolve_reference(&"/rest".parse()?);
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(120))
            .tls_danger_accept_invalid_certs(tls == TlsVerification::Skip)
            .build()
            .map_err(BitbucketServerError::Request)?;
        Ok(BitbucketClient {
            http,
            api_base,
            credentials,
        })
    }

    /// Every page (start += 1000) until an empty one.
    async fn repos(
        &self,
        project: &ProjectScope,
    ) -> Result<Vec<BitbucketRepo>, BitbucketServerError> {
        let mut all = Vec::new();
        let mut start = 0;
        loop {
            let repos = self.page(project, start).await?;
            if repos.is_empty() {
                break;
            }
            start += PAGE_LIMIT;
            all.extend(repos);
        }
        Ok(all)
    }

    /// GET /api/1.0/repos or /api/1.0/projects/{key}/repos.
    async fn page(
        &self,
        project: &ProjectScope,
        start: u32,
    ) -> Result<Vec<BitbucketRepo>, BitbucketServerError> {
        let path = match project {
            ProjectScope::All => "/api/1.0/repos".to_owned(),
            ProjectScope::Key(key) => format!("/api/1.0/projects/{key}/repos"),
        };
        let url = format!("{}{path}?limit={PAGE_LIMIT}&start={start}", self.api_base);
        let response = self
            .http
            .get(&url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .basic_auth(
                &self.credentials.username,
                Some(self.credentials.password.expose()),
            )
            .send()
            .await
            .map_err(BitbucketServerError::Request)?;
        let status = response.status();
        if status.as_u16() >= 300 {
            return Err(BitbucketServerError::Status { url, status });
        }
        let page: BitbucketPage = response
            .json()
            .await
            .map_err(BitbucketServerError::Request)?;
        Ok(page.values)
    }
}

impl BitbucketRepo {
    /// The "http" clone link with the password put in after the user name;
    /// the last such link wins.
    fn https_clone_url(&self, password: &Secret) -> HttpCloneLink {
        let mut found = HttpCloneLink::Missing;
        for link in &self.links.clone {
            if link.name != "http" {
                continue;
            }
            // Go splits on every "@" and keeps only the first two parts.
            let mut parts = link.href.split('@');
            if let (Some(before), Some(after)) = (parts.next(), parts.next()) {
                found = HttpCloneLink::Found(CloneUrl::from(format!(
                    "{before}:{}@{after}",
                    password.expose()
                )));
            }
        }
        found
    }

    fn settings(&self, host: &str) -> GitSettings {
        let mut settings = GitSettings::default();
        settings.set("zoekt.web-url-type", "bitbucket-server".to_owned());
        settings.set(
            "zoekt.web-url",
            self.links
                .self_links
                .first()
                .map_or_else(String::new, |link| link.href.clone()),
        );
        let name: CleanPath = [host, self.project.key.as_str(), self.slug.as_str()]
            .into_iter()
            .collect();
        settings.set("zoekt.name", name.as_str().to_owned());
        settings
    }
}

impl FromStr for ProjectType {
    type Err = String;

    fn from_str(kind: &str) -> Result<ProjectType, String> {
        match kind {
            "NORMAL" => Ok(ProjectType::Normal),
            "PERSONAL" => Ok(ProjectType::Personal),
            _ => Err("type should be either NORMAL or PERSONAL".to_owned()),
        }
    }
}
