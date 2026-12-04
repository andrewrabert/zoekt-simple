//! One mirror subcommand run (Go ConfigEntry as dispatched by ExecuteMirror).

use std::path::{Path, PathBuf};
use std::process::Stdio;

use base64::Engine;

use super::mirror_entry::{
    BitbucketServerMirror, CGitMirror, GerritMirror, GitHubMirror, GitLabMirror, GitRepo,
    GiteaMirror, GitilesMirror,
};
use crate::clean_path::CleanPath;
use crate::mirror::bitbucket_server::TlsVerification;
use crate::mirror::gerrit::{MetaConfig, ProjectStateScope};
use crate::mirror::gitlab::{UserRepos, VisibilityScope};
use crate::mirror::selection::{ArchivedRepos, ForkedRepos, StaleRepos};
use crate::secret::SecretFile;

/// The zoekt-simple executable, which runs the mirror subcommands.
#[derive(Debug, Clone)]
pub struct SelfExe(PathBuf);

/// A mirror subcommand chosen once, at conversion, by Go ExecuteMirror's
/// dispatch rule; `Inert` is an entry Go logged as "ignoring config".
#[derive(Debug, Clone)]
pub(crate) enum MirrorInvocation {
    GitHub {
        mirror: GitHubMirror,
        owner: GitHubOwner,
        token: SecretFile,
    },
    Gitiles {
        mirror: GitilesMirror,
    },
    CGit {
        mirror: CGitMirror,
    },
    BitbucketServer {
        mirror: BitbucketServerMirror,
        credentials: SecretFile,
    },
    GitLab {
        mirror: GitLabMirror,
        token: SecretFile,
    },
    Gerrit {
        mirror: GerritMirror,
        http_credentials: SecretFile,
    },
    Gitea {
        mirror: GiteaMirror,
        token: SecretFile,
    },
    GitClone {
        repo: GitRepo,
    },
    Inert,
}

/// Whose GitHub repositories to list. `User("")` lists the authenticated
/// user's repositories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GitHubOwner {
    Org(String),
    User(String),
}

/// The display name of a plain git mirror (Go gitMirrorDisplayName).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct GitMirrorName(String);

#[derive(Debug)]
pub(crate) enum MirrorCommand {
    Spawn(Box<tokio::process::Command>),
    Ignored,
}

#[derive(Debug, Clone)]
pub(crate) enum ScopedMirror {
    Matched(Box<MirrorInvocation>),
    Unmatched,
}

impl SelfExe {
    pub fn current() -> std::io::Result<SelfExe> {
        std::env::current_exe().map(SelfExe)
    }
}

