//! `zoekt-simple mirror gitlab` (Zoekt cmd/zoekt-mirror-gitlab).

use std::collections::HashSet;
use std::path::PathBuf;

use super::clone::{ArchiveState, CloneOutcome, CloneUrl, ForkState, GitSettings, Privacy};
use super::delete::{DeleteError, MirroredRepos};
use super::dest::DestDir;
use super::filter::{Admission, Filter, FilterError};
use super::selection::ArchivedRepos;
use crate::bare_repo::BareRepo;
use crate::clean_path::CleanPath;
use crate::secret::Secret;

const USER_AGENT: &str = "go-gitlab";

#[derive(Debug, clap::Args)]
pub struct GitLabArgs {
    #[arg(long, value_name = "DIR", help = "destination directory")]
    dest: DestDir,
    #[arg(
        long,
        value_name = "URL",
        default_value = "https://gitlab.com/api/v4/",
        help = "Gitlab URL. If not set https://gitlab.com/api/v4/ will be used"
    )]
    url: zoekt_index::GoUrl,
    #[arg(
        long,
        value_name = "FILE",
        value_parser = clap::builder::TypedValueParser::map(clap::builder::OsStringValueParser::new(), PathBuf::from),
        default_value_os_t = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default().join(".gitlab-token"),
        help = "file holding API token."
    )]
    token: PathBuf,
    #[arg(long, help = "only mirror repos this user is a member of")]
    membership: bool,
    #[arg(long, help = "only mirror public repos")]
    public: bool,
    #[arg(long, help = "delete missing repos")]
    delete: bool,
    #[arg(long, help = "exclude user repos")]
    exclude_user: bool,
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
        long,
        value_name = "DATE",
        help = "only mirror repos that have been active since this date (format: 2006-01-02)."
    )]
    last_activity_after: Option<chrono::NaiveDate>,
    #[arg(long, help = "mirror only projects that are not archived")]
    no_archived: bool,
}

/// Whether only public projects are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum VisibilityScope {
    #[default]
    All,
    PublicOnly,
}

/// Whether projects in user namespaces are mirrored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum UserRepos {
    #[default]
    Include,
    Exclude,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Membership {
    Any,
    MemberOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActivityCutoff {
    Any,
    After(chrono::NaiveDate),
}

/// The ListProjectsOptions Go builds from the flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ProjectQuery {
    membership: Membership,
    visibility: VisibilityScope,
    archived: ArchivedRepos,
    activity: ActivityCutoff,
}

/// Keyset pagination position (`id_after`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProjectCursor {
    Start,
    After(GitLabProjectId),
}

/// Whether the project has a default branch; projects without one have no
/// repository enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ProjectContent {
    Populated,
    #[default]
    Empty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize)]
#[serde(transparent)]
struct GitLabProjectId(i64);

#[derive(Debug, Clone, PartialEq, Eq)]
struct GitLabProjectView {
    id: GitLabProjectId,
    content: ProjectContent,
    namespace_kind: String,
    name_with_namespace: String,
    path_with_namespace: String,
    http_url_to_repo: String,
    web_url: String,
    star_count: i64,
    forks_count: i64,
    archive: ArchiveState,
    fork: ForkState,
    visibility: String,
}

#[derive(Debug, Clone)]
struct GitLabClient {
    http: reqwest::Client,
    base: zoekt_index::GoUrl,
    token: Secret,
    limiter: std::sync::Arc<std::sync::Mutex<RateLimiter>>,
}

/// go-gitlab's request limiter: unlimited until the first response, then
/// configured once from its RateLimit-Limit header.
#[derive(Debug)]
enum RateLimiter {
    Unconfigured,
    Unlimited,
    Limited(TokenBucket),
}

/// golang.org/x/time/rate.Limiter: `rate` tokens a second, holding at most
/// `burst`; a request takes a token, waiting for it when the bucket is in
/// debt.
#[derive(Debug)]
struct TokenBucket {
    rate: f64,
    burst: f64,
    tokens: f64,
    last: std::time::Instant,
}

impl TokenBucket {
    /// rate.NewLimiter: the bucket starts full.
    fn new(rate: f64, burst: f64, now: std::time::Instant) -> TokenBucket {
        TokenBucket {
            rate,
            burst,
            tokens: burst,
            last: now,
        }
    }

