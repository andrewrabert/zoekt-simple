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

#[cfg(test)]
mod tests {
    use super::*;

    fn mirrors(yaml: &str) -> Vec<MirrorSource> {
        let parsed: ConfigYaml = serde_norway::from_str(yaml).expect("parses");
        Config::try_from(parsed)
            .expect("converts")
            .mirrors
            .into_iter()
            .map(|entry| entry.0)
            .collect()
    }

    fn only(yaml: &str) -> MirrorSource {
        let mut sources = mirrors(yaml);
        assert_eq!(sources.len(), 1);
        sources.remove(0)
    }

    #[test]
    fn text_duration_parses_with_go_syntax() {
        assert_eq!(
            NanoDuration::try_from(YamlDuration::Text("1m30s".to_owned())),
            Ok(NanoDuration(90_000_000_000))
        );
        assert_eq!(
            NanoDuration::try_from(YamlDuration::Text("0".to_owned())),
            Ok(NanoDuration(0))
        );
    }

    #[test]
    fn integer_duration_is_invalid() {
        assert_eq!(
            NanoDuration::try_from(YamlDuration::Nanos(1_000_000_000)),
            Err(ParseDurationError::Invalid("1000000000".to_owned()))
        );
    }

    #[test]
    fn unitless_text_duration_is_missing_its_unit() {
        assert_eq!(
            NanoDuration::try_from(YamlDuration::Text("15".to_owned())),
            Err(ParseDurationError::MissingUnit("15".to_owned()))
        );
    }

    #[test]
    fn unknown_top_level_keys_are_ignored() {
        let parsed: ConfigYaml =
            serde_norway::from_str("surprise: 1\nlisten: x\n").expect("parses");
        assert_eq!(parsed.listen, "x");
    }

    #[test]
    fn github_mirror_defaults_exclude_archived_and_forks_and_delete_stale() {
        let MirrorSource::GitHub(github) = only("mirrors:\n  - github:\n      org: acme\n") else {
            panic!("expected GitHub");
        };
        assert_eq!(github.org, "acme");
        assert_eq!(github.url, "");
        assert_eq!(github.token, CredentialRef::default());
        assert_eq!(github.archived, ArchivedRepos::Exclude);
        assert_eq!(github.forks, ForkedRepos::Exclude);
        assert_eq!(github.keep_deleted, StaleRepos::Delete);
        assert_eq!(github.discover_orgs, OrgDiscovery::Configured);
    }

    #[test]
    fn github_mirror_reads_every_field() {
        let MirrorSource::GitHub(github) = only(
            "mirrors:\n  - github:\n      org: o\n      user: u\n      orgs: [o1, o2]\n      users: [u1]\n      url: https://ghe.example.com\n      token: tok\n      name: ^n\n      exclude_repos: x\n      topics: [t1]\n      exclude_topics: [t2]\n      visibility: [private]\n      archived: true\n      forks: true\n      keep_deleted: true\n      discover_orgs: true\n      include: [o1]\n      exclude: [o2]\n",
        ) else {
            panic!("expected GitHub");
        };
        assert_eq!(github.org, "o");
        assert_eq!(github.user, "u");
        assert_eq!(github.orgs, ["o1", "o2"]);
        assert_eq!(github.users, ["u1"]);
        assert_eq!(github.url, "https://ghe.example.com");
        assert_eq!(github.token, CredentialRef::from("tok".to_owned()));
        assert_eq!(github.name, "^n");
        assert_eq!(github.exclude_repos, "x");
        assert_eq!(github.topics, ["t1"]);
        assert_eq!(github.exclude_topics, ["t2"]);
        assert_eq!(github.visibility, ["private"]);
        assert_eq!(github.archived, ArchivedRepos::Include);
        assert_eq!(github.forks, ForkedRepos::Include);
        assert_eq!(github.keep_deleted, StaleRepos::Keep);
        assert_eq!(github.discover_orgs, OrgDiscovery::Discover);
        assert_eq!(github.include, ["o1"]);
        assert_eq!(github.exclude, ["o2"]);
    }

