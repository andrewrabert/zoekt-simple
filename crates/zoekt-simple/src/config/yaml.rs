//! YAML wire structs for the config file (Go YAMLConfig and friends) and
//! their conversion into the domain types.

use std::collections::BTreeMap;
use std::path::PathBuf;

use zoekt_index::{NanoDuration, ParseDurationError};

use super::credential::CredentialRef;
use super::mirror_entry::{
    BitbucketServerMirror, CGitMirror, GerritMirror, GitHubMirror, GitLabMirror, GitMirror,
    GitRepo, GiteaMirror, GitilesMirror, MirrorEntry, MirrorSource, OrgDiscovery,
};
use super::{Config, IncludeEntry, IndexConfig, IndexName};
use crate::mirror::bitbucket_server::TlsVerification;
use crate::mirror::gerrit::{MetaConfig, ProjectStateScope};
use crate::mirror::gitlab::{UserRepos, VisibilityScope};
use crate::mirror::selection::{ArchivedRepos, ForkedRepos, StaleRepos};

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub(crate) struct ConfigYaml {
    listen: String,
    data_dir: PathBuf,
    index_dir: PathBuf,
    fetch_interval: Option<YamlDuration>,
    mirror_interval: Option<YamlDuration>,
    index_timeout: Option<YamlDuration>,
    cpu_fraction: f64,
    max_log_age: Option<YamlDuration>,
    branches: BTreeMap<String, Vec<String>>,
    instructions: String,
    instructions_file: PathBuf,
    default_index: String,
    indexes: BTreeMap<String, IndexConfigYaml>,
    mirrors: Vec<MirrorEntryYaml>,
}

/// A YAML scalar destined for a Go `time.Duration`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(untagged)]
enum YamlDuration {
    Nanos(i64),
    Text(String),
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
struct IndexConfigYaml {
    include: Vec<IncludeEntryYaml>,
    exclude: Vec<String>,
    instructions: String,
    instructions_file: PathBuf,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
struct IncludeEntryYaml {
    repo: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    refs: Option<String>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
struct MirrorEntryYaml {
    github: Option<GitHubMirrorYaml>,
    gitlab: Option<GitLabMirrorYaml>,
    gitea: Option<GiteaMirrorYaml>,
    gerrit: Option<GerritMirrorYaml>,
    bitbucket_server: Option<BitbucketServerMirrorYaml>,
    gitiles: Option<GitilesMirrorYaml>,
    cgit: Option<CGitMirrorYaml>,
    git: Option<GitMirrorYaml>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
struct GitHubMirrorYaml {
    org: String,
    user: String,
    orgs: Vec<String>,
    users: Vec<String>,
    url: String,
    token: String,
    name: String,
    exclude_repos: String,
    topics: Vec<String>,
    exclude_topics: Vec<String>,
    visibility: Vec<String>,
    archived: bool,
    forks: bool,
    keep_deleted: bool,
    discover_orgs: bool,
    include: Vec<String>,
    exclude: Vec<String>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
struct GitLabMirrorYaml {
    url: String,
    token: String,
    name: String,
    exclude_repos: String,
    only_public: bool,
    exclude_user_repos: bool,
    archived: bool,
    keep_deleted: bool,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
struct GiteaMirrorYaml {
    url: String,
    org: String,
    user: String,
    token: String,
    name: String,
    exclude_repos: String,
    topics: Vec<String>,
    exclude_topics: Vec<String>,
    archived: bool,
    forks: bool,
    keep_deleted: bool,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
struct GerritMirrorYaml {
    url: String,
    credentials: String,
    name: String,
    exclude: String,
    active: bool,
    fetch_meta_config: bool,
    repo_name_format: String,
    keep_deleted: bool,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
struct BitbucketServerMirrorYaml {
    url: String,
    project: String,
    credentials: String,
    project_type: String,
    disable_tls: bool,
    name: String,
    exclude: String,
    keep_deleted: bool,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
struct GitilesMirrorYaml {
    url: String,
    name: String,
    exclude: String,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
struct CGitMirrorYaml {
    url: String,
    name: String,
    exclude: String,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
struct GitMirrorYaml {
    urls: Vec<GitRepoYaml>,
}

/// A git mirror URL: a plain string or an object with url and name.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(untagged)]
enum GitRepoYaml {
    Url(String),
    Detailed {
        #[serde(default)]
        url: String,
        #[serde(default)]
        name: String,
    },
}

impl TryFrom<ConfigYaml> for Config {
    type Error = ParseDurationError;