    /// Limiter.Wait's reservation: take a token now and return how long to
    /// wait before using it.
    fn reserve(&mut self, now: std::time::Instant) -> std::time::Duration {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.tokens = (self.tokens + elapsed * self.rate).min(self.burst);
        self.last = now;
        self.tokens -= 1.0;
        if self.tokens >= 0.0 {
            return std::time::Duration::ZERO;
        }
        std::time::Duration::from_secs_f64(-self.tokens / self.rate)
    }
}

impl RateLimiter {
    /// go-gitlab configureLimiter: requests a minute from RateLimit-Limit,
    /// two thirds as the rate and a third (at least one) as the burst.
    fn from_headers(headers: &reqwest::header::HeaderMap, now: std::time::Instant) -> RateLimiter {
        let per_minute = headers
            .get("RateLimit-Limit")
            .and_then(|value| value.to_str().ok())
            // A value Go's strconv.ParseFloat rejects leaves the limit at 0.
            .and_then(|text| text.parse::<f64>().ok())
            .unwrap_or(0.0);
        if per_minute.is_nan() || per_minute <= 0.0 {
            return RateLimiter::Unlimited;
        }
        let per_second = per_minute / 60.0;
        let burst = ((per_second * 0.33) as i64).max(1) as f64;
        RateLimiter::Limited(TokenBucket::new(per_second * 0.66, burst, now))
    }

    /// The wait before the next request (Limiter.Wait).
    fn reserve(&mut self, now: std::time::Instant) -> std::time::Duration {
        match self {
            RateLimiter::Limited(bucket) => bucket.reserve(now),
            RateLimiter::Unconfigured | RateLimiter::Unlimited => std::time::Duration::ZERO,
        }
    }
}

