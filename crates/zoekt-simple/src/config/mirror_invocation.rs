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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::config::mirror_entry::MirrorSource;
    use crate::config::yaml::ConfigYaml;

    fn source(yaml: &str) -> MirrorSource {
        let parsed: ConfigYaml = serde_norway::from_str(yaml).expect("parses");
        let mut mirrors = Config::try_from(parsed).expect("converts").mirrors;
        mirrors.remove(0).0
    }

    /// The argv after the program, and the environment overrides.
    fn argv(invocation: &MirrorInvocation) -> (Vec<String>, Vec<(String, String)>) {
        let exe = SelfExe(PathBuf::from("/usr/bin/zoekt-simple"));
        let MirrorCommand::Spawn(command) = invocation.command(&exe, Path::new("/data/repos"))
        else {
            panic!("expected a command");
        };
        let std = command.as_std();
        assert_eq!(std.get_program(), "/usr/bin/zoekt-simple");
        let args = std
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let envs = std
            .get_envs()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().into_owned(),
                    value
                        .map(|value| value.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                )
            })
            .collect();
        (args, envs)
    }

    fn github(yaml: &str, owner: GitHubOwner, token: SecretFile) -> MirrorInvocation {
        let MirrorSource::GitHub(mirror) = source(yaml) else {
            panic!("expected GitHub");
        };
        MirrorInvocation::GitHub {
            mirror,
            owner,
            token,
        }
    }

    #[test]
    fn github_command_with_defaults_excludes_archived_and_deletes() {
        let invocation = github(
            "mirrors:\n  - github: {}\n",
            GitHubOwner::Org("acme".to_owned()),
            SecretFile::Unset,
        );
        assert_eq!(
            argv(&invocation).0,
            [
                "mirror",
                "github",
                "--dest",
                "/data/repos",
                "--org",
                "acme",
                "--no-archived",
                "--delete"
            ]
        );
    }

    #[test]
    fn github_command_passes_every_setting() {
        let invocation = github(
            "mirrors:\n  - github:\n      url: https://ghe.example.com\n      name: ^n$\n      exclude_repos: x\n      topics: [t1, t2]\n      exclude_topics: [t3]\n      archived: true\n      keep_deleted: true\n      forks: true\n      visibility: [public, internal]\n",
            GitHubOwner::User("bob".to_owned()),
            SecretFile::Path(PathBuf::from("/tmp/cred")),
        );
        assert_eq!(
            argv(&invocation).0,
            [
                "mirror",
                "github",
                "--dest",
                "/data/repos",
                "--url",
                "https://ghe.example.com",
                "--user",
                "bob",
                "--name",
                "^n$",
                "--exclude",
                "x",
                "--token",
                "/tmp/cred",
                "--topic",
                "t1",
                "--topic",
                "t2",
                "--exclude-topic",
                "t3",
                "--forks",
                "--visibility",
                "public",
                "--visibility",
                "internal",
            ]
        );
    }

    #[test]
    fn github_command_omits_an_empty_owner() {
        let invocation = github(
            "mirrors:\n  - github: {url: \"https://ghe.example.com\", keep_deleted: true, archived: true}\n",
            GitHubOwner::User(String::new()),
            SecretFile::Unset,
        );
        assert_eq!(
            argv(&invocation).0,
            [
                "mirror",
                "github",
                "--dest",
                "/data/repos",
                "--url",
                "https://ghe.example.com"
            ]
        );
    }

    #[test]
    fn gitiles_and_cgit_commands_end_with_the_url() {
        let MirrorSource::Gitiles(mirror) =
            source("mirrors:\n  - gitiles: {url: \"https://g.example.com\", exclude: e}\n")
        else {
            panic!("expected Gitiles");
        };
        assert_eq!(
            argv(&MirrorInvocation::Gitiles { mirror }).0,
            [
                "mirror",
                "gitiles",
                "--dest",
                "/data/repos",
                "--name",
                "",
                "--exclude",
                "e",
                "https://g.example.com"
            ]
        );
        let MirrorSource::CGit(mirror) =
            source("mirrors:\n  - cgit: {url: \"https://c.example.com\", name: n}\n")
        else {
            panic!("expected CGit");
        };
        assert_eq!(
            argv(&MirrorInvocation::CGit { mirror }).0,
            [
                "mirror",
                "gitiles",
                "--type",
                "cgit",
                "--dest",
                "/data/repos",
                "--name",
                "n",
                "https://c.example.com"
            ]
        );
    }

    #[test]
    fn bitbucket_server_command_passes_its_settings() {
        let MirrorSource::BitbucketServer(mirror) = source(
            "mirrors:\n  - bitbucket_server: {url: \"https://bb.example.com\", project: PRJ, disable_tls: true, project_type: NORMAL, name: n, exclude: e}\n",
        ) else {
            panic!("expected Bitbucket Server");
        };
        let invocation = MirrorInvocation::BitbucketServer {
            mirror,
            credentials: SecretFile::Path(PathBuf::from("/tmp/bb")),
        };
        assert_eq!(
            argv(&invocation).0,
            [
                "mirror",
                "bitbucket-server",
                "--dest",
                "/data/repos",
                "--url",
                "https://bb.example.com",
                "--project",
                "PRJ",
                "--disable-tls",
                "--type",
                "NORMAL",
                "--name",
                "n",
                "--exclude",
                "e",
                "--credentials",
                "/tmp/bb",
                "--delete"
            ]
        );
    }

    #[test]
    fn gitlab_command_passes_its_settings() {
        let MirrorSource::GitLab(mirror) = source(
            "mirrors:\n  - gitlab: {url: \"https://gl.example.com\", name: n, exclude_repos: e, only_public: true, exclude_user_repos: true}\n",
        ) else {
            panic!("expected GitLab");
        };
        let invocation = MirrorInvocation::GitLab {
            mirror,
            token: SecretFile::Path(PathBuf::from("/tmp/gl")),
        };
        assert_eq!(
            argv(&invocation).0,
            [
                "mirror",
                "gitlab",
                "--dest",
                "/data/repos",
                "--url",
                "https://gl.example.com",
                "--name",
                "n",
                "--exclude",
                "e",
                "--public",
                "--exclude-user",
                "--token",
                "/tmp/gl",
                "--no-archived",
                "--delete"
            ]
        );
    }

    #[test]
    fn gerrit_command_ends_with_the_url() {
        let MirrorSource::Gerrit(mirror) = source(
            "mirrors:\n  - gerrit: {url: \"https://review.example.com\", active: true, fetch_meta_config: true, repo_name_format: project, keep_deleted: true}\n",
        ) else {
            panic!("expected Gerrit");
        };
        let invocation = MirrorInvocation::Gerrit {
            mirror,
            http_credentials: SecretFile::Path(PathBuf::from("/tmp/gerrit")),
        };
        assert_eq!(
            argv(&invocation).0,
            [
                "mirror",
                "gerrit",
                "--dest",
                "/data/repos",
                "--http-credentials",
                "/tmp/gerrit",
                "--active",
                "--fetch-meta-config",
                "--repo-name-format",
                "project",
                "https://review.example.com"
            ]
        );
    }

    #[test]
    fn gitea_command_prefers_user_over_org() {
        let MirrorSource::Gitea(mirror) = source(
            "mirrors:\n  - gitea: {url: \"https://gitea.example.com\", user: u, org: o, topics: [a], exclude_topics: [b], forks: true, archived: true}\n",
        ) else {
            panic!("expected Gitea");
        };
        let invocation = MirrorInvocation::Gitea {
            mirror,
            token: SecretFile::Unset,
        };
        assert_eq!(
            argv(&invocation).0,
            [
                "mirror",
                "gitea",
                "--dest",
                "/data/repos",
                "--url",
                "https://gitea.example.com",
                "--user",
                "u",
                "--topic",
                "a",
                "--exclude-topic",
                "b",
                "--delete",
                "--forks"
            ]
        );
        let MirrorSource::Gitea(mirror) =
            source("mirrors:\n  - gitea: {url: \"https://gitea.example.com\", org: o}\n")
        else {
            panic!("expected Gitea");
        };
        let (args, _) = argv(&MirrorInvocation::Gitea {
            mirror,
            token: SecretFile::Unset,
        });
        assert_eq!(&args[6..8], ["--org", "o"]);
    }

    #[test]
    fn git_clone_command_uses_the_encoded_name_and_trusts_any_owner() {
        let invocation = MirrorInvocation::GitClone {
            repo: GitRepo::Url("https://example.com/team/project.git".to_owned()),
        };
        let (args, envs) = argv(&invocation);
        assert_eq!(
            args,
            [
                "git-clone",
                "--dest",
                "/data/repos/git",
                "--dest-name",
                "ZXhhbXBsZS5jb20vdGVhbS9wcm9qZWN0",
                "--name",
                "example.com/team/project",
                "https://example.com/team/project.git"
            ]
        );
        assert_eq!(
            envs,
            [
                ("GIT_CONFIG_COUNT".to_owned(), "1".to_owned()),
                ("GIT_CONFIG_KEY_0".to_owned(), "safe.directory".to_owned()),
                ("GIT_CONFIG_VALUE_0".to_owned(), "*".to_owned()),
            ]
        );
    }

    #[test]
    fn inert_invocation_is_ignored() {
        let exe = SelfExe(PathBuf::from("/usr/bin/zoekt-simple"));
        assert!(matches!(
            MirrorInvocation::Inert.command(&exe, Path::new("/data")),
            MirrorCommand::Ignored
        ));
    }

    #[test]
    fn git_mirror_name_prefers_the_configured_name() {
        let repo = GitRepo::Detailed {
            url: "https://example.com/a.git".to_owned(),
            name: "my/name".to_owned(),
        };
        assert_eq!(GitMirrorName::from(&repo).as_str(), "my/name");
    }

    #[test]
    fn git_mirror_name_is_host_and_path_without_dot_git() {
        let name = |url: &str| {
            GitMirrorName::from(&GitRepo::Url(url.to_owned()))
                .as_str()
                .to_owned()
        };
        assert_eq!(name("https://example.com/a/b.git"), "example.com/a/b");
        assert_eq!(
            name("https://example.com:8443/a//b/"),
            "example.com:8443/a/b"
        );
        assert_eq!(name("https://example.com/a.git.git"), "example.com/a.git");
        assert_eq!(name("ssh://git@example.com/x"), "example.com/x");
    }

    #[test]
    fn git_mirror_name_falls_back_to_an_unparseable_url() {
        let repo = GitRepo::Url("://not a url".to_owned());
        assert_eq!(GitMirrorName::from(&repo).as_str(), "://not a url");
    }

    #[test]
    fn git_mirror_dir_name_is_unpadded_url_safe_base64() {
        let repo = GitRepo::Detailed {
            url: "u".to_owned(),
            name: "a?>".to_owned(),
        };
        assert_eq!(GitMirrorName::from(&repo).dir_name(), "YT8-");
    }

    #[test]
    fn scoping_matches_github_owner_and_narrows_the_name() {
        let invocation = github(
            "mirrors:\n  - github: {name: anything}\n",
            GitHubOwner::Org("acme".to_owned()),
            SecretFile::Unset,
        );
        let ScopedMirror::Matched(scoped) = invocation.scoped("acme", "widget") else {
            panic!("expected a match");
        };
        let MirrorInvocation::GitHub { mirror, owner, .. } = *scoped else {
            panic!("expected GitHub");
        };
        assert_eq!(mirror.name, "^widget$");
        assert_eq!(owner, GitHubOwner::Org("acme".to_owned()));
        assert!(matches!(
            invocation.scoped("other", "widget"),
            ScopedMirror::Unmatched
        ));
        assert!(matches!(
            invocation.scoped("", "widget"),
            ScopedMirror::Matched(_)
        ));
    }

    #[test]
    fn scoping_other_hosts_matches_only_an_empty_owner() {
        let MirrorSource::GitLab(mirror) =
            source("mirrors:\n  - gitlab: {url: \"https://gl.example.com\"}\n")
        else {
            panic!("expected GitLab");
        };
        let invocation = MirrorInvocation::GitLab {
            mirror,
            token: SecretFile::Unset,
        };
        assert!(matches!(
            invocation.scoped("acme", "x"),
            ScopedMirror::Unmatched
        ));
        let ScopedMirror::Matched(scoped) = invocation.scoped("", "x") else {
            panic!("expected a match");
        };
        let MirrorInvocation::GitLab { mirror, .. } = *scoped else {
            panic!("expected GitLab");
        };
        assert_eq!(mirror.name, "^x$");
    }

    #[test]
    fn scoping_a_git_clone_names_the_repo() {
        let invocation = MirrorInvocation::GitClone {
            repo: GitRepo::Url("https://example.com/a.git".to_owned()),
        };
        let ScopedMirror::Matched(scoped) = invocation.scoped("", "a") else {
            panic!("expected a match");
        };
        let MirrorInvocation::GitClone { repo } = *scoped else {
            panic!("expected a git clone");
        };
        assert_eq!(
            repo,
            GitRepo::Detailed {
                url: "https://example.com/a.git".to_owned(),
                name: "^a$".to_owned(),
            }
        );
    }

    #[test]
    fn scoping_an_inert_invocation_keeps_it_inert() {
        assert!(matches!(
            MirrorInvocation::Inert.scoped("", "a"),
            ScopedMirror::Matched(scoped) if matches!(*scoped, MirrorInvocation::Inert)
        ));
    }
}
