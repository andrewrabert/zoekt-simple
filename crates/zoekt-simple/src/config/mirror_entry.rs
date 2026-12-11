//! Mirror sources as configured (Go MirrorEntry and the per-host structs).

use super::credential::CredentialRef;
use crate::mirror::bitbucket_server::TlsVerification;
use crate::mirror::gerrit::{MetaConfig, ProjectStateScope};
use crate::mirror::gitlab::{UserRepos, VisibilityScope};
use crate::mirror::selection::{ArchivedRepos, ForkedRepos, StaleRepos};

/// One entry of the `mirrors` list.
#[derive(Debug, Clone)]
pub struct MirrorEntry(pub(crate) MirrorSource);

/// The code host an entry mirrors; `Empty` when no host key was given.
#[derive(Debug, Clone)]
pub(crate) enum MirrorSource {
    GitHub(GitHubMirror),
    GitLab(GitLabMirror),
    Gitea(GiteaMirror),
    Gerrit(GerritMirror),
    BitbucketServer(BitbucketServerMirror),
    Gitiles(GitilesMirror),
    CGit(CGitMirror),
    Git(GitMirror),
    Empty,
}

/// Whether the GitHub organizations of the token's user are added to the
/// configured ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum OrgDiscovery {
    #[default]
    Configured,
    Discover,
}

#[derive(Debug, Clone)]
pub(crate) struct GitHubMirror {
    pub(crate) org: String,
    pub(crate) user: String,
    pub(crate) orgs: Vec<String>,
    pub(crate) users: Vec<String>,
    pub(crate) url: String,
    pub(crate) token: CredentialRef,
    pub(crate) name: String,
    pub(crate) exclude_repos: String,
    pub(crate) topics: Vec<String>,
    pub(crate) exclude_topics: Vec<String>,
    pub(crate) visibility: Vec<String>,
    pub(crate) archived: ArchivedRepos,
    pub(crate) forks: ForkedRepos,
    pub(crate) keep_deleted: StaleRepos,
    pub(crate) discover_orgs: OrgDiscovery,
    pub(crate) include: Vec<String>,
    pub(crate) exclude: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct GitLabMirror {
    pub(crate) url: String,
    pub(crate) token: CredentialRef,
    pub(crate) name: String,
    pub(crate) exclude_repos: String,
    pub(crate) only_public: VisibilityScope,
    pub(crate) exclude_user_repos: UserRepos,
    pub(crate) archived: ArchivedRepos,
    pub(crate) keep_deleted: StaleRepos,
}

#[derive(Debug, Clone)]
pub(crate) struct GiteaMirror {
    pub(crate) url: String,
    pub(crate) org: String,
    pub(crate) user: String,
    pub(crate) token: CredentialRef,
    pub(crate) name: String,
    pub(crate) exclude_repos: String,
    pub(crate) topics: Vec<String>,
    pub(crate) exclude_topics: Vec<String>,
    pub(crate) archived: ArchivedRepos,
    pub(crate) forks: ForkedRepos,
    pub(crate) keep_deleted: StaleRepos,
}

#[derive(Debug, Clone)]
pub(crate) struct GerritMirror {
    pub(crate) url: String,
    pub(crate) credentials: CredentialRef,
    pub(crate) name: String,
    pub(crate) exclude: String,
    pub(crate) active: ProjectStateScope,
    pub(crate) fetch_meta_config: MetaConfig,
    pub(crate) repo_name_format: String,
    pub(crate) keep_deleted: StaleRepos,
}

#[derive(Debug, Clone)]
pub(crate) struct BitbucketServerMirror {
    pub(crate) url: String,
    pub(crate) project: String,
    pub(crate) credentials: CredentialRef,
    pub(crate) project_type: String,
    pub(crate) disable_tls: TlsVerification,
    pub(crate) name: String,
    pub(crate) exclude: String,
    pub(crate) keep_deleted: StaleRepos,
}

#[derive(Debug, Clone)]
pub(crate) struct GitilesMirror {
    pub(crate) url: String,
    pub(crate) name: String,
    pub(crate) exclude: String,
}

#[derive(Debug, Clone)]
pub(crate) struct CGitMirror {
    pub(crate) url: String,
    pub(crate) name: String,
    pub(crate) exclude: String,
}

#[derive(Debug, Clone)]
pub(crate) struct GitMirror {
    pub(crate) urls: Vec<GitRepo>,
}

/// A plain git repository to mirror: a bare URL, or a URL with a display name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GitRepo {
    Url(String),
    Detailed { url: String, name: String },
}

impl MirrorEntry {
    pub(crate) fn source(&self) -> &MirrorSource {
        &self.0
    }
}

impl GitRepo {
    pub(crate) fn url(&self) -> &str {
        match self {
            GitRepo::Url(url) | GitRepo::Detailed { url, .. } => url,
        }
    }

    /// The configured name; empty for a bare URL.
    pub(crate) fn name(&self) -> &str {
        match self {
            GitRepo::Url(_) => "",
            GitRepo::Detailed { name, .. } => name,
        }
    }

    pub(crate) fn with_name(&self, name: String) -> GitRepo {
        GitRepo::Detailed {
            url: self.url().to_owned(),
            name,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_url_repo_has_no_name() {
        let repo = GitRepo::Url("https://example.com/a.git".to_owned());
        assert_eq!(repo.url(), "https://example.com/a.git");
        assert_eq!(repo.name(), "");
    }

    #[test]
    fn detailed_repo_exposes_url_and_name() {
        let repo = GitRepo::Detailed {
            url: "https://example.com/a.git".to_owned(),
            name: "alpha".to_owned(),
        };
        assert_eq!(repo.url(), "https://example.com/a.git");
        assert_eq!(repo.name(), "alpha");
    }

    #[test]
    fn renaming_keeps_the_url() {
        let bare = GitRepo::Url("https://example.com/a.git".to_owned());
        assert_eq!(
            bare.with_name("^a$".to_owned()),
            GitRepo::Detailed {
                url: "https://example.com/a.git".to_owned(),
                name: "^a$".to_owned(),
            }
        );
        let detailed = GitRepo::Detailed {
            url: "u".to_owned(),
            name: "old".to_owned(),
        };
        assert_eq!(
            detailed.with_name("new".to_owned()),
            GitRepo::Detailed {
                url: "u".to_owned(),
                name: "new".to_owned(),
            }
        );
    }

    #[test]
    fn org_discovery_defaults_to_configured_orgs() {
        assert_eq!(OrgDiscovery::default(), OrgDiscovery::Configured);
    }
}