#[derive(Debug, Clone, serde::Deserialize)]
struct GitLabProject {
    id: GitLabProjectId,
    #[serde(default)]
    default_branch: Option<String>,
    namespace: GitLabNamespace,
    name_with_namespace: String,
    path_with_namespace: String,
    http_url_to_repo: String,
    web_url: String,
    star_count: i64,
    forks_count: i64,
    archived: bool,
    #[serde(default)]
    forked_from_project: Option<serde::de::IgnoredAny>,
    visibility: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct GitLabNamespace {
    kind: String,
}

#[derive(Debug, thiserror::Error)]
pub enum GitLabError {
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
    #[error(transparent)]
    Url(#[from] zoekt_index::GoUrlError),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error("no projects to compare against for --delete")]
    NoProjects,
    #[error("delete repositories")]
    Delete(#[from] DeleteError),
}

impl GitLabArgs {
    pub async fn run(self) -> Result<(), GitLabError> {
        let dest_dir = self.dest.join(self.url.host());
        std::fs::create_dir_all(&dest_dir).map_err(GitLabError::CreateDir)?;
        let token = Secret::read_trimmed(&self.token).map_err(GitLabError::ReadToken)?;
        let client = GitLabClient::new(&self.url, token);
        let query = ProjectQuery::from(&self);

        let mut projects = Vec::new();
        let mut cursor = ProjectCursor::Start;
        loop {
            let page = client.list_projects(&query, cursor).await?;
            let Some(last) = page.last() else {
                break;
            };
            cursor = ProjectCursor::After(last.id);
            projects.extend(page.into_iter().filter(|project| {
                project.content == ProjectContent::Populated
                    && !(self.exclude_user && project.namespace_kind == "user")
            }));
        }

        let filter = Filter::new(
            self.name.as_deref().unwrap_or(""),
            self.exclude.as_deref().unwrap_or(""),
        )?;
        projects
            .retain(|project| filter.include(&project.name_with_namespace) == Admission::Admitted);

        // Go fetchProjects: failures are logged and skipped.
        for project in &projects {
            let settings = match project.settings() {
                Ok(settings) => settings,
                Err(error) => {
                    tracing::warn!(%error, "unable to parse project URL");
                    continue;
                }
            };
            let name: CleanPath = std::iter::once(project.path_with_namespace.as_str()).collect();
            let outcome = BareRepo::clone_from_url(
                &dest_dir,
                &name,
                &CloneUrl::from(project.http_url_to_repo.clone()),
                &settings,
            )
            .await;
            match outcome {
                Ok(CloneOutcome::Cloned(dest) | CloneOutcome::Reconfigured(dest)) => {
                    println!("{}", dest.dir());
                }
                Ok(CloneOutcome::Unchanged) => {}
                Err(error) => tracing::warn!(%error, "cloneRepos"),
            }
        }

        if self.delete {
            // Go deleteStaleProjects indexes projects[0] unconditionally.
            let first = projects.first().ok_or(GitLabError::NoProjects)?;
            let prefix = first
                .http_url_to_repo
                .parse::<zoekt_index::GoUrl>()?
                .with_path(String::new());
            let mut keep = HashSet::new();
            for project in &projects {
                let url = project.http_url_to_repo.parse::<zoekt_index::GoUrl>()?;
                keep.insert([url.host(), url.path()].into_iter().collect::<CleanPath>());
            }
            MirroredRepos::new(&self.dest, &prefix).delete_stale(&keep, &filter)?;
        }
        Ok(())
    }
}

impl GitLabClient {
    /// client-go's base URL rule: a trailing slash, then "api/v4/" unless
    /// the path already ends with it.
    fn new(base: &zoekt_index::GoUrl, token: Secret) -> GitLabClient {
        let mut text = base.to_string();
        if !text.ends_with('/') {
            text.push('/');
        }
        let parsed = text
            .parse::<zoekt_index::GoUrl>()
            .unwrap_or_else(|_| base.clone());
        let base = if parsed.path().ends_with("api/v4/") {
            parsed
        } else {
            let path = format!("{}api/v4/", parsed.path());
            parsed.with_path(path)
        };
        GitLabClient {
            limiter: std::sync::Arc::new(std::sync::Mutex::new(RateLimiter::Unconfigured)),
            http: reqwest::Client::new(),
            base,
            token,
        }
    }

    /// GET projects, 100 per page, ordered by ascending id, keyset-paged
    /// with `id_after`.
    async fn list_projects(
        &self,
        query: &ProjectQuery,
        cursor: ProjectCursor,
    ) -> Result<Vec<GitLabProjectView>, GitLabError> {
        // url.Values.Encode sorts by key; the pairs are listed in that order.
        let mut values: Vec<(String, String)> = Vec::new();
        if query.archived == ArchivedRepos::Exclude {
            values.push(("archived".to_owned(), "false".to_owned()));
        }
        if let ProjectCursor::After(GitLabProjectId(id)) = cursor {
            values.push(("id_after".to_owned(), id.to_string()));
        }
        if let ActivityCutoff::After(date) = query.activity {
            values.push((
                "last_activity_after".to_owned(),
                format!("{}T00:00:00Z", date.format("%Y-%m-%d")),
            ));
        }
        let membership = match query.membership {
            Membership::Any => "false",
            Membership::MemberOnly => "true",
        };
        values.push(("membership".to_owned(), membership.to_owned()));
        values.push(("order_by".to_owned(), "id".to_owned()));
        values.push(("per_page".to_owned(), "100".to_owned()));
        values.push(("sort".to_owned(), "asc".to_owned()));
        if query.visibility == VisibilityScope::PublicOnly {
            values.push(("visibility".to_owned(), "public".to_owned()));
        }
        let raw_query = values
            .into_iter()
            .collect::<zoekt_index::QueryValues>()
            .to_string();
        let path = format!("{}projects", self.base.path());
        let url = self
            .base
            .clone()
            .with_path(path)
            .with_raw_query(raw_query)
            .to_string();

        let response =
            self.send_with_retries(&url)
                .await
                .map_err(|source| GitLabError::Request {
                    url: url.clone(),
                    source,
                })?;
        let status = response.status();
        if !status.is_success() {
            return Err(GitLabError::Status { url, status });
        }
        let projects: Vec<GitLabProject> = response
            .json()
            .await
            .map_err(|source| GitLabError::Request { url, source })?;
        Ok(projects.into_iter().map(GitLabProjectView::from).collect())
    }
}

impl GitLabClient {
    /// go-gitlab's retryablehttp client: up to RETRY_MAX retries of a 429, a
    /// 5xx other than 501, or a failure to connect, with its backoff between
    /// attempts. The last response or error is returned.
    async fn send_with_retries(&self, url: &str) -> Result<reqwest::Response, reqwest::Error> {
        let wait = self.limiter().reserve(std::time::Instant::now());
        tokio::time::sleep(wait).await;
        let sent = self.send_attempts(url).await;
        if let Ok(response) = &sent {
            self.configure_limiter(response.headers()).await;
        }
        sent
    }

    fn limiter(&self) -> std::sync::MutexGuard<'_, RateLimiter> {
        self.limiter
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// go-gitlab configureLimiterOnce: the first response configures the
    /// limiter, which then counts that request.
    async fn configure_limiter(&self, headers: &reqwest::header::HeaderMap) {
        let wait = {
            let mut limiter = self.limiter();
            if !matches!(*limiter, RateLimiter::Unconfigured) {
                return;
            }
            let now = std::time::Instant::now();
            *limiter = RateLimiter::from_headers(headers, now);
            limiter.reserve(now)
        };
        tokio::time::sleep(wait).await;
    }

    /// One retryablehttp call: the attempts and backoff after the limiter.
    async fn send_attempts(&self, url: &str) -> Result<reqwest::Response, reqwest::Error> {
        let mut attempt: u32 = 0;
        loop {
            let sent = self
                .http
                .get(url)
                .header(reqwest::header::ACCEPT, "application/json")
                .header(reqwest::header::USER_AGENT, USER_AGENT)
                .header("PRIVATE-TOKEN", self.token.expose())
                .send()
                .await;
            let retry = match &sent {
                Ok(response) => Retry::after_status(response.status()),
                Err(error) => Retry::after_error(error),
            };
            if retry == Retry::Stop || attempt >= RETRY_MAX {
                return sent;
            }
            let wait = match &sent {
                Ok(response) if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS => {
                    rate_limit_backoff(attempt, response.headers())
                }
                Ok(_) | Err(_) => service_backoff(attempt),
            };
            tracing::debug!(
                url,
                ?wait,
                remaining = RETRY_MAX - attempt,
                "retrying request"
            );
            tokio::time::sleep(wait).await;
            attempt += 1;
        }
    }
}

/// go-gitlab's RetryMax: retries after the first attempt.
const RETRY_MAX: u32 = 5;

/// Whether go-gitlab's retryHTTPCheck retries an attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Retry {
    Again,
    Stop,
}

impl Retry {
    fn after_status(status: reqwest::StatusCode) -> Retry {
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS
            || (status.is_server_error() && status != reqwest::StatusCode::NOT_IMPLEMENTED)
        {
            Retry::Again
        } else {
            Retry::Stop
        }
    }