    #[test]
    fn gitlab_mirror_flags_map_to_selection_settings() {
        let MirrorSource::GitLab(gitlab) = only(
            "mirrors:\n  - gitlab:\n      url: https://gitlab.example.com\n      token: t\n      name: n\n      exclude_repos: e\n      only_public: true\n      exclude_user_repos: true\n      archived: true\n      keep_deleted: true\n",
        ) else {
            panic!("expected GitLab");
        };
        assert_eq!(gitlab.url, "https://gitlab.example.com");
        assert_eq!(gitlab.token, CredentialRef::from("t".to_owned()));
        assert_eq!(gitlab.name, "n");
        assert_eq!(gitlab.exclude_repos, "e");
        assert_eq!(gitlab.only_public, VisibilityScope::PublicOnly);
        assert_eq!(gitlab.exclude_user_repos, UserRepos::Exclude);
        assert_eq!(gitlab.archived, ArchivedRepos::Include);
        assert_eq!(gitlab.keep_deleted, StaleRepos::Keep);

        let MirrorSource::GitLab(defaults) = only("mirrors:\n  - gitlab: {}\n") else {
            panic!("expected GitLab");
        };
        assert_eq!(defaults.only_public, VisibilityScope::All);
        assert_eq!(defaults.exclude_user_repos, UserRepos::Include);
        assert_eq!(defaults.archived, ArchivedRepos::Exclude);
        assert_eq!(defaults.keep_deleted, StaleRepos::Delete);
    }

    #[test]
    fn gitea_mirror_reads_its_fields() {
        let MirrorSource::Gitea(gitea) = only(
            "mirrors:\n  - gitea:\n      url: https://gitea.example.com\n      org: o\n      user: u\n      token: t\n      name: n\n      exclude_repos: e\n      topics: [a]\n      exclude_topics: [b]\n      archived: true\n      forks: true\n",
        ) else {
            panic!("expected Gitea");
        };
        assert_eq!(gitea.url, "https://gitea.example.com");
        assert_eq!(gitea.org, "o");
        assert_eq!(gitea.user, "u");
        assert_eq!(gitea.token, CredentialRef::from("t".to_owned()));
        assert_eq!(gitea.name, "n");
        assert_eq!(gitea.exclude_repos, "e");
        assert_eq!(gitea.topics, ["a"]);
        assert_eq!(gitea.exclude_topics, ["b"]);
        assert_eq!(gitea.archived, ArchivedRepos::Include);
        assert_eq!(gitea.forks, ForkedRepos::Include);
        assert_eq!(gitea.keep_deleted, StaleRepos::Delete);
    }

    #[test]
    fn gerrit_mirror_flags_map_to_scopes() {
        let MirrorSource::Gerrit(gerrit) = only(
            "mirrors:\n  - gerrit:\n      url: https://review.example.com\n      credentials: c\n      name: n\n      exclude: e\n      active: true\n      fetch_meta_config: true\n      repo_name_format: project\n      keep_deleted: true\n",
        ) else {
            panic!("expected Gerrit");
        };
        assert_eq!(gerrit.url, "https://review.example.com");
        assert_eq!(gerrit.credentials, CredentialRef::from("c".to_owned()));
        assert_eq!(gerrit.name, "n");
        assert_eq!(gerrit.exclude, "e");
        assert_eq!(gerrit.active, ProjectStateScope::ActiveOnly);
        assert_eq!(gerrit.fetch_meta_config, MetaConfig::Fetch);
        assert_eq!(gerrit.repo_name_format, "project");
        assert_eq!(gerrit.keep_deleted, StaleRepos::Keep);

        let MirrorSource::Gerrit(defaults) = only("mirrors:\n  - gerrit: {}\n") else {
            panic!("expected Gerrit");
        };
        assert_eq!(defaults.active, ProjectStateScope::All);
        assert_eq!(defaults.fetch_meta_config, MetaConfig::Skip);
    }