    fn try_from(yaml: ConfigYaml) -> Result<Config, ParseDurationError> {
        let duration = |value: Option<YamlDuration>| -> Result<NanoDuration, ParseDurationError> {
            value.map_or(Ok(NanoDuration(0)), NanoDuration::try_from)
        };
        Ok(Config {
            listen: yaml.listen,
            data_dir: yaml.data_dir,
            index_dir: yaml.index_dir,
            fetch_interval: duration(yaml.fetch_interval)?,
            mirror_interval: duration(yaml.mirror_interval)?,
            index_timeout: duration(yaml.index_timeout)?,
            cpu_fraction: yaml.cpu_fraction,
            max_log_age: duration(yaml.max_log_age)?,
            branches: yaml.branches,
            instructions: yaml.instructions,
            instructions_file: yaml.instructions_file,
            default_index: yaml.default_index,
            indexes: yaml
                .indexes
                .into_iter()
                .map(|(name, index)| (IndexName(name), IndexConfig::from(index)))
                .collect(),
            mirrors: yaml.mirrors.into_iter().map(MirrorEntry::from).collect(),
        })
    }
}

/// yaml.v3 decodes a `time.Duration` only from a string through
/// `time.ParseDuration`; integer scalars are rejected ("This used to work in
/// v2, but it's very unfriendly").
impl TryFrom<YamlDuration> for NanoDuration {
    type Error = ParseDurationError;