    /// Only failures before the request reached the server (DNS, dial,
    /// connection refused, TLS handshake) are retried.
    fn after_error(error: &reqwest::Error) -> Retry {
        if error.is_connect() {
            Retry::Again
        } else {
            Retry::Stop
        }
    }
}

/// go-gitlab rateLimitBackoff with retryablehttp's 100ms..400ms: until the
/// RateLimit-Reset time when that is later, else 100ms doubled per attempt
/// when the header is absent, plus up to 300ms of jitter.
fn rate_limit_backoff(attempt: u32, headers: &reqwest::header::HeaderMap) -> std::time::Duration {
    const MIN: std::time::Duration = std::time::Duration::from_millis(100);
    const MAX: std::time::Duration = std::time::Duration::from_millis(400);
    let jitter = (MAX - MIN).mul_f64(rand::random::<f64>());
    let wait = match headers.get("RateLimit-Reset") {
        Some(value) => {
            let reset = value
                .to_str()
                .ok()
                .and_then(|text| text.parse::<i64>().ok())
                .filter(|&reset| reset > 0)
                .and_then(|reset| u64::try_from(reset).ok())
                .map(|reset| std::time::UNIX_EPOCH + std::time::Duration::from_secs(reset));
            reset
                .and_then(|reset| reset.duration_since(std::time::SystemTime::now()).ok())
                .filter(|&until| until > MIN)
                .unwrap_or(MIN)
        }
        None => MIN.saturating_mul(1 << attempt.min(31)),
    };
    wait + jitter
}

/// go-gitlab retryHTTPBackoff for service interruptions: retryablehttp
/// LinearJitterBackoff between 700ms and 900ms, times the attempt number.
fn service_backoff(attempt: u32) -> std::time::Duration {
    const MIN: std::time::Duration = std::time::Duration::from_millis(700);
    const MAX: std::time::Duration = std::time::Duration::from_millis(900);
    (MIN + (MAX - MIN).mul_f64(rand::random::<f64>())) * (attempt + 1)
}

impl GitLabProjectView {
    /// The zoekt.* settings Go's fetchProjects writes for a project.
    fn settings(&self) -> Result<GitSettings, zoekt_index::GoUrlError> {
        let url = self.http_url_to_repo.parse::<zoekt_index::GoUrl>()?;
        let mut settings = GitSettings::default();
        settings.set("zoekt.web-url-type", "gitlab".to_owned());
        settings.set("zoekt.web-url", self.web_url.clone());
        let name: CleanPath = [url.hostname(), self.path_with_namespace.as_str()]
            .into_iter()
            .collect();
        settings.set("zoekt.name", name.as_str().to_owned());
        settings.set("zoekt.gitlab-stars", self.star_count.to_string());
        settings.set("zoekt.gitlab-forks", self.forks_count.to_string());
        settings.set_archived(self.archive);
        settings.set_fork(self.fork);
        settings.set_privacy(if self.visibility == "public" {
            Privacy::Public
        } else {
            Privacy::Private
        });
        Ok(settings)
    }
}

impl From<GitLabProject> for GitLabProjectView {
    fn from(project: GitLabProject) -> GitLabProjectView {
        GitLabProjectView {
            id: project.id,
            content: match project.default_branch.as_deref() {
                None | Some("") => ProjectContent::Empty,
                Some(_) => ProjectContent::Populated,
            },
            namespace_kind: project.namespace.kind,
            name_with_namespace: project.name_with_namespace,
            path_with_namespace: project.path_with_namespace,
            http_url_to_repo: project.http_url_to_repo,
            web_url: project.web_url,
            star_count: project.star_count,
            forks_count: project.forks_count,
            archive: if project.archived {
                ArchiveState::Archived
            } else {
                ArchiveState::Active
            },
            fork: match project.forked_from_project {
                Some(_) => ForkState::Fork,
                None => ForkState::Source,
            },
            visibility: project.visibility,
        }
    }
}

impl From<&GitLabArgs> for ProjectQuery {
    fn from(args: &GitLabArgs) -> ProjectQuery {
        ProjectQuery {
            membership: if args.membership {
                Membership::MemberOnly
            } else {
                Membership::Any
            },
            visibility: if args.public {
                VisibilityScope::PublicOnly
            } else {
                VisibilityScope::All
            },
            archived: if args.no_archived {
                ArchivedRepos::Exclude
            } else {
                ArchivedRepos::Include
            },
            activity: args
                .last_activity_after
                .map_or(ActivityCutoff::Any, ActivityCutoff::After),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn limit(value: &str) -> reqwest::header::HeaderMap {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("RateLimit-Limit", value.parse().expect("header value"));
        headers
    }

    #[test]
    fn retries_rate_limits_and_server_errors() {
        use reqwest::StatusCode;
        for status in [
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::BAD_GATEWAY,
            StatusCode::SERVICE_UNAVAILABLE,
        ] {
            assert_eq!(Retry::after_status(status), Retry::Again, "{status}");
        }
        for status in [
            StatusCode::OK,
            StatusCode::NOT_FOUND,
            StatusCode::UNAUTHORIZED,
            StatusCode::NOT_IMPLEMENTED,
        ] {
            assert_eq!(Retry::after_status(status), Retry::Stop, "{status}");
        }
    }

    #[test]
    fn rate_limit_backoff_doubles_without_reset() {
        let headers = reqwest::header::HeaderMap::new();
        for (attempt, base) in [(0, 100), (1, 200), (3, 800)] {
            let wait = rate_limit_backoff(attempt, &headers);
            assert!(wait >= Duration::from_millis(base), "{attempt}: {wait:?}");
            assert!(
                wait <= Duration::from_millis(base + 300),
                "{attempt}: {wait:?}"
            );
        }
    }

    #[test]
    fn rate_limit_backoff_waits_for_reset() {
        let reset = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after epoch")
            .as_secs()
            + 3;
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            "RateLimit-Reset",
            reset.to_string().parse().expect("header value"),
        );
        let wait = rate_limit_backoff(0, &headers);
        assert!(
            wait > Duration::from_secs(1) && wait <= Duration::from_millis(3300),
            "{wait:?}"
        );
        headers.insert("RateLimit-Reset", "1".parse().expect("header value"));
        let wait = rate_limit_backoff(4, &headers);
        assert!(
            wait >= Duration::from_millis(100) && wait <= Duration::from_millis(400),
            "{wait:?}"
        );
    }

    #[test]
    fn service_backoff_grows_linearly() {
        for attempt in 0..3 {
            let wait = service_backoff(attempt);
            assert!(
                wait >= Duration::from_millis(700) * (attempt + 1),
                "{wait:?}"
            );
            assert!(
                wait <= Duration::from_millis(900) * (attempt + 1),
                "{wait:?}"
            );
        }
    }

    #[test]
    fn limiter_is_configured_from_rate_limit_limit() {
        let now = Instant::now();
        let RateLimiter::Limited(bucket) = RateLimiter::from_headers(&limit("120"), now) else {
            panic!("limited");
        };
        assert!((bucket.rate - 1.32).abs() < 1e-9);
        assert_eq!(bucket.burst, 1.0);
        let RateLimiter::Limited(bucket) = RateLimiter::from_headers(&limit("600"), now) else {
            panic!("limited");
        };
        assert_eq!(bucket.burst, 3.0);
        for value in ["0", "-5", "abc", "NaN"] {
            assert!(
                matches!(
                    RateLimiter::from_headers(&limit(value), now),
                    RateLimiter::Unlimited
                ),
                "{value}"
            );
        }
        assert!(matches!(
            RateLimiter::from_headers(&reqwest::header::HeaderMap::new(), now),
            RateLimiter::Unlimited
        ));
    }

    #[test]
    fn token_bucket_paces_requests() {
        let now = Instant::now();
        let mut limiter = RateLimiter::from_headers(&limit("120"), now);
        assert_eq!(limiter.reserve(now), Duration::ZERO);
        let wait = limiter.reserve(now);
        assert!((wait.as_secs_f64() - 1.0 / 1.32).abs() < 1e-6, "{wait:?}");
        // A second reservation in debt waits for both tokens.
        let wait = limiter.reserve(now);
        assert!((wait.as_secs_f64() - 2.0 / 1.32).abs() < 1e-6, "{wait:?}");
        // Refilled after enough idle time, but never past the burst.
        let later = now + Duration::from_secs(60);
        assert_eq!(limiter.reserve(later), Duration::ZERO);
        assert!(limiter.reserve(later) > Duration::ZERO);
    }

    #[test]
    fn unconfigured_limiter_never_waits() {
        let now = Instant::now();
        assert_eq!(RateLimiter::Unconfigured.reserve(now), Duration::ZERO);
        assert_eq!(RateLimiter::Unlimited.reserve(now), Duration::ZERO);
    }

    use crate::test_support::{FakeHost, Reply};

    #[derive(Debug, clap::Parser)]
    struct Cli {
        #[command(flatten)]
        args: GitLabArgs,
    }

    fn args(argv: &[&str]) -> GitLabArgs {
        <Cli as clap::Parser>::try_parse_from(
            ["gitlab", "--dest", "/data"]
                .into_iter()
                .chain(argv.iter().copied()),
        )
        .expect("parses")
        .args
    }

    fn client(url: &str) -> GitLabClient {
        GitLabClient::new(&url.parse().expect("url"), Secret::from("glpat".to_owned()))
    }

    const PROJECT: &str = r#"{
        "id": 42,
        "default_branch": "main",
        "namespace": {"kind": "group", "full_path": "acme"},
        "name_with_namespace": "Acme / Widget",
        "path_with_namespace": "acme/widget",
        "http_url_to_repo": "https://gitlab.example.com/acme/widget.git",
        "web_url": "https://gitlab.example.com/acme/widget",
        "star_count": 5,
        "forks_count": 2,
        "archived": true,
        "forked_from_project": {"id": 1},
        "visibility": "internal"
    }"#;