impl MirrorInvocation {
    /// The subcommand line Go's ExecuteMirror builds for this entry, with
    /// Go's single-dash flags spelled as this binary's kebab-case flags.
    pub(crate) fn command(&self, exe: &SelfExe, repo_dir: &Path) -> MirrorCommand {
        let mut command = tokio::process::Command::new(&exe.0);
        match self {
            MirrorInvocation::GitHub {
                mirror,
                owner,
                token,
            } => {
                command.args(["mirror", "github", "--dest"]).arg(repo_dir);
                if !mirror.url.is_empty() {
                    command.args(["--url", mirror.url.as_str()]);
                }
                match owner {
                    GitHubOwner::User(user) if !user.is_empty() => {
                        command.args(["--user", user.as_str()]);
                    }
                    GitHubOwner::Org(org) if !org.is_empty() => {
                        command.args(["--org", org.as_str()]);
                    }
                    GitHubOwner::User(_) | GitHubOwner::Org(_) => {}
                }
                if !mirror.name.is_empty() {
                    command.args(["--name", mirror.name.as_str()]);
                }
                if !mirror.exclude_repos.is_empty() {
                    command.args(["--exclude", mirror.exclude_repos.as_str()]);
                }
                if let SecretFile::Path(path) = token {
                    command.arg("--token").arg(path);
                }
                for topic in &mirror.topics {
                    command.args(["--topic", topic.as_str()]);
                }
                for topic in &mirror.exclude_topics {
                    command.args(["--exclude-topic", topic.as_str()]);
                }
                if mirror.archived == ArchivedRepos::Exclude {
                    command.arg("--no-archived");
                }
                if mirror.keep_deleted == StaleRepos::Delete {
                    command.arg("--delete");
                }
                if mirror.forks == ForkedRepos::Include {
                    command.arg("--forks");
                }
                for visibility in &mirror.visibility {
                    command.args(["--visibility", visibility.as_str()]);
                }
            }
            MirrorInvocation::Gitiles { mirror } => {
                command
                    .args(["mirror", "gitiles", "--dest"])
                    .arg(repo_dir)
                    .args(["--name", mirror.name.as_str()]);
                if !mirror.exclude.is_empty() {
                    command.args(["--exclude", mirror.exclude.as_str()]);
                }
                command.arg(&mirror.url);
            }
            MirrorInvocation::CGit { mirror } => {
                command
                    .args(["mirror", "gitiles", "--type", "cgit", "--dest"])
                    .arg(repo_dir)
                    .args(["--name", mirror.name.as_str()]);
                if !mirror.exclude.is_empty() {
                    command.args(["--exclude", mirror.exclude.as_str()]);
                }
                command.arg(&mirror.url);
            }
            MirrorInvocation::BitbucketServer {
                mirror,
                credentials,
            } => {
                command
                    .args(["mirror", "bitbucket-server", "--dest"])
                    .arg(repo_dir)
                    .args(["--url", mirror.url.as_str()]);
                if !mirror.project.is_empty() {
                    command.args(["--project", mirror.project.as_str()]);
                }
                if mirror.disable_tls == TlsVerification::Skip {
                    command.arg("--disable-tls");
                }
                if !mirror.project_type.is_empty() {
                    command.args(["--type", mirror.project_type.as_str()]);
                }
                if !mirror.name.is_empty() {
                    command.args(["--name", mirror.name.as_str()]);
                }
                if !mirror.exclude.is_empty() {
                    command.args(["--exclude", mirror.exclude.as_str()]);
                }
                if let SecretFile::Path(path) = credentials {
                    command.arg("--credentials").arg(path);
                }
                if mirror.keep_deleted == StaleRepos::Delete {
                    command.arg("--delete");
                }
            }
            MirrorInvocation::GitLab { mirror, token } => {
                command
                    .args(["mirror", "gitlab", "--dest"])
                    .arg(repo_dir)
                    .args(["--url", mirror.url.as_str()]);
                if !mirror.name.is_empty() {
                    command.args(["--name", mirror.name.as_str()]);
                }
                if !mirror.exclude_repos.is_empty() {
                    command.args(["--exclude", mirror.exclude_repos.as_str()]);
                }
                if mirror.only_public == VisibilityScope::PublicOnly {
                    command.arg("--public");
                }
                if mirror.exclude_user_repos == UserRepos::Exclude {
                    command.arg("--exclude-user");
                }
                if let SecretFile::Path(path) = token {
                    command.arg("--token").arg(path);
                }
                if mirror.archived == ArchivedRepos::Exclude {
                    command.arg("--no-archived");
                }
                if mirror.keep_deleted == StaleRepos::Delete {
                    command.arg("--delete");
                }
            }
            MirrorInvocation::Gerrit {
                mirror,
                http_credentials,
            } => {
                command.args(["mirror", "gerrit", "--dest"]).arg(repo_dir);
                if let SecretFile::Path(path) = http_credentials {
                    command.arg("--http-credentials").arg(path);
                }
                if !mirror.name.is_empty() {
                    command.args(["--name", mirror.name.as_str()]);
                }
                if !mirror.exclude.is_empty() {
                    command.args(["--exclude", mirror.exclude.as_str()]);
                }
                if mirror.active == ProjectStateScope::ActiveOnly {
                    command.arg("--active");
                }
                if mirror.fetch_meta_config == MetaConfig::Fetch {
                    command.arg("--fetch-meta-config");
                }
                if !mirror.repo_name_format.is_empty() {
                    command.args(["--repo-name-format", mirror.repo_name_format.as_str()]);
                }
                if mirror.keep_deleted == StaleRepos::Delete {
                    command.arg("--delete");
                }
                command.arg(&mirror.url);
            }
            MirrorInvocation::Gitea { mirror, token } => {
                command
                    .args(["mirror", "gitea", "--dest"])
                    .arg(repo_dir)
                    .args(["--url", mirror.url.as_str()]);
                if !mirror.user.is_empty() {
                    command.args(["--user", mirror.user.as_str()]);
                } else if !mirror.org.is_empty() {
                    command.args(["--org", mirror.org.as_str()]);
                }
                if !mirror.name.is_empty() {
                    command.args(["--name", mirror.name.as_str()]);
                }
                if !mirror.exclude_repos.is_empty() {
                    command.args(["--exclude", mirror.exclude_repos.as_str()]);
                }
                if let SecretFile::Path(path) = token {
                    command.arg("--token").arg(path);
                }
                for topic in &mirror.topics {
                    command.args(["--topic", topic.as_str()]);
                }
                for topic in &mirror.exclude_topics {
                    command.args(["--exclude-topic", topic.as_str()]);
                }
                if mirror.archived == ArchivedRepos::Exclude {
                    command.arg("--no-archived");
                }
                if mirror.keep_deleted == StaleRepos::Delete {
                    command.arg("--delete");
                }
                if mirror.forks == ForkedRepos::Include {
                    command.arg("--forks");
                }
            }
            MirrorInvocation::GitClone { repo } => {
                let name = GitMirrorName::from(repo);
                command
                    .arg("git-clone")
                    .arg("--dest")
                    .arg(repo_dir.join("git"))
                    .args(["--dest-name", name.dir_name().as_str()])
                    .args(["--name", name.as_str()])
                    .arg(repo.url())
                    // Bypass git rejecting repos owned by a different uid.
                    .env("GIT_CONFIG_COUNT", "1")
                    .env("GIT_CONFIG_KEY_0", "safe.directory")
                    .env("GIT_CONFIG_VALUE_0", "*");
            }
            MirrorInvocation::Inert => return MirrorCommand::Ignored,
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        MirrorCommand::Spawn(Box::new(command))
    }

    /// Go mirrorSingleRepo's match: an entry whose GitHub org or user equals
    /// `owner` (an entry without one has "" there, so it matches an empty
    /// owner), narrowed to the name `^repo_name$`.
    pub(crate) fn scoped(&self, owner: &str, repo_name: &str) -> ScopedMirror {
        let owner_matches = match self {
            MirrorInvocation::GitHub {
                owner: GitHubOwner::Org(name) | GitHubOwner::User(name),
                ..
            } => name == owner || owner.is_empty(),
            _ => owner.is_empty(),
        };
        if !owner_matches {
            return ScopedMirror::Unmatched;
        }
        let pattern = format!("^{repo_name}$");
        let mut scoped = self.clone();
        match &mut scoped {
            MirrorInvocation::GitHub { mirror, .. } => mirror.name = pattern,
            MirrorInvocation::Gitiles { mirror } => mirror.name = pattern,
            MirrorInvocation::CGit { mirror } => mirror.name = pattern,
            MirrorInvocation::BitbucketServer { mirror, .. } => mirror.name = pattern,
            MirrorInvocation::GitLab { mirror, .. } => mirror.name = pattern,
            MirrorInvocation::Gerrit { mirror, .. } => mirror.name = pattern,
            MirrorInvocation::Gitea { mirror, .. } => mirror.name = pattern,
            MirrorInvocation::GitClone { repo } => *repo = repo.with_name(pattern),
            MirrorInvocation::Inert => {}
        }
        ScopedMirror::Matched(Box::new(scoped))
    }
}

impl GitMirrorName {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// Go gitMirrorDirName: unpadded URL-safe base64 of the display name.
    pub(crate) fn dir_name(&self) -> String {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(self.0.as_bytes())
    }
}

/// The configured name, else host/path of the URL without ".git", else the
/// URL itself when it does not parse.
impl From<&GitRepo> for GitMirrorName {
    fn from(repo: &GitRepo) -> GitMirrorName {
        if !repo.name().is_empty() {
            return GitMirrorName(repo.name().to_owned());
        }
        match repo.url().parse::<zoekt_index::GoUrl>() {
            Ok(url) => {
                let path = url.path().strip_suffix(".git").unwrap_or(url.path());
                let joined: CleanPath = [url.host(), path].into_iter().collect();
                GitMirrorName(joined.as_str().to_owned())
            }
            Err(_) => GitMirrorName(repo.url().to_owned()),
        }
    }
}
