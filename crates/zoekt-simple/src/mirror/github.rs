//! `zoekt-simple mirror github` (Zoekt cmd/zoekt-mirror-github).

use std::collections::HashSet;
use std::path::PathBuf;

use super::clone::{
    ArchiveState, CloneError, CloneOutcome, CloneUrl, ForkState, GitSettings, Privacy,
};
use super::delete::{DeleteError, MirroredRepos};
use super::dest::DestDir;
use super::filter::{Admission, Filter, FilterError};
use super::page::NextPage;
use super::selection::{ArchivedRepos, ForkedRepos};
use crate::bare_repo::BareRepo;
use crate::clean_path::CleanPath;
use crate::config::mirror_invocation::GitHubOwner;
use crate::secret::{ApiAuth, Secret};

const USER_AGENT: &str = "go-github/v78.0.0";
const API_VERSION: &str = "2022-11-28";
const MEDIA_TYPE_V3: &str = "application/vnd.github.v3+json";
const ORG_REPOS_ACCEPT: &str =
    "application/vnd.github.mercy-preview+json, application/vnd.github.nebula-preview+json";

#[derive(Debug, clap::Args)]
pub struct GitHubArgs {
    #[arg(long, value_name = "DIR", help = "destination directory")]
    dest: DestDir,
    #[arg(
        long,
        value_name = "URL",
        help = "GitHub Enterprise url. If not set github.com will be used as the host."
    )]
    url: Option<String>,
    #[arg(long, value_name = "ORG", help = "organization to mirror")]
    org: Option<String>,
    #[arg(long, value_name = "USER", help = "user to mirror")]
    user: Option<String>,
    #[arg(
        long,
        value_name = "FILE",
        value_parser = clap::builder::TypedValueParser::map(clap::builder::OsStringValueParser::new(), PathBuf::from),
        help = "file holding API token. If not set defaults to $HOME/.github-token if present, else uses unauthenticated GitHub client."
    )]
    token: Option<PathBuf>,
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
    #[arg(
        long = "visibility",
        value_name = "VISIBILITY",
        help = "filter repos by visibility (public, private, internal). You can add multiple values by setting this more than once."
    )]
    visibility: Vec<String>,
}