    fn project(json: &str) -> GitLabProjectView {
        GitLabProjectView::from(serde_json::from_str::<GitLabProject>(json).expect("project"))
    }

    fn expected(pairs: &[(&'static str, &str)]) -> GitSettings {
        let mut settings = GitSettings::default();
        for (key, value) in pairs {
            settings.set(key, (*value).to_owned());
        }
        settings
    }

    #[test]
    fn client_base_ends_with_api_v4() {
        for (url, base) in [
            ("https://gitlab.com/api/v4/", "https://gitlab.com/api/v4/"),
            ("https://gitlab.com/api/v4", "https://gitlab.com/api/v4/"),
            (
                "https://gitlab.example.com",
                "https://gitlab.example.com/api/v4/",
            ),
            (
                "https://example.com/gitlab/",
                "https://example.com/gitlab/api/v4/",
            ),
        ] {
            assert_eq!(client(url).base.to_string(), base, "{url}");
        }
    }

    #[test]
    fn parses_a_project() {
        assert_eq!(
            project(PROJECT),
            GitLabProjectView {
                id: GitLabProjectId(42),
                content: ProjectContent::Populated,
                namespace_kind: "group".to_owned(),
                name_with_namespace: "Acme / Widget".to_owned(),
                path_with_namespace: "acme/widget".to_owned(),
                http_url_to_repo: "https://gitlab.example.com/acme/widget.git".to_owned(),
                web_url: "https://gitlab.example.com/acme/widget".to_owned(),
                star_count: 5,
                forks_count: 2,
                archive: ArchiveState::Archived,
                fork: ForkState::Fork,
                visibility: "internal".to_owned(),
            }
        );
    }

    #[test]
    fn project_without_default_branch_is_empty() {
        let missing = PROJECT.replace(r#""default_branch": "main","#, "");
        assert_eq!(project(&missing).content, ProjectContent::Empty);
        let null = PROJECT.replace(r#""main""#, "null");
        assert_eq!(project(&null).content, ProjectContent::Empty);
        let blank = PROJECT.replace(r#""main""#, r#""""#);
        assert_eq!(project(&blank).content, ProjectContent::Empty);
    }

    #[test]
    fn project_without_fork_parent_is_a_source() {
        let source = PROJECT.replace(r#""forked_from_project": {"id": 1},"#, "");
        assert_eq!(project(&source).fork, ForkState::Source);
        let null = PROJECT.replace(r#"{"id": 1}"#, "null");
        assert_eq!(project(&null).fork, ForkState::Source);
    }

    #[test]
    fn settings_describe_the_project() {
        assert_eq!(
            project(PROJECT).settings().expect("settings"),
            expected(&[
                ("zoekt.archived", "1"),
                ("zoekt.fork", "1"),
                ("zoekt.gitlab-forks", "2"),
                ("zoekt.gitlab-stars", "5"),
                ("zoekt.name", "gitlab.example.com/acme/widget"),
                ("zoekt.public", "0"),
                ("zoekt.web-url", "https://gitlab.example.com/acme/widget"),
                ("zoekt.web-url-type", "gitlab"),
            ])
        );
    }

    #[test]
    fn only_public_visibility_marks_a_project_public() {
        let public = project(&PROJECT.replace(r#""internal""#, r#""public""#));
        let mut want = public.settings().expect("settings");
        want.set("zoekt.public", "1".to_owned());
        assert_eq!(public.settings().expect("settings"), want);
        let private = project(&PROJECT.replace(r#""internal""#, r#""private""#));
        let mut want = private.settings().expect("settings");
        want.set("zoekt.public", "0".to_owned());
        assert_eq!(private.settings().expect("settings"), want);
    }

    #[test]
    fn settings_reject_an_unparseable_clone_url() {
        let mut broken = project(PROJECT);
        broken.http_url_to_repo = "://bad".to_owned();
        assert!(broken.settings().is_err());
    }

    #[test]
    fn query_defaults_list_everything() {
        assert_eq!(
            ProjectQuery::from(&args(&[])),
            ProjectQuery {
                membership: Membership::Any,
                visibility: VisibilityScope::All,
                archived: ArchivedRepos::Include,
                activity: ActivityCutoff::Any,
            }
        );
        assert_eq!(args(&[]).url.to_string(), "https://gitlab.com/api/v4/");
    }

    #[test]
    fn query_reflects_the_flags() {
        assert_eq!(
            ProjectQuery::from(&args(&[
                "--membership",
                "--public",
                "--no-archived",
                "--last-activity-after",
                "2024-01-02",
            ])),
            ProjectQuery {
                membership: Membership::MemberOnly,
                visibility: VisibilityScope::PublicOnly,
                archived: ArchivedRepos::Exclude,
                activity: ActivityCutoff::After(
                    chrono::NaiveDate::from_ymd_opt(2024, 1, 2).expect("date")
                ),
            }
        );
    }

    #[tokio::test]
    async fn lists_projects_with_go_gitlab_query_and_headers() {
        let target = "/api/v4/projects?archived=false&id_after=5&last_activity_after=2024-01-02T00%3A00%3A00Z&membership=true&order_by=id&per_page=100&sort=asc&visibility=public";
        let host = FakeHost::start(vec![(target, Reply::ok(&format!("[{PROJECT}]")))]).await;
        let query = ProjectQuery {
            membership: Membership::MemberOnly,
            visibility: VisibilityScope::PublicOnly,
            archived: ArchivedRepos::Exclude,
            activity: ActivityCutoff::After(
                chrono::NaiveDate::from_ymd_opt(2024, 1, 2).expect("date"),
            ),
        };
        let projects = client(&host.base)
            .list_projects(&query, ProjectCursor::After(GitLabProjectId(5)))
            .await
            .expect("projects");
        assert_eq!(projects, [project(PROJECT)]);
        assert_eq!(host.targets(), [target]);
        assert_eq!(host.header(0, "private-token"), "glpat");
        assert_eq!(host.header(0, "user-agent"), USER_AGENT);
        assert_eq!(host.header(0, "accept"), "application/json");
    }

    #[tokio::test]
    async fn first_page_of_an_unfiltered_listing() {
        let target = "/api/v4/projects?membership=false&order_by=id&per_page=100&sort=asc";
        let host = FakeHost::start(vec![(target, Reply::ok("[]"))]).await;
        let query = ProjectQuery::from(&args(&[]));
        let projects = client(&host.base)
            .list_projects(&query, ProjectCursor::Start)
            .await
            .expect("projects");
        assert!(projects.is_empty());
        assert_eq!(host.targets(), [target]);
    }

    #[tokio::test]
    async fn client_error_status_is_not_retried() {
        let host = FakeHost::start(Vec::new()).await;
        let query = ProjectQuery::from(&args(&[]));
        match client(&host.base)
            .list_projects(&query, ProjectCursor::Start)
            .await
        {
            Err(GitLabError::Status { url, status }) => {
                assert_eq!(
                    url,
                    format!(
                        "{}/api/v4/projects?membership=false&order_by=id&per_page=100&sort=asc",
                        host.base
                    )
                );
                assert_eq!(status, reqwest::StatusCode::NOT_FOUND);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(host.targets().len(), 1);
    }

    #[tokio::test]
    async fn first_response_configures_the_rate_limiter_once() {
        let host = FakeHost::start(vec![(
            "/api/v4/projects?membership=false&order_by=id&per_page=100&sort=asc",
            Reply {
                status: 200,
                headers: vec![("RateLimit-Limit", "6000".to_owned())],
                body: "[]".to_owned(),
            },
        )])
        .await;
        let client = client(&host.base);
        client
            .list_projects(&ProjectQuery::from(&args(&[])), ProjectCursor::Start)
            .await
            .expect("projects");
        let RateLimiter::Limited(bucket) = &*client.limiter() else {
            panic!("expected a limited rate");
        };
        assert!((bucket.rate - 66.0).abs() < 1e-9, "{}", bucket.rate);
        assert_eq!(bucket.burst, 33.0);
    }
}
