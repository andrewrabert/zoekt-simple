//! `zoekt-simple mirror gerrit` (Zoekt cmd/zoekt-mirror-gerrit).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::str::FromStr;

use md5::Digest as _;

use super::clone::{
    ArchiveState, CloneError, CloneOutcome, CloneUrl, GitSettings, Privacy, RemoteConfigError,
};
use super::delete::{DeleteError, MirroredRepos};
use super::dest::DestDir;
use super::filter::{Admission, Filter, FilterError};
use crate::bare_repo::BareRepo;
use crate::clean_path::CleanPath;

/// Go's default User-Agent; go-gerrit sets none.
const USER_AGENT: &str = "Go-http-client/1.1";

/// The XSSI guard Gerrit puts before every JSON reply.
const MAGIC_PREFIX: &[u8] = b")]}'\n";

#[derive(Debug, clap::Args)]
pub struct GerritArgs {
    #[arg(long, value_name = "DIR", help = "destination directory")]
    dest: DestDir,
    #[arg(
        long,
        value_name = "REGEXP",
        help = "only clone repos whose name matches the regexp."
    )]
    name: Option<String>,
    #[arg(
        long,
        value_name = "FORMAT",
        default_value = "qualified",
        help = "the format of the local repo name in zoekt (valid values: qualified, project)"
    )]
    repo_name_format: RepoNameFormat,
    #[arg(
        long,
        value_name = "REGEXP",
        help = "don't mirror repos whose names match this regexp."
    )]
    exclude: Option<String>,
    #[arg(long, help = "delete missing repos")]
    delete: bool,
    #[arg(long, help = "fetch gerrit meta/config branch")]
    fetch_meta_config: bool,
    #[arg(
        long,
        value_name = "FILE",
        value_parser = clap::builder::TypedValueParser::map(clap::builder::OsStringValueParser::new(), PathBuf::from),
        help = "path to a file containing http credentials stored like 'user:password'."
    )]
    http_credentials: Option<PathBuf>,
    #[arg(long, help = "mirror only active projects")]
    active: bool,
    #[arg(value_name = "URL", help = "Gerrit root URL")]
    url: zoekt_index::GoUrl,
}

/// Whether `refs/meta/config` is fetched as the `meta-config` branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum MetaConfig {
    #[default]
    Skip,
    Fetch,
}

/// Whether only ACTIVE projects are mirrored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ProjectStateScope {
    #[default]
    All,
    ActiveOnly,
}

/// How zoekt.name is formed: host/path of the clone URL, or the project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RepoNameFormat {
    Qualified,
    Project,
}

#[derive(Debug, Clone)]
struct GerritClient {
    http: reqwest::Client,
    root: zoekt_index::GoUrl,
    /// The root without credentials, ending in a slash.
    base: String,
    auth: GerritAuth,
}

/// How go-gerrit authenticates API calls. With credentials it tries digest,
/// then basic, then cookie auth, and keeps the first that GET accounts/self
/// accepts.
#[derive(Debug, Clone)]
enum GerritAuth {
    Anonymous,
    Digest(GerritCredentials),
    Basic(GerritCredentials),
    Cookie(GerritCredentials),
}

/// A username and password, or a cookie name and value.
#[derive(Debug, Clone)]
struct GerritCredentials {
    name: String,
    secret: String,
}

/// Whether the server accepted one authentication method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthCheck {
    Accepted,
    Rejected,
}