    #[test]
    fn bitbucket_server_mirror_reads_tls_setting() {
        let MirrorSource::BitbucketServer(bitbucket) = only(
            "mirrors:\n  - bitbucket_server:\n      url: https://bb.example.com\n      project: PRJ\n      credentials: c\n      project_type: PERSONAL\n      disable_tls: true\n      name: n\n      exclude: e\n",
        ) else {
            panic!("expected Bitbucket Server");
        };
        assert_eq!(bitbucket.url, "https://bb.example.com");
        assert_eq!(bitbucket.project, "PRJ");
        assert_eq!(bitbucket.credentials, CredentialRef::from("c".to_owned()));
        assert_eq!(bitbucket.project_type, "PERSONAL");
        assert_eq!(bitbucket.disable_tls, TlsVerification::Skip);
        assert_eq!(bitbucket.name, "n");
        assert_eq!(bitbucket.exclude, "e");
        assert_eq!(bitbucket.keep_deleted, StaleRepos::Delete);

        let MirrorSource::BitbucketServer(defaults) = only("mirrors:\n  - bitbucket_server: {}\n")
        else {
            panic!("expected Bitbucket Server");
        };
        assert_eq!(defaults.disable_tls, TlsVerification::Verify);
    }

    #[test]
    fn gitiles_and_cgit_mirrors_read_url_name_and_exclude() {
        let sources = mirrors(
            "mirrors:\n  - gitiles:\n      url: https://g.example.com\n      name: n\n      exclude: e\n  - cgit:\n      url: https://c.example.com\n      name: m\n      exclude: f\n",
        );
        let [MirrorSource::Gitiles(gitiles), MirrorSource::CGit(cgit)] = sources.as_slice() else {
            panic!("expected Gitiles then CGit, got {sources:?}");
        };
        assert_eq!(
            (
                gitiles.url.as_str(),
                gitiles.name.as_str(),
                gitiles.exclude.as_str()
            ),
            ("https://g.example.com", "n", "e")
        );
        assert_eq!(
            (cgit.url.as_str(), cgit.name.as_str(), cgit.exclude.as_str()),
            ("https://c.example.com", "m", "f")
        );
    }

    #[test]
    fn git_mirror_urls_are_plain_strings_or_detailed_entries() {
        let MirrorSource::Git(git) = only(
            "mirrors:\n  - git:\n      urls:\n        - https://example.com/a.git\n        - url: https://example.com/b.git\n          name: bee\n        - url: https://example.com/c.git\n        - name: nameless\n",
        ) else {
            panic!("expected git");
        };
        assert_eq!(
            git.urls,
            [
                GitRepo::Url("https://example.com/a.git".to_owned()),
                GitRepo::Detailed {
                    url: "https://example.com/b.git".to_owned(),
                    name: "bee".to_owned(),
                },
                GitRepo::Detailed {
                    url: "https://example.com/c.git".to_owned(),
                    name: String::new(),
                },
                GitRepo::Detailed {
                    url: String::new(),
                    name: "nameless".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn entry_without_a_known_host_is_empty() {
        assert!(matches!(only("mirrors:\n  - {}\n"), MirrorSource::Empty));
        assert!(matches!(
            only("mirrors:\n  - svn:\n      url: x\n"),
            MirrorSource::Empty
        ));
    }

    #[test]
    fn first_host_in_go_switch_order_wins() {
        assert!(matches!(
            only(
                "mirrors:\n  - git:\n      urls: [x]\n    gitlab:\n      url: y\n    github:\n      org: z\n"
            ),
            MirrorSource::GitHub(_)
        ));
        assert!(matches!(
            only("mirrors:\n  - cgit:\n      url: x\n    gerrit:\n      url: y\n"),
            MirrorSource::Gerrit(_)
        ));
        assert!(matches!(
            only("mirrors:\n  - git:\n      urls: [x]\n    cgit:\n      url: y\n"),
            MirrorSource::CGit(_)
        ));
    }

    #[test]
    fn mirrors_keep_their_configured_order() {
        let sources =
            mirrors("mirrors:\n  - gitlab: {url: a}\n  - github: {org: b}\n  - gitea: {url: c}\n");
        assert!(matches!(
            sources.as_slice(),
            [
                MirrorSource::GitLab(_),
                MirrorSource::GitHub(_),
                MirrorSource::Gitea(_)
            ]
        ));
    }
}