/// Which repositories to list and keep (Go reposFilters plus -forks).
#[derive(Debug, Clone, PartialEq, Eq)]
struct GitHubSelection {
    owner: GitHubOwner,
    forks: ForkedRepos,
    archived: ArchivedRepos,
    topics: Vec<String>,
    exclude_topics: Vec<String>,
    visibility: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum GitHubVisibility {
    Reported(String),
    Unreported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RepoCount {
    Reported(i64),
    Unreported,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GitHubRepoView {
    name: String,
    full_name: String,
    html_url: String,
    clone_url: String,
    fork: ForkState,
    archive: ArchiveState,
    privacy: Privacy,
    visibility: GitHubVisibility,
    topics: Vec<String>,
    stars: RepoCount,
    watchers: RepoCount,
    subscribers: RepoCount,
    forks: RepoCount,
}

#[derive(Debug, Clone)]
struct GitHubClient {
    http: reqwest::Client,
    api_base: zoekt_index::GoUrl,
    host: String,
    auth: ApiAuth,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct GitHubRepo {
    name: String,
    full_name: String,
    html_url: String,
    clone_url: String,
    #[serde(default)]
    fork: bool,
    archived: bool,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    visibility: Option<String>,
    #[serde(default)]
    topics: Vec<String>,
    #[serde(default)]
    stargazers_count: Option<i64>,
    #[serde(default)]
    watchers_count: Option<i64>,
    #[serde(default)]
    subscribers_count: Option<i64>,
    #[serde(default)]
    forks_count: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum GitHubError {
    #[error("--org or --user is required when the host is github.com")]
    MissingOwner,
    #[error(transparent)]
    Url(#[from] zoekt_index::GoUrlError),
    #[error(transparent)]
    ReadToken(std::io::Error),
    #[error(transparent)]
    CreateDir(std::io::Error),
    #[error("GET {url:?}")]
    Request { url: String, source: reqwest::Error },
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

impl GitHubArgs {
    pub async fn run(self) -> Result<(), GitHubError> {
        let selection = GitHubSelection::try_from(&self)?;

        // Go newOAuthClient: an explicit token file must exist; the default
        // $HOME/.github-token is optional.
        let auth = match self
            .token
            .as_deref()
            .filter(|path| !path.as_os_str().is_empty())
        {
            Some(path) => {
                ApiAuth::Token(Secret::read_trimmed(path).map_err(GitHubError::ReadToken)?)
            }
            None => {
                let default = PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                    .join(".github-token");
                match Secret::read_trimmed(&default) {
                    Ok(token) => ApiAuth::Token(token),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        ApiAuth::Anonymous
                    }
                    Err(error) => return Err(GitHubError::ReadToken(error)),
                }
            }
        };

        let client = GitHubClient::new(self.url.as_deref().unwrap_or(""), auth)?;
        let dest_dir = self.dest.join(&client.host);
        std::fs::create_dir_all(&dest_dir).map_err(GitHubError::CreateDir)?;

        if let GitHubOwner::User(user) = selection.owner()
            && user.is_empty()
        {
            tracing::info!("no user or org specified, cloning all repos.");
        }
        let mut repos = client.repos(selection.owner()).await?;
        repos.retain(|repo| selection.admits(repo) == Admission::Admitted);

        let filter = Filter::new(
            self.name.as_deref().unwrap_or(""),
            self.exclude.as_deref().unwrap_or(""),
        )?;
        repos.retain(|repo| filter.include(&repo.name) == Admission::Admitted);

        for repo in &repos {
            let settings = repo.settings()?;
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
            let owner = format!(
                "{}{}",
                self.org.as_deref().unwrap_or(""),
                self.user.as_deref().unwrap_or("")
            );
            let prefix = first
                .html_url
                .parse::<zoekt_index::GoUrl>()?
                .with_path(owner);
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

impl GitHubSelection {
    fn owner(&self) -> &GitHubOwner {
        &self.owner
    }

    /// Go filterRepositories plus the fork filter.
    fn admits(&self, repo: &GitHubRepoView) -> Admission {
        if self.archived == ArchivedRepos::Exclude && repo.archive == ArchiveState::Archived {
            return Admission::Rejected;
        }
        if !self.visibility.is_empty() {
            let visibility = match &repo.visibility {
                GitHubVisibility::Reported(visibility) => visibility.as_str(),
                GitHubVisibility::Unreported => "",
            };
            if !self.visibility.iter().any(|wanted| wanted == visibility) {
                return Admission::Rejected;
            }
        }
        let has_topic = |topics: &[String]| topics.iter().any(|topic| repo.topics.contains(topic));
        if !(self.topics.is_empty() || has_topic(self.topics.as_slice()))
            || has_topic(self.exclude_topics.as_slice())
        {
            return Admission::Rejected;
        }
        if self.forks == ForkedRepos::Exclude && repo.fork == ForkState::Fork {
            return Admission::Rejected;
        }
        Admission::Admitted
    }
}

impl TryFrom<&GitHubArgs> for GitHubSelection {
    type Error = GitHubError;

    fn try_from(args: &GitHubArgs) -> Result<GitHubSelection, GitHubError> {
        let url = args.url.as_deref().unwrap_or("");
        let org = args.org.as_deref().unwrap_or("");
        let user = args.user.as_deref().unwrap_or("");
        if url.is_empty() && org.is_empty() && user.is_empty() {
            return Err(GitHubError::MissingOwner);
        }
        let owner = if org.is_empty() {
            GitHubOwner::User(user.to_owned())
        } else {
            GitHubOwner::Org(org.to_owned())
        };
        Ok(GitHubSelection {
            owner,
            forks: if args.forks {
                ForkedRepos::Include
            } else {
                ForkedRepos::Exclude
            },
            archived: if args.no_archived {
                ArchivedRepos::Exclude
            } else {
                ArchivedRepos::Include
            },
            topics: args.topics.clone(),
            exclude_topics: args.exclude_topics.clone(),
            visibility: args.visibility.clone(),
        })
    }
}

impl GitHubClient {
    /// go-github's client for github.com, or for the Enterprise server at
    /// `url` (API under "/api/v3/").
    fn new(url: &str, auth: ApiAuth) -> Result<GitHubClient, GitHubError> {
        let (api_base, host) = if url.is_empty() {
            (
                "https://api.github.com/".parse::<zoekt_index::GoUrl>()?,
                "github.com".to_owned(),
            )
        } else {
            let root = url.parse::<zoekt_index::GoUrl>()?;
            let api = root.resolve_reference(&"/api/v3/".parse()?);
            // go-github WithEnterpriseURLs re-parses the base and ensures
            // the trailing slash and the "api/v3/" suffix.
            let mut base = api.to_string().parse::<zoekt_index::GoUrl>()?;
            let mut path = base.path().to_owned();
            if !path.ends_with('/') {
                path.push('/');
            }
            if !path.ends_with("/api/v3/")
                && !base.host().starts_with("api.")
                && !base.host().contains(".api.")
            {
                path.push_str("api/v3/");
            }
            base = base.with_path(path);
            (base, root.host().to_owned())
        };
        Ok(GitHubClient {
            http: reqwest::Client::new(),
            api_base,
            host,
            auth,
        })
    }

    /// Go getOrgRepos / getUserRepos: every page until an empty one or the
    /// last one. `User("")` lists the authenticated user's repositories.
    async fn repos(&self, listing: &GitHubOwner) -> Result<Vec<GitHubRepoView>, GitHubError> {
        let path = match listing {
            GitHubOwner::Org(org) => format!("orgs/{org}/repos"),
            GitHubOwner::User(user) if user.is_empty() => "user/repos".to_owned(),
            GitHubOwner::User(user) => format!("users/{user}/repos"),
        };
        let mut url = self.api_base.parse_relative(&path)?;
        let mut all = Vec::new();
        loop {
            let (repos, next) = self.page(&url).await?;
            if repos.is_empty() {
                break;
            }
            all.extend(repos);
            match next {
                NextPage::Page(page) => {
                    url = self
                        .api_base
                        .parse_relative(&format!("{path}?page={page}"))?;
                }
                NextPage::Last => break,
            }
        }
        Ok(all)
    }

    /// One listing request; the next page comes from the Link header as
    /// go-github's populatePageValues reads it.
    async fn page(
        &self,
        url: &zoekt_index::GoUrl,
    ) -> Result<(Vec<GitHubRepoView>, NextPage), GitHubError> {
        let url_text = url.to_string();
        let org_listing = url
            .path()
            .starts_with(&format!("{}orgs/", self.api_base.path()));
        let mut request = self
            .http
            .get(&url_text)
            .header(
                reqwest::header::ACCEPT,
                if org_listing {
                    ORG_REPOS_ACCEPT
                } else {
                    MEDIA_TYPE_V3
                },
            )
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .header("X-GitHub-Api-Version", API_VERSION);
        if let ApiAuth::Token(token) = &self.auth {
            request = request.bearer_auth(token.expose());
        }
        let response = request
            .send()
            .await
            .map_err(|source| GitHubError::Request {
                url: url_text.clone(),
                source,
            })?;
        let status = response.status();
        if !status.is_success() {
            return Err(GitHubError::Status {
                url: url_text,
                status,
            });
        }
        let mut next = NextPage::Last;
        if let Some(link) = response
            .headers()
            .get(reqwest::header::LINK)
            .and_then(|value| value.to_str().ok())
        {
            for entry in link.split(',') {
                let segments: Vec<&str> = entry.trim().split(';').collect();
                if segments.len() < 2 {
                    continue;
                }
                let Some(href) = segments[0]
                    .strip_prefix('<')
                    .and_then(|rest| rest.strip_suffix('>'))
                else {
                    continue;
                };
                if href.parse::<zoekt_index::GoUrl>().is_err() {
                    continue;
                }
                let raw_query = href
                    .split_once('#')
                    .map_or(href, |(before, _)| before)
                    .split_once('?')
                    .map_or("", |(_, query)| query);
                let query = zoekt_index::QueryValues::from(raw_query);
                if !query.get("cursor").is_empty() {
                    continue;
                }
                let mut page = query.get("page");
                let since = query.get("since");
                if page.is_empty()
                    && query.get("before").is_empty()
                    && query.get("after").is_empty()
                    && since.is_empty()
                {
                    continue;
                }
                if !since.is_empty() && page.is_empty() {
                    page = since;
                }
                if segments[1..]
                    .iter()
                    .any(|segment| segment.trim() == r#"rel="next""#)
                {
                    next = match page.parse::<u32>() {
                        Ok(page) if page > 0 => NextPage::Page(page),
                        _ => NextPage::Last,
                    };
                }
            }
        }
        let repos: Vec<GitHubRepo> =
            response
                .json()
                .await
                .map_err(|source| GitHubError::Request {
                    url: url_text,
                    source,
                })?;
        Ok((repos.into_iter().map(GitHubRepoView::from).collect(), next))
    }
}

impl GitHubRepoView {
    /// The zoekt.* settings Go's cloneRepos writes for a repository.
    fn settings(&self) -> Result<GitSettings, GitHubError> {
        let url = self.html_url.parse::<zoekt_index::GoUrl>()?;
        let mut settings = GitSettings::default();
        settings.set("zoekt.web-url-type", "github".to_owned());
        settings.set("zoekt.web-url", self.html_url.clone());
        let name: CleanPath = [url.hostname(), self.full_name.as_str()]
            .into_iter()
            .collect();
        settings.set("zoekt.name", name.as_str().to_owned());
        settings.set_archived(self.archive);
        settings.set_fork(self.fork);
        settings.set_privacy(self.privacy);
        for (key, count) in [
            ("zoekt.github-stars", self.stars),
            ("zoekt.github-watchers", self.watchers),
            ("zoekt.github-subscribers", self.subscribers),
            ("zoekt.github-forks", self.forks),
        ] {
            if let RepoCount::Reported(count) = count {
                settings.set(key, count.to_string());
            }
        }
        Ok(settings)
    }
}

impl From<GitHubRepo> for GitHubRepoView {
    fn from(repo: GitHubRepo) -> GitHubRepoView {
        let count = |value: Option<i64>| value.map_or(RepoCount::Unreported, RepoCount::Reported);
        GitHubRepoView {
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
            visibility: repo
                .visibility
                .map_or(GitHubVisibility::Unreported, GitHubVisibility::Reported),
            topics: repo.topics,
            stars: count(repo.stargazers_count),
            watchers: count(repo.watchers_count),
            subscribers: count(repo.subscribers_count),
            forks: count(repo.forks_count),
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
        args: GitHubArgs,
    }

    fn args(argv: &[&str]) -> GitHubArgs {
        <Cli as clap::Parser>::try_parse_from(
            ["github", "--dest", "/data"]
                .into_iter()
                .chain(argv.iter().copied()),
        )
        .expect("parses")
        .args
    }

    fn selection(argv: &[&str]) -> GitHubSelection {
        GitHubSelection::try_from(&args(argv)).expect("selection")
    }

    fn view(json: &str) -> GitHubRepoView {
        GitHubRepoView::from(serde_json::from_str::<GitHubRepo>(json).expect("repo json"))
    }

    const REPO: &str = r#"{
        "name": "widget",
        "full_name": "acme/widget",
        "html_url": "https://github.com/acme/widget",
        "clone_url": "https://github.com/acme/widget.git",
        "fork": true,
        "archived": true,
        "private": true,
        "visibility": "internal",
        "topics": ["rust", "search"],
        "stargazers_count": 10,
        "watchers_count": 11,
        "subscribers_count": 12,
        "forks_count": 13,
        "owner": {"login": "acme"}
    }"#;

    const MINIMAL: &str = r#"{
        "name": "widget",
        "full_name": "acme/widget",
        "html_url": "https://github.com/acme/widget",
        "clone_url": "https://github.com/acme/widget.git",
        "archived": false
    }"#;

    #[test]
    fn selection_requires_an_owner_on_github_com() {
        assert!(matches!(
            GitHubSelection::try_from(&args(&[])),
            Err(GitHubError::MissingOwner)
        ));
    }

    #[test]
    fn selection_prefers_org_over_user() {
        assert_eq!(
            selection(&["--org", "acme", "--user", "bob"]).owner,
            GitHubOwner::Org("acme".to_owned())
        );
        assert_eq!(
            selection(&["--user", "bob"]).owner,
            GitHubOwner::User("bob".to_owned())
        );
    }

    #[test]
    fn enterprise_url_alone_lists_the_authenticated_users_repos() {
        assert_eq!(
            selection(&["--url", "https://ghe.example.com"]).owner,
            GitHubOwner::User(String::new())
        );
    }

    #[test]
    fn selection_flags_default_to_skipping_forks_and_keeping_archived() {
        let defaults = selection(&["--org", "acme"]);
        assert_eq!(defaults.forks, ForkedRepos::Exclude);
        assert_eq!(defaults.archived, ArchivedRepos::Include);
        let flagged = selection(&[
            "--org",
            "acme",
            "--forks",
            "--no-archived",
            "--topic",
            "a",
            "--topic",
            "b",
            "--exclude-topic",
            "c",
            "--visibility",
            "private",
        ]);
        assert_eq!(
            flagged,
            GitHubSelection {
                owner: GitHubOwner::Org("acme".to_owned()),
                forks: ForkedRepos::Include,
                archived: ArchivedRepos::Exclude,
                topics: vec!["a".to_owned(), "b".to_owned()],
                exclude_topics: vec!["c".to_owned()],
                visibility: vec!["private".to_owned()],
            }
        );
    }

    #[test]
    fn parses_a_full_repository() {
        assert_eq!(
            view(REPO),
            GitHubRepoView {
                name: "widget".to_owned(),
                full_name: "acme/widget".to_owned(),
                html_url: "https://github.com/acme/widget".to_owned(),
                clone_url: "https://github.com/acme/widget.git".to_owned(),
                fork: ForkState::Fork,
                archive: ArchiveState::Archived,
                privacy: Privacy::Private,
                visibility: GitHubVisibility::Reported("internal".to_owned()),
                topics: vec!["rust".to_owned(), "search".to_owned()],
                stars: RepoCount::Reported(10),
                watchers: RepoCount::Reported(11),
                subscribers: RepoCount::Reported(12),
                forks: RepoCount::Reported(13),
            }
        );
    }

    #[test]
    fn missing_optional_fields_are_unreported() {
        let repo = view(MINIMAL);
        assert_eq!(repo.fork, ForkState::Source);
        assert_eq!(repo.archive, ArchiveState::Active);
        assert_eq!(repo.privacy, Privacy::Public);
        assert_eq!(repo.visibility, GitHubVisibility::Unreported);
        assert!(repo.topics.is_empty());
        assert_eq!(repo.stars, RepoCount::Unreported);
        assert_eq!(repo.forks, RepoCount::Unreported);
    }

    #[test]
    fn repository_without_archived_flag_does_not_parse() {
        assert!(
            serde_json::from_str::<GitHubRepo>(
                r#"{"name":"a","full_name":"o/a","html_url":"h","clone_url":"c"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn archived_repos_are_rejected_only_when_excluded() {
        let archived = view(REPO);
        let mut keep = selection(&["--org", "acme", "--forks"]);
        assert_eq!(keep.admits(&archived), Admission::Admitted);
        keep.archived = ArchivedRepos::Exclude;
        assert_eq!(keep.admits(&archived), Admission::Rejected);
    }

    #[test]
    fn forks_are_rejected_unless_included() {
        let fork = view(REPO);
        assert_eq!(
            selection(&["--org", "acme"]).admits(&fork),
            Admission::Rejected
        );
        assert_eq!(
            selection(&["--org", "acme", "--forks"]).admits(&fork),
            Admission::Admitted
        );
    }

    #[test]
    fn visibility_filter_matches_the_reported_visibility() {
        let internal = view(REPO);
        let unreported = view(MINIMAL);
        let wants = |values: &[&str]| {
            let mut argv = vec!["--org", "acme", "--forks"];
            for value in values {
                argv.extend(["--visibility", value]);
            }
            selection(&argv)
        };
        assert_eq!(
            wants(&["public", "internal"]).admits(&internal),
            Admission::Admitted
        );
        assert_eq!(wants(&["public"]).admits(&internal), Admission::Rejected);
        assert_eq!(wants(&["public"]).admits(&unreported), Admission::Rejected);
        assert_eq!(wants(&[""]).admits(&unreported), Admission::Admitted);
    }

    #[test]
    fn topics_must_include_one_wanted_and_no_excluded_topic() {
        let tagged = view(REPO);
        let untagged = view(MINIMAL);
        let base = ["--org", "acme", "--forks"];
        let with =
            |extra: &[&str]| selection(&base.iter().chain(extra).copied().collect::<Vec<_>>());
        assert_eq!(
            with(&["--topic", "go", "--topic", "rust"]).admits(&tagged),
            Admission::Admitted
        );
        assert_eq!(
            with(&["--topic", "go"]).admits(&tagged),
            Admission::Rejected
        );
        assert_eq!(
            with(&["--topic", "go"]).admits(&untagged),
            Admission::Rejected
        );
        assert_eq!(
            with(&["--exclude-topic", "search"]).admits(&tagged),
            Admission::Rejected
        );
        assert_eq!(
            with(&["--exclude-topic", "search"]).admits(&untagged),
            Admission::Admitted
        );
        assert_eq!(
            with(&["--topic", "rust", "--exclude-topic", "search"]).admits(&tagged),
            Admission::Rejected
        );
    }

    fn expected(pairs: &[(&'static str, &str)]) -> GitSettings {
        let mut settings = GitSettings::default();
        for (key, value) in pairs {
            settings.set(key, (*value).to_owned());
        }
        settings
    }

    #[test]
    fn settings_carry_web_url_name_flags_and_reported_counts() {
        assert_eq!(
            view(REPO).settings().expect("settings"),
            expected(&[
                ("zoekt.archived", "1"),
                ("zoekt.fork", "1"),
                ("zoekt.github-forks", "13"),
                ("zoekt.github-stars", "10"),
                ("zoekt.github-subscribers", "12"),
                ("zoekt.github-watchers", "11"),
                ("zoekt.name", "github.com/acme/widget"),
                ("zoekt.public", "0"),
                ("zoekt.web-url", "https://github.com/acme/widget"),
                ("zoekt.web-url-type", "github"),
            ])
        );
    }

    #[test]
    fn settings_omit_unreported_counts_and_use_the_hostname() {
        let mut repo = view(MINIMAL);
        repo.html_url = "https://ghe.example.com:8443/acme/widget".to_owned();
        assert_eq!(
            repo.settings().expect("settings"),
            expected(&[
                ("zoekt.archived", "0"),
                ("zoekt.fork", "0"),
                ("zoekt.name", "ghe.example.com/acme/widget"),
                ("zoekt.public", "1"),
                ("zoekt.web-url", "https://ghe.example.com:8443/acme/widget"),
                ("zoekt.web-url-type", "github"),
            ])
        );
    }

    #[test]
    fn settings_reject_an_unparseable_web_url() {
        let mut repo = view(MINIMAL);
        repo.html_url = "://bad".to_owned();
        assert!(matches!(repo.settings(), Err(GitHubError::Url(_))));
    }

    #[test]
    fn client_for_github_com_uses_the_public_api() {
        let client = GitHubClient::new("", ApiAuth::Anonymous).expect("client");
        assert_eq!(client.api_base.to_string(), "https://api.github.com/");
        assert_eq!(client.host, "github.com");
    }

    #[test]
    fn client_for_enterprise_uses_api_v3_at_the_root() {
        for (url, base, host) in [
            (
                "https://ghe.example.com",
                "https://ghe.example.com/api/v3/",
                "ghe.example.com",
            ),
            (
                "https://ghe.example.com/some/path/",
                "https://ghe.example.com/api/v3/",
                "ghe.example.com",
            ),
            (
                "http://ghe.example.com:8080",
                "http://ghe.example.com:8080/api/v3/",
                "ghe.example.com:8080",
            ),
        ] {
            let client = GitHubClient::new(url, ApiAuth::Anonymous).expect("client");
            assert_eq!(client.api_base.to_string(), base, "{url}");
            assert_eq!(client.host, host, "{url}");
        }
    }

    #[test]
    fn client_rejects_an_unparseable_url() {
        assert!(matches!(
            GitHubClient::new("://bad", ApiAuth::Anonymous),
            Err(GitHubError::Url(_))
        ));
    }

    fn link(value: &str) -> Reply {
        Reply {
            status: 200,
            headers: vec![("link", value.to_owned())],
            body: format!("[{MINIMAL}]"),
        }
    }

    async fn next_page(link_header: &str) -> NextPage {
        let host = FakeHost::start(vec![("/api/v3/users/bob/repos", link(link_header))]).await;
        let client = GitHubClient::new(&host.base, ApiAuth::Anonymous).expect("client");
        let url = client
            .api_base
            .parse_relative("users/bob/repos")
            .expect("url");
        let (repos, next) = client.page(&url).await.expect("page");
        assert_eq!(repos.len(), 1);
        next
    }

    #[tokio::test]
    async fn next_page_comes_from_the_rel_next_link() {
        assert_eq!(
            next_page(
                r#"<https://api.github.com/users/bob/repos?page=3>; rel="next", <https://api.github.com/users/bob/repos?page=9>; rel="last""#
            )
            .await,
            NextPage::Page(3)
        );
    }

    #[tokio::test]
    async fn since_stands_in_for_a_missing_page() {
        assert_eq!(
            next_page(r#"<https://api.github.com/users/bob/repos?since=42>; rel="next""#).await,
            NextPage::Page(42)
        );
    }

    #[tokio::test]
    async fn links_without_a_usable_next_page_end_the_listing() {
        for header in [
            r#"<https://api.github.com/x?page=9>; rel="last""#,
            r#"<https://api.github.com/x?page=2>; rel="prev""#,
            r#"<https://api.github.com/x?cursor=abc&page=2>; rel="next""#,
            r#"<https://api.github.com/x?page=0>; rel="next""#,
            r#"<https://api.github.com/x?after=abc>; rel="next""#,
            r#"<https://api.github.com/x?per_page=5>; rel="next""#,
            r#"https://api.github.com/x?page=2; rel="next""#,
            r#"<https://api.github.com/x?page=2>"#,
            "",
        ] {
            assert_eq!(next_page(header).await, NextPage::Last, "{header}");
        }
    }

    #[tokio::test]
    async fn org_listing_follows_pages_and_asks_for_topics() {
        let page = |n: u32, next: &str| Reply {
            status: 200,
            headers: if next.is_empty() {
                Vec::new()
            } else {
                vec![("link", format!(r#"<{next}>; rel="next""#))]
            },
            body: format!(
                r#"[{{"name":"r{n}","full_name":"acme/r{n}","html_url":"https://github.com/acme/r{n}","clone_url":"c","archived":false}}]"#
            ),
        };
        let host = FakeHost::start(vec![
            (
                "/api/v3/orgs/acme/repos",
                page(1, "https://ghe/api/v3/orgs/acme/repos?page=2"),
            ),
            (
                "/api/v3/orgs/acme/repos?page=2",
                page(2, "https://ghe/api/v3/orgs/acme/repos?page=3"),
            ),
            ("/api/v3/orgs/acme/repos?page=3", Reply::ok("[]")),
        ])
        .await;
        let client = GitHubClient::new(&host.base, ApiAuth::Token(Secret::from("tok".to_owned())))
            .expect("client");
        let repos = client
            .repos(&GitHubOwner::Org("acme".to_owned()))
            .await
            .expect("repos");
        let names: Vec<&str> = repos.iter().map(|repo| repo.name.as_str()).collect();
        assert_eq!(names, ["r1", "r2"]);
        assert_eq!(
            host.targets(),
            [
                "/api/v3/orgs/acme/repos",
                "/api/v3/orgs/acme/repos?page=2",
                "/api/v3/orgs/acme/repos?page=3"
            ]
        );
        assert_eq!(host.header(0, "accept"), ORG_REPOS_ACCEPT);
        assert_eq!(host.header(0, "authorization"), "Bearer tok");
        assert_eq!(host.header(0, "user-agent"), USER_AGENT);
        assert_eq!(host.header(0, "x-github-api-version"), API_VERSION);
    }

    #[tokio::test]
    async fn authenticated_user_listing_uses_the_v3_media_type() {
        let host = FakeHost::start(vec![("/api/v3/user/repos", Reply::ok("[]"))]).await;
        let client = GitHubClient::new(&host.base, ApiAuth::Anonymous).expect("client");
        let repos = client
            .repos(&GitHubOwner::User(String::new()))
            .await
            .expect("repos");
        assert!(repos.is_empty());
        assert_eq!(host.targets(), ["/api/v3/user/repos"]);
        assert_eq!(host.header(0, "accept"), MEDIA_TYPE_V3);
        assert_eq!(host.header(0, "authorization"), "");
    }

    #[tokio::test]
    async fn error_status_is_reported_with_the_url() {
        let host = FakeHost::start(Vec::new()).await;
        let client = GitHubClient::new(&host.base, ApiAuth::Anonymous).expect("client");
        match client.repos(&GitHubOwner::User("bob".to_owned())).await {
            Err(GitHubError::Status { url, status }) => {
                assert_eq!(url, format!("{}/api/v3/users/bob/repos", host.base));
                assert_eq!(status, reqwest::StatusCode::NOT_FOUND);
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