/// Why a Gerrit API request could not be sent.
#[derive(Debug, thiserror::Error)]
pub enum GerritRequestError {
    #[error(transparent)]
    Transport(#[from] reqwest::Error),
    #[error(transparent)]
    Digest(#[from] DigestError),
}

/// Why go-gerrit could not answer a digest challenge.
#[derive(Debug, thiserror::Error)]
pub enum DigestError {
    #[error("WWW-Authenticate header is missing")]
    HeaderMissing,
    #[error("WWW-Authenticate header is invalid")]
    HeaderInvalid,
    #[error("WWW-Authenticate header type is not Digest")]
    NotDigest,
    #[error("algorithm not implemented: {0}")]
    Algorithm(String),
}

#[derive(Debug, Clone, serde::Deserialize)]
struct GerritServerInfo {
    download: GerritDownloadInfo,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct GerritDownloadInfo {
    #[serde(default)]
    schemes: HashMap<String, GerritSchemeInfo>,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct GerritSchemeInfo {
    #[serde(default)]
    url: String,
    #[serde(default)]
    is_auth_required: bool,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct GerritProject {
    #[serde(default)]
    state: String,
    #[serde(default)]
    web_links: Vec<GerritWebLink>,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct GerritWebLink {
    #[serde(default)]
    name: String,
    #[serde(default)]
    url: String,
}

/// The download scheme's project URL with its `${project}` placeholder,
/// plus the credentials to put into clone URLs when the scheme needs them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProjectUrlTemplate {
    template: String,
    auth: zoekt_index::UrlUser,
}

#[derive(Debug, thiserror::Error)]
pub enum GerritError {
    #[error("{}: expected format 'username:password'", path.display())]
    Credentials { path: PathBuf },
    #[error("create Gerrit client for {url:?}")]
    Client { url: String, source: reqwest::Error },
    #[error("{url:?} has a username but no password")]
    UserWithoutPassword { url: String },
    #[error("check Gerrit authentication")]
    CheckAuth(#[source] GerritRequestError),
    #[error("Gerrit rejected digest, basic and cookie authentication")]
    AuthenticationFailed,
    #[error("get Gerrit server info")]
    ServerInfo(#[source] GerritRequestError),
    #[error("no project URL for any scheme in {0:?}")]
    EmptyProjectUrl(Vec<String>),
    #[error("list Gerrit projects")]
    ListProjects(#[source] GerritRequestError),
    #[error("GET {url:?} returned {status}")]
    Status {
        url: String,
        status: reqwest::StatusCode,
    },
    #[error("parse Gerrit response")]
    Parse(#[source] serde_json::Error),
    #[error(transparent)]
    Url(#[from] zoekt_index::GoUrlError),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error("clone repository")]
    Clone(#[from] CloneError),
    #[error("add meta/config fetch refspec")]
    MetaConfig(#[from] RemoteConfigError),
    #[error("delete repositories")]
    Delete(#[from] DeleteError),
}

impl GerritArgs {
    pub async fn run(self) -> Result<(), GerritError> {
        let mut root = self.url.clone();
        if let Some(path) = self
            .http_credentials
            .as_deref()
            .filter(|path| !path.as_os_str().is_empty())
        {
            match std::fs::read(path) {
                Err(error) => {
                    tracing::warn!(
                        %error,
                        "Cannot read gerrit http credentials, going Anonymous"
                    );
                }
                Ok(content) => {
                    let text = String::from_utf8_lossy(&content);
                    let Some((user, password)) = text.trim().split_once(':') else {
                        return Err(GerritError::Credentials {
                            path: path.to_owned(),
                        });
                    };
                    root = root.with_user(zoekt_index::UserInfo::new(
                        user.to_owned(),
                        password.to_owned(),
                    ));
                }
            }
        }

        let filter = Filter::new(
            self.name.as_deref().unwrap_or(""),
            self.exclude.as_deref().unwrap_or(""),
        )?;
        let client = GerritClient::connect(root.clone()).await?;
        let project_url = client.project_url().await?;

        let mut projects: HashMap<String, GerritProject> = HashMap::new();
        let mut skip = 0;
        loop {
            let page = client.list_projects(skip).await?;
            if page.is_empty() {
                break;
            }
            skip += page.len();
            projects.extend(
                page.into_iter()
                    .filter(|(_, project)| !self.active || project.state == "ACTIVE"),
            );
        }

        for (project, info) in &projects {
            if filter.include(project) == Admission::Rejected {
                continue;
            }
            let clone_url = project_url.for_project(project)?;
            let name: CleanPath = [clone_url.host(), clone_url.path()].into_iter().collect();
            let zoekt_name = match self.repo_name_format {
                RepoNameFormat::Qualified => name.as_str(),
                RepoNameFormat::Project => project.as_str(),
            };
            let settings = info.settings(zoekt_name, project, &root);
            let outcome = BareRepo::clone_from_url(
                self.dest.path(),
                &name,
                &CloneUrl::from(clone_url.to_string()),
                &settings,
            )
            .await?;
            // Go prints the result unconditionally, an empty line included.
            match outcome {
                CloneOutcome::Cloned(dest) | CloneOutcome::Reconfigured(dest) => {
                    println!("{}", dest.dir());
                }
                CloneOutcome::Unchanged => println!(),
            }
            if self.fetch_meta_config {
                let repo_dir = self.dest.join(&format!("{}.git", name.as_str()));
                BareRepo::at(zoekt_git::GitDir::from(PathBuf::from(repo_dir.as_str())))
                    .add_origin_fetch("+refs/meta/config:refs/heads/meta-config")?;
            }
        }

        if self.delete {
            let prefix = project_url.for_project("")?;
            let mut keep = HashSet::new();
            for project in projects.keys() {
                let url = project_url.for_project(project)?;
                let joined: CleanPath = [url.host(), url.path()].into_iter().collect();
                keep.insert(
                    std::iter::once(format!("{joined}.git").as_str()).collect::<CleanPath>(),
                );
            }
            MirroredRepos::new(&self.dest, &prefix).delete_stale(&keep, &filter)?;
        }
        Ok(())
    }
}

impl GerritClient {
    /// Go gerrit.NewClient: the client, with the first authentication
    /// method the server accepts when the root carries credentials.
    async fn connect(root: zoekt_index::GoUrl) -> Result<GerritClient, GerritError> {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .build()
            .map_err(|source| GerritError::Client {
                url: root.to_string(),
                source,
            })?;
        let mut base = root.without_user();
        if !base.path().ends_with('/') {
            let path = format!("{}/", base.path());
            base = base.with_path(path);
        }
        let credentials = match root.user() {
            zoekt_index::UrlUser::Anonymous => {
                return Ok(GerritClient {
                    http,
                    base: base.to_string(),
                    root,
                    auth: GerritAuth::Anonymous,
                });
            }
            zoekt_index::UrlUser::User(user) => match user.password() {
                zoekt_index::Password::Set(password) => GerritCredentials {
                    name: user.username().to_owned(),
                    secret: password.clone(),
                },
                zoekt_index::Password::Unset => {
                    return Err(GerritError::UserWithoutPassword {
                        url: root.without_user().to_string(),
                    });
                }
            },
        };
        let mut client = GerritClient {
            http,
            base: base.to_string(),
            root,
            auth: GerritAuth::Anonymous,
        };
        for auth in [
            GerritAuth::Digest(credentials.clone()),
            GerritAuth::Basic(credentials.clone()),
            GerritAuth::Cookie(credentials),
        ] {
            client.auth = auth;
            if client.check_auth().await? == AuthCheck::Accepted {
                return Ok(client);
            }
        }
        Err(GerritError::AuthenticationFailed)
    }

    /// go-gerrit checkAuth: GET accounts/self. A 200 accepts the method; a
    /// 401 or a challenge that is missing or not digest rejects it; any
    /// other error status or failure ends the negotiation.
    async fn check_auth(&self) -> Result<AuthCheck, GerritError> {
        let (url, sent) = self.send("accounts/self").await;
        let response = match sent {
            Ok(response) => response,
            Err(GerritRequestError::Digest(
                DigestError::HeaderMissing | DigestError::NotDigest,
            )) => {
                return Ok(AuthCheck::Rejected);
            }
            Err(error) => return Err(GerritError::CheckAuth(error)),
        };
        let status = response.status();
        if status == reqwest::StatusCode::OK {
            Ok(AuthCheck::Accepted)
        } else if status.is_success() || status == reqwest::StatusCode::UNAUTHORIZED {
            Ok(AuthCheck::Rejected)
        } else {
            Err(GerritError::Status { url, status })
        }
    }

    /// Go selectProjectURL over GET config/server/info.
    async fn project_url(&self) -> Result<ProjectUrlTemplate, GerritError> {
        let body = self
            .get("config/server/info", GerritError::ServerInfo)
            .await?;
        let info: GerritServerInfo = serde_json::from_slice(&body).map_err(GerritError::Parse)?;
        info.project_url(&self.root)
    }

    /// GET projects/?S=skip: the next page of projects by name.
    async fn list_projects(
        &self,
        skip: usize,
    ) -> Result<HashMap<String, GerritProject>, GerritError> {
        let body = self
            .get(&format!("projects/?S={skip}"), GerritError::ListProjects)
            .await?;
        serde_json::from_slice(&body).map_err(GerritError::Parse)
    }

    /// One go-gerrit call: a non-2xx status as an error, and the magic
    /// prefix line removed. `failed` labels request and body read failures.
    async fn get(
        &self,
        path: &str,
        failed: fn(GerritRequestError) -> GerritError,
    ) -> Result<Vec<u8>, GerritError> {
        let (url, sent) = self.send(path).await;
        let response = sent.map_err(failed)?;
        let status = response.status();
        if !status.is_success() {
            return Err(GerritError::Status { url, status });
        }
        let body = response
            .bytes()
            .await
            .map_err(|error| failed(GerritRequestError::Transport(error)))?;
        Ok(body
            .strip_prefix(MAGIC_PREFIX)
            .unwrap_or(&body[..])
            .to_vec())
    }

    /// go-gerrit NewRequest and Do for a GET of `path`: "a/" before the
    /// path when authenticating, the method's credentials, and JSON
    /// accepted. Returns the URL with the outcome.
    async fn send(&self, path: &str) -> (String, Result<reqwest::Response, GerritRequestError>) {
        let url = match self.auth {
            GerritAuth::Anonymous => format!("{}{path}", self.base),
            GerritAuth::Digest(_) | GerritAuth::Basic(_) | GerritAuth::Cookie(_) => {
                format!("{}a/{path}", self.base)
            }
        };
        let mut request = self.http.get(&url);
        match &self.auth {
            GerritAuth::Anonymous => {}
            GerritAuth::Basic(credentials) => {
                request = request.basic_auth(&credentials.name, Some(&credentials.secret));
            }
            GerritAuth::Cookie(credentials) => {
                request = request.header(reqwest::header::COOKIE, credentials.cookie());
            }
            GerritAuth::Digest(credentials) => {
                match self.digest_authorization(&url, credentials).await {
                    Ok(DigestChallenge::Answered(authorization)) => {
                        request = request.header(reqwest::header::AUTHORIZATION, authorization);
                    }
                    Ok(DigestChallenge::NotRequired) => {}
                    Err(error) => return (url, Err(error)),
                }
            }
        }
        let sent = request
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(GerritRequestError::Transport);
        (url, sent)
    }

    /// go-gerrit addAuthentication for digest auth: an unauthenticated
    /// request for the same URI, whose 401 challenge is answered.
    async fn digest_authorization(
        &self,
        url: &str,
        credentials: &GerritCredentials,
    ) -> Result<DigestChallenge, GerritRequestError> {
        let request = self.http.get(url).build()?;
        // Go resolves the request URI against the base again.
        let mut uri = request.url().path().to_owned();
        if let Some(query) = request.url().query() {
            uri = format!("{uri}?{query}");
        }
        let uri = uri.strip_prefix('/').unwrap_or(&uri);
        let probe = if uri.starts_with("a/") {
            format!("{}{uri}", self.base)
        } else {
            format!("{}a/{uri}", self.base)
        };
        let response = self
            .http
            .get(&probe)
            .header(reqwest::header::ACCEPT, "*/*")
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .send()
            .await?;
        if response.status() != reqwest::StatusCode::UNAUTHORIZED {
            return Ok(DigestChallenge::NotRequired);
        }
        let challenge = response
            .headers()
            .get(reqwest::header::WWW_AUTHENTICATE)
            .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
            .unwrap_or_default();
        let authorization = credentials.digest(&challenge, "GET", response.url().path())?;
        Ok(DigestChallenge::Answered(authorization))
    }
}

/// The Authorization header for a digest challenge, when there is one.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DigestChallenge {
    NotRequired,
    Answered(String),
}

impl GerritCredentials {
    /// go-gerrit digestAuthHeader: an RFC 2617 MD5 response to the
    /// WWW-Authenticate challenge, with a random cnonce.
    fn digest(
        &self,
        challenge: &str,
        method: &str,
        request_path: &str,
    ) -> Result<String, DigestError> {
        if challenge.is_empty() {
            return Err(DigestError::HeaderMissing);
        }
        let Some((scheme, fields)) = challenge.split_once(' ') else {
            return Err(DigestError::HeaderInvalid);
        };
        if scheme != "Digest" {
            return Err(DigestError::NotDigest);
        }
        let mut authenticate: HashMap<&str, &str> = HashMap::new();
        for field in fields.split(',') {
            let Some((key, value)) = field.split_once('=') else {
                continue;
            };
            authenticate.insert(
                key.trim_matches(' ').trim_matches('"'),
                value.trim_matches(' ').trim_matches('"'),
            );
        }
        if let Some(&algorithm) = authenticate.get("algorithm")
            && algorithm != "MD5"
        {
            return Err(DigestError::Algorithm(algorithm.to_owned()));
        }
        let field = |key: &str| authenticate.get(key).copied().unwrap_or("");
        let (realm, qop, nonce) = (field("realm"), field("qop"), field("nonce"));
        let uri = authenticate.get("uri").copied().unwrap_or(request_path);
        let md5 = |text: String| format!("{:x}", md5::Md5::digest(text.as_bytes()));
        let ha1 = md5(format!("{}:{realm}:{}", self.name, self.secret));
        let ha2 = md5(format!("{method}:{uri}"));
        let cnonce = {
            use base64::Engine as _;
            let bytes: [u8; 12] = rand::random();
            base64::engine::general_purpose::STANDARD.encode(bytes)
        };
        let response = md5([ha1.as_str(), nonce, "00000001", &cnonce, qop, &ha2].join(":"));
        Ok(format!(
            r#"Digest username="{}", realm="{realm}", nonce="{nonce}", uri="{uri}", cnonce="{cnonce}", nc=00000001, qop={qop}, response="{response}""#,
            self.name
        ))
    }

    /// Go's Request.AddCookie: newlines in the name become dashes, invalid
    /// value bytes are dropped, and a value with a space or comma is quoted.
    fn cookie(&self) -> String {
        let name = self.name.replace(['\n', '\r'], "-");
        let value: String = self
            .secret
            .chars()
            .filter(|&c| (' '..'\u{7f}').contains(&c) && !matches!(c, '"' | ';' | '\\'))
            .collect();
        if value.contains([' ', ',']) {
            format!("{name}=\"{value}\"")
        } else {
            format!("{name}={value}")
        }
    }
}

impl GerritServerInfo {
    /// The first of the "http" and "anonymous http" schemes; credentials go
    /// into clone URLs only for "http" when it requires authentication.
    fn project_url(&self, root: &zoekt_index::GoUrl) -> Result<ProjectUrlTemplate, GerritError> {
        let selected = ["http", "anonymous http"]
            .into_iter()
            .find_map(|scheme| self.download.schemes.get(scheme).map(|info| (scheme, info)));
        let Some((scheme, info)) = selected.filter(|(_, info)| !info.url.is_empty()) else {
            let mut schemes: Vec<String> = self.download.schemes.keys().cloned().collect();
            schemes.sort();
            return Err(GerritError::EmptyProjectUrl(schemes));
        };
        let auth = if scheme == "http" && info.is_auth_required {
            root.user().clone()
        } else {
            zoekt_index::UrlUser::Anonymous
        };
        Ok(ProjectUrlTemplate {
            template: info.url.clone(),
            auth,
        })
    }
}

impl GerritProject {
    /// The zoekt.* settings Go writes for a project; the last web link wins.
    fn settings(&self, zoekt_name: &str, project: &str, root: &zoekt_index::GoUrl) -> GitSettings {
        let mut settings = GitSettings::default();
        settings.set("zoekt.name", zoekt_name.to_owned());
        settings.set("zoekt.gerrit-project", project.to_owned());
        settings.set("zoekt.gerrit-host", root.without_user().to_string());
        settings.set_archived(if self.state == "READ_ONLY" {
            ArchiveState::Archived
        } else {
            ArchiveState::Active
        });
        settings.set_privacy(if self.state == "HIDDEN" {
            Privacy::Private
        } else {
            Privacy::Public
        });
        for link in &self.web_links {
            if link.name == "browse" {
                // Gerrit's default gitiles link omits the host.
                settings.set(
                    "zoekt.web-url",
                    format!("{}://{}{}", root.scheme(), root.host(), link.url),
                );
                settings.set("zoekt.web-url-type", "gitiles".to_owned());
            } else {
                settings.set("zoekt.web-url", link.url.clone());
                settings.set("zoekt.web-url-type", link.name.clone());
            }
        }
        settings
    }
}

impl ProjectUrlTemplate {
    /// Go buildCloneURL: the first `${project}` replaced and parsed, with
    /// the configured credentials when the scheme requires them.
    fn for_project(&self, project: &str) -> Result<zoekt_index::GoUrl, zoekt_index::GoUrlError> {
        let url = self
            .template
            .replacen("${project}", project, 1)
            .parse::<zoekt_index::GoUrl>()?;
        Ok(match &self.auth {
            zoekt_index::UrlUser::User(user) => url.with_user(user.clone()),
            zoekt_index::UrlUser::Anonymous => url,
        })
    }
}

impl FromStr for RepoNameFormat {
    type Err = String;

    fn from_str(format: &str) -> Result<RepoNameFormat, String> {
        match format {
            "qualified" => Ok(RepoNameFormat::Qualified),
            "project" => Ok(RepoNameFormat::Project),
            _ => Err("repo-name-format must be one of qualified, project".to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credentials(name: &str, secret: &str) -> GerritCredentials {
        GerritCredentials {
            name: name.to_owned(),
            secret: secret.to_owned(),
        }
    }

    fn fields(header: &str) -> HashMap<String, String> {
        header
            .strip_prefix("Digest ")
            .expect("digest header")
            .split(", ")
            .map(|field| {
                let (key, value) = field.split_once('=').expect("key=value");
                (key.to_owned(), value.trim_matches('"').to_owned())
            })
            .collect()
    }

    #[test]
    fn digest_answers_the_challenge() {
        let header = credentials("bob", "s3cret")
            .digest(
                r#"Digest realm="Gerrit Code Review", nonce="n0nce", qop="auth""#,
                "GET",
                "/a/accounts/self",
            )
            .expect("answers");
        let got = fields(&header);
        assert_eq!(got["username"], "bob");
        assert_eq!(got["realm"], "Gerrit Code Review");
        assert_eq!(got["uri"], "/a/accounts/self");
        assert_eq!(got["nc"], "00000001");
        assert_eq!(got["qop"], "auth");
        assert_eq!(got["cnonce"].len(), 16);
        let md5 = |text: String| format!("{:x}", md5::Md5::digest(text.as_bytes()));
        let ha1 = md5("bob:Gerrit Code Review:s3cret".to_owned());
        let ha2 = md5("GET:/a/accounts/self".to_owned());
        let want = md5(format!("{ha1}:n0nce:00000001:{}:auth:{ha2}", got["cnonce"]));
        assert_eq!(got["response"], want);
    }

    #[test]
    fn digest_rejects_other_challenges() {
        let creds = credentials("bob", "pw");
        assert!(matches!(
            creds.digest("", "GET", "/"),
            Err(DigestError::HeaderMissing)
        ));
        assert!(matches!(
            creds.digest("Digest", "GET", "/"),
            Err(DigestError::HeaderInvalid)
        ));
        assert!(matches!(
            creds.digest("Basic realm=x", "GET", "/"),
            Err(DigestError::NotDigest)
        ));
        assert!(matches!(
            creds.digest("Digest realm=x, algorithm=SHA-256", "GET", "/"),
            Err(DigestError::Algorithm(algorithm)) if algorithm == "SHA-256"
        ));
        assert!(
            creds
                .digest("Digest realm=x, algorithm=MD5", "GET", "/")
                .is_ok()
        );
    }

    #[test]
    fn cookie_sanitizes_like_go() {
        assert_eq!(credentials("o", "abc").cookie(), "o=abc");
        assert_eq!(credentials("o\nx", "a;b\"c\\d").cookie(), "o-x=abcd");
        assert_eq!(credentials("o", "a b").cookie(), "o=\"a b\"");
        assert_eq!(credentials("o", "a,b").cookie(), "o=\"a,b\"");
        assert_eq!(credentials("o", "é\u{7f}x").cookie(), "o=x");
    }

    use crate::test_support::{FakeHost, Reply};

    fn server_info(json: &str) -> GerritServerInfo {
        serde_json::from_str(json).expect("server info")
    }

    fn url(text: &str) -> zoekt_index::GoUrl {
        text.parse().expect("url")
    }

    fn project(json: &str) -> GerritProject {
        serde_json::from_str(json).expect("project")
    }

    #[test]
    fn repo_name_formats_parse() {
        assert_eq!("qualified".parse(), Ok(RepoNameFormat::Qualified));
        assert_eq!("project".parse(), Ok(RepoNameFormat::Project));
        assert_eq!(
            "Project".parse::<RepoNameFormat>(),
            Err("repo-name-format must be one of qualified, project".to_owned())
        );
    }

    #[test]
    fn project_url_prefers_http_and_adds_credentials_when_required() {
        let info = server_info(
            r#"{"download":{"schemes":{
                "http":{"url":"https://review.example.com/${project}","is_auth_required":true},
                "anonymous http":{"url":"https://review.example.com/anon/${project}"},
                "ssh":{"url":"ssh://review.example.com:29418/${project}"}
            }}}"#,
        );
        let template = info
            .project_url(&url("https://bob:pw@review.example.com/"))
            .expect("template");
        assert_eq!(template.template, "https://review.example.com/${project}");
        assert_eq!(
            template.for_project("team/app").expect("url").to_string(),
            "https://bob:pw@review.example.com/team/app"
        );
    }

    #[test]
    fn project_url_without_required_auth_is_anonymous() {
        let info =
            server_info(r#"{"download":{"schemes":{"http":{"url":"https://r/${project}"}}}}"#);
        let template = info
            .project_url(&url("https://bob:pw@r/"))
            .expect("template");
        assert_eq!(template.auth, zoekt_index::UrlUser::Anonymous);
        assert_eq!(
            template.for_project("x").expect("url").to_string(),
            "https://r/x"
        );
    }

    #[test]
    fn project_url_falls_back_to_anonymous_http_without_credentials() {
        let info = server_info(
            r#"{"download":{"schemes":{"anonymous http":{"url":"https://r/a/${project}","is_auth_required":true}}}}"#,
        );
        let template = info
            .project_url(&url("https://bob:pw@r/"))
            .expect("template");
        assert_eq!(template.auth, zoekt_index::UrlUser::Anonymous);
        assert_eq!(
            template.for_project("x").expect("url").to_string(),
            "https://r/a/x"
        );
    }

    #[test]
    fn project_url_needs_a_non_empty_http_scheme() {
        let info = server_info(
            r#"{"download":{"schemes":{"ssh":{"url":"ssh://r/${project}"},"http":{"url":""},"anonymous http":{"url":"https://r/${project}"}}}}"#,
        );
        match info.project_url(&url("https://r/")) {
            Err(GerritError::EmptyProjectUrl(schemes)) => {
                assert_eq!(schemes, ["anonymous http", "http", "ssh"])
            }
            other => panic!("unexpected {other:?}"),
        }
        let none = server_info(r#"{"download":{}}"#);
        assert!(matches!(
            none.project_url(&url("https://r/")),
            Err(GerritError::EmptyProjectUrl(schemes)) if schemes.is_empty()
        ));
    }

    #[test]
    fn clone_url_replaces_only_the_first_placeholder() {
        let template = ProjectUrlTemplate {
            template: "https://r/${project}/${project}".to_owned(),
            auth: zoekt_index::UrlUser::Anonymous,
        };
        assert_eq!(
            template.for_project("p").expect("url").to_string(),
            "https://r/p/$%7Bproject%7D"
        );
        assert_eq!(
            template.for_project("").expect("url").to_string(),
            "https://r//$%7Bproject%7D"
        );
    }

    #[test]
    fn clone_url_that_does_not_parse_is_an_error() {
        let template = ProjectUrlTemplate {
            template: "${project}".to_owned(),
            auth: zoekt_index::UrlUser::Anonymous,
        };
        assert!(template.for_project("://x").is_err());
    }

    fn expected(pairs: &[(&'static str, &str)]) -> GitSettings {
        let mut settings = GitSettings::default();
        for (key, value) in pairs {
            settings.set(key, (*value).to_owned());
        }
        settings
    }

    #[test]
    fn settings_describe_an_active_project_with_a_gitiles_link() {
        let settings = project(
            r#"{"id":"team%2Fapp","state":"ACTIVE","web_links":[{"name":"browse","url":"/plugins/gitiles/team/app"}]}"#,
        )
        .settings(
            "review.example.com/team/app",
            "team/app",
            &url("https://bob:pw@review.example.com:8443/r/"),
        );
        assert_eq!(
            settings,
            expected(&[
                ("zoekt.archived", "0"),
                ("zoekt.gerrit-host", "https://review.example.com:8443/r/"),
                ("zoekt.gerrit-project", "team/app"),
                ("zoekt.name", "review.example.com/team/app"),
                ("zoekt.public", "1"),
                (
                    "zoekt.web-url",
                    "https://review.example.com:8443/plugins/gitiles/team/app"
                ),
                ("zoekt.web-url-type", "gitiles"),
            ])
        );
    }

    #[test]
    fn settings_mark_read_only_archived_and_hidden_private() {
        let root = url("https://r/");
        let read_only = project(r#"{"state":"READ_ONLY"}"#).settings("n", "p", &root);
        assert_eq!(
            read_only,
            expected(&[
                ("zoekt.archived", "1"),
                ("zoekt.gerrit-host", "https://r/"),
                ("zoekt.gerrit-project", "p"),
                ("zoekt.name", "n"),
                ("zoekt.public", "1"),
            ])
        );
        let hidden = project(r#"{"state":"HIDDEN"}"#).settings("n", "p", &root);
        assert_eq!(
            hidden,
            expected(&[
                ("zoekt.archived", "0"),
                ("zoekt.gerrit-host", "https://r/"),
                ("zoekt.gerrit-project", "p"),
                ("zoekt.name", "n"),
                ("zoekt.public", "0"),
            ])
        );
    }

    #[test]
    fn settings_take_the_last_web_link() {
        let settings = project(
            r#"{"web_links":[{"name":"browse","url":"/g/p"},{"name":"gitweb","url":"https://w/p"}]}"#,
        )
        .settings("n", "p", &url("https://r/"));
        assert_eq!(
            settings,
            expected(&[
                ("zoekt.archived", "0"),
                ("zoekt.gerrit-host", "https://r/"),
                ("zoekt.gerrit-project", "p"),
                ("zoekt.name", "n"),
                ("zoekt.public", "1"),
                ("zoekt.web-url", "https://w/p"),
                ("zoekt.web-url-type", "gitweb"),
            ])
        );
    }

    #[test]
    fn digest_uses_the_challenge_uri_when_present() {
        let header = credentials("u", "p")
            .digest(
                r#"Digest realm="r", nonce="n", uri="/other", qop="auth""#,
                "GET",
                "/a/accounts/self",
            )
            .expect("answers");
        assert_eq!(fields(&header)["uri"], "/other");
    }

    #[tokio::test]
    async fn user_without_password_cannot_connect() {
        match GerritClient::connect(url("https://bob@review.example.com/")).await {
            Err(GerritError::UserWithoutPassword { url }) => {
                assert_eq!(url, "https://review.example.com/")
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn anonymous_client_reads_server_info_and_projects_without_the_xssi_guard() {
        let host = FakeHost::start(vec![
            (
                "/r/config/server/info",
                Reply::ok(
                    ")]}'\n{\"download\":{\"schemes\":{\"http\":{\"url\":\"https://review.example.com/${project}\"}}}}",
                ),
            ),
            (
                "/r/projects/?S=0",
                Reply::ok(")]}'\n{\"a\":{\"state\":\"ACTIVE\"},\"b\":{\"state\":\"READ_ONLY\"}}"),
            ),
            ("/r/projects/?S=2", Reply::ok("{}")),
        ])
        .await;
        let client = GerritClient::connect(url(&format!("{}/r", host.base)))
            .await
            .expect("connects");
        assert!(matches!(client.auth, GerritAuth::Anonymous));
        assert_eq!(client.base, format!("{}/r/", host.base));
        let template = client.project_url().await.expect("project url");
        assert_eq!(template.template, "https://review.example.com/${project}");
        let first = client.list_projects(0).await.expect("projects");
        let mut names: Vec<&String> = first.keys().collect();
        names.sort();
        assert_eq!(names, ["a", "b"]);
        assert_eq!(first["b"].state, "READ_ONLY");
        assert!(client.list_projects(2).await.expect("projects").is_empty());
        assert_eq!(host.header(0, "accept"), "application/json");
        assert_eq!(host.header(0, "user-agent"), USER_AGENT);
    }

    #[tokio::test]
    async fn non_success_status_is_reported_with_the_url() {
        let host = FakeHost::start(Vec::new()).await;
        let client = GerritClient::connect(url(&host.base))
            .await
            .expect("connects");
        match client.list_projects(0).await {
            Err(GerritError::Status { url, status }) => {
                assert_eq!(url, format!("{}/projects/?S=0", host.base));
                assert_eq!(status, reqwest::StatusCode::NOT_FOUND);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn unparseable_listing_is_a_parse_error() {
        let host = FakeHost::start(vec![("/projects/?S=0", Reply::ok(")]}'\n[1, 2]"))]).await;
        let client = GerritClient::connect(url(&host.base))
            .await
            .expect("connects");
        assert!(matches!(
            client.list_projects(0).await,
            Err(GerritError::Parse(_))
        ));
    }

    #[tokio::test]
    async fn credentials_rejected_by_every_method_fail_authentication() {
        let unauthorized = Reply {
            status: 401,
            headers: vec![("www-authenticate", r#"Basic realm="Gerrit""#.to_owned())],
            body: String::new(),
        };
        let host = FakeHost::start(vec![("/a/accounts/self", unauthorized)]).await;
        let root = url(&host.base).with_user(zoekt_index::UserInfo::new(
            "bob".to_owned(),
            "pw".to_owned(),
        ));
        let result = GerritClient::connect(root).await;
        assert!(
            matches!(result, Err(GerritError::AuthenticationFailed)),
            "{result:?}"
        );
        // Digest probe (rejected: not digest), basic, then cookie.
        assert_eq!(host.targets().len(), 3);
        assert_eq!(host.header(1, "authorization"), "Basic Ym9iOnB3");
        assert_eq!(host.header(2, "cookie"), "bob=pw");
    }

    #[tokio::test]
    async fn authenticated_calls_go_under_a_prefix() {
        let host = FakeHost::start(vec![
            ("/a/accounts/self", Reply::ok(")]}'\n{}")),
            ("/a/projects/?S=0", Reply::ok(")]}'\n{}")),
        ])
        .await;
        let root = url(&host.base).with_user(zoekt_index::UserInfo::new(
            "bob".to_owned(),
            "pw".to_owned(),
        ));
        let client = GerritClient::connect(root).await.expect("connects");
        assert!(matches!(client.auth, GerritAuth::Digest(_)));
        assert!(client.list_projects(0).await.expect("projects").is_empty());
        assert_eq!(
            host.targets(),
            [
                "/a/accounts/self",
                "/a/accounts/self",
                "/a/projects/?S=0",
                "/a/projects/?S=0"
            ]
        );
    }

    #[tokio::test]
    async fn unexpected_auth_check_status_ends_the_negotiation() {
        let host = FakeHost::start(vec![(
            "/a/accounts/self",
            Reply {
                status: 403,
                headers: Vec::new(),
                body: String::new(),
            },
        )])
        .await;
        let root = url(&host.base).with_user(zoekt_index::UserInfo::new(
            "bob".to_owned(),
            "pw".to_owned(),
        ));
        match GerritClient::connect(root).await {
            Err(GerritError::Status { status, .. }) => {
                assert_eq!(status, reqwest::StatusCode::FORBIDDEN)
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