    fn try_from(value: YamlDuration) -> Result<NanoDuration, ParseDurationError> {
        match value {
            YamlDuration::Text(text) => text.parse(),
            YamlDuration::Nanos(nanos) => Err(ParseDurationError::Invalid(nanos.to_string())),
        }
    }
}

impl From<IndexConfigYaml> for IndexConfig {
    fn from(yaml: IndexConfigYaml) -> IndexConfig {
        IndexConfig {
            include: yaml.include.into_iter().map(IncludeEntry::from).collect(),
            exclude: yaml.exclude,
            instructions: yaml.instructions,
            instructions_file: yaml.instructions_file,
        }
    }
}

impl From<IncludeEntryYaml> for IncludeEntry {
    fn from(yaml: IncludeEntryYaml) -> IncludeEntry {
        IncludeEntry {
            repo: yaml.repo,
            refs: yaml.refs.unwrap_or_default(),
        }
    }
}

/// Go's `switch { case m.GitHub != nil: ... }` order picks the source.
impl From<MirrorEntryYaml> for MirrorEntry {
    fn from(yaml: MirrorEntryYaml) -> MirrorEntry {
        let source = if let Some(github) = yaml.github {
            MirrorSource::GitHub(github.into())
        } else if let Some(gitlab) = yaml.gitlab {
            MirrorSource::GitLab(gitlab.into())
        } else if let Some(gitea) = yaml.gitea {
            MirrorSource::Gitea(gitea.into())
        } else if let Some(gerrit) = yaml.gerrit {
            MirrorSource::Gerrit(gerrit.into())
        } else if let Some(bitbucket) = yaml.bitbucket_server {
            MirrorSource::BitbucketServer(bitbucket.into())
        } else if let Some(gitiles) = yaml.gitiles {
            MirrorSource::Gitiles(gitiles.into())
        } else if let Some(cgit) = yaml.cgit {
            MirrorSource::CGit(cgit.into())
        } else if let Some(git) = yaml.git {
            MirrorSource::Git(git.into())
        } else {
            MirrorSource::Empty
        };
        MirrorEntry(source)
    }
}

impl From<GitHubMirrorYaml> for GitHubMirror {
    fn from(yaml: GitHubMirrorYaml) -> GitHubMirror {
        GitHubMirror {
            org: yaml.org,
            user: yaml.user,
            orgs: yaml.orgs,
            users: yaml.users,
            url: yaml.url,
            token: CredentialRef::from(yaml.token),
            name: yaml.name,
            exclude_repos: yaml.exclude_repos,
            topics: yaml.topics,
            exclude_topics: yaml.exclude_topics,
            visibility: yaml.visibility,
            archived: if yaml.archived {
                ArchivedRepos::Include
            } else {
                ArchivedRepos::Exclude
            },
            forks: if yaml.forks {
                ForkedRepos::Include
            } else {
                ForkedRepos::Exclude
            },
            keep_deleted: if yaml.keep_deleted {
                StaleRepos::Keep
            } else {
                StaleRepos::Delete
            },
            discover_orgs: if yaml.discover_orgs {
                OrgDiscovery::Discover
            } else {
                OrgDiscovery::Configured
            },
            include: yaml.include,
            exclude: yaml.exclude,
        }
    }
}

impl From<GitLabMirrorYaml> for GitLabMirror {
    fn from(yaml: GitLabMirrorYaml) -> GitLabMirror {
        GitLabMirror {
            url: yaml.url,
            token: CredentialRef::from(yaml.token),
            name: yaml.name,
            exclude_repos: yaml.exclude_repos,
            only_public: if yaml.only_public {
                VisibilityScope::PublicOnly
            } else {
                VisibilityScope::All
            },
            exclude_user_repos: if yaml.exclude_user_repos {
                UserRepos::Exclude
            } else {
                UserRepos::Include
            },
            archived: if yaml.archived {
                ArchivedRepos::Include
            } else {
                ArchivedRepos::Exclude
            },
            keep_deleted: if yaml.keep_deleted {
                StaleRepos::Keep
            } else {
                StaleRepos::Delete
            },
        }
    }
}

impl From<GiteaMirrorYaml> for GiteaMirror {
    fn from(yaml: GiteaMirrorYaml) -> GiteaMirror {
        GiteaMirror {
            url: yaml.url,
            org: yaml.org,
            user: yaml.user,
            token: CredentialRef::from(yaml.token),
            name: yaml.name,
            exclude_repos: yaml.exclude_repos,
            topics: yaml.topics,
            exclude_topics: yaml.exclude_topics,
            archived: if yaml.archived {
                ArchivedRepos::Include
            } else {
                ArchivedRepos::Exclude
            },
            forks: if yaml.forks {
                ForkedRepos::Include
            } else {
                ForkedRepos::Exclude
            },
            keep_deleted: if yaml.keep_deleted {
                StaleRepos::Keep
            } else {
                StaleRepos::Delete
            },
        }
    }
}

impl From<GerritMirrorYaml> for GerritMirror {
    fn from(yaml: GerritMirrorYaml) -> GerritMirror {
        GerritMirror {
            url: yaml.url,
            credentials: CredentialRef::from(yaml.credentials),
            name: yaml.name,
            exclude: yaml.exclude,
            active: if yaml.active {
                ProjectStateScope::ActiveOnly
            } else {
                ProjectStateScope::All
            },
            fetch_meta_config: if yaml.fetch_meta_config {
                MetaConfig::Fetch
            } else {
                MetaConfig::Skip
            },
            repo_name_format: yaml.repo_name_format,
            keep_deleted: if yaml.keep_deleted {
                StaleRepos::Keep
            } else {
                StaleRepos::Delete
            },
        }
    }
}

impl From<BitbucketServerMirrorYaml> for BitbucketServerMirror {
    fn from(yaml: BitbucketServerMirrorYaml) -> BitbucketServerMirror {
        BitbucketServerMirror {
            url: yaml.url,
            project: yaml.project,
            credentials: CredentialRef::from(yaml.credentials),
            project_type: yaml.project_type,
            disable_tls: if yaml.disable_tls {
                TlsVerification::Skip
            } else {
                TlsVerification::Verify
            },
            name: yaml.name,
            exclude: yaml.exclude,
            keep_deleted: if yaml.keep_deleted {
                StaleRepos::Keep
            } else {
                StaleRepos::Delete
            },
        }
    }
}

impl From<GitilesMirrorYaml> for GitilesMirror {
    fn from(yaml: GitilesMirrorYaml) -> GitilesMirror {
        GitilesMirror {
            url: yaml.url,
            name: yaml.name,
            exclude: yaml.exclude,
        }
    }
}

impl From<CGitMirrorYaml> for CGitMirror {
    fn from(yaml: CGitMirrorYaml) -> CGitMirror {
        CGitMirror {
            url: yaml.url,
            name: yaml.name,
            exclude: yaml.exclude,
        }
    }
}

impl From<GitMirrorYaml> for GitMirror {
    fn from(yaml: GitMirrorYaml) -> GitMirror {
        GitMirror {
            urls: yaml.urls.into_iter().map(GitRepo::from).collect(),
        }
    }
}

impl From<GitRepoYaml> for GitRepo {
    fn from(yaml: GitRepoYaml) -> GitRepo {
        match yaml {
            GitRepoYaml::Url(url) => GitRepo::Url(url),
            GitRepoYaml::Detailed { url, name } => GitRepo::Detailed { url, name },
        }
    }
}
