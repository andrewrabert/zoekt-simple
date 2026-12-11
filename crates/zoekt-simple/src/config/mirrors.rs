//! The resolved mirror set (Go ConvertMirrors, ExecuteMirror,
//! CleanupGitMirrorRepos and the indexer's mirrorSingleRepo lookup).

use std::collections::HashSet;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use rand::seq::SliceRandom;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::credential::{CredentialError, CredentialFile, CredentialRef, TempCredential};
use super::github_orgs::DiscoverOrgsError;
use super::mirror_entry::{MirrorEntry, MirrorSource, OrgDiscovery};
use super::mirror_invocation::{
    GitHubOwner, GitMirrorName, MirrorCommand, MirrorInvocation, ScopedMirror, SelfExe,
};
use crate::secret::SecretFile;

/// The mirror invocations plus the temporary credential files they read.
/// Dropping it removes those files (Go's deferred credCleanup).
#[derive(Debug)]
pub struct Mirrors {
    exe: SelfExe,
    repo_dir: PathBuf,
    invocations: Vec<MirrorInvocation>,
    _credentials: Vec<CredentialFile>,
}

#[derive(Debug)]
pub enum Mirroring {
    Enabled(Mirrors),
    Disabled,
}

#[derive(Debug, thiserror::Error)]
pub enum ConvertError {
    #[error("resolve GitHub mirror credential")]
    GitHubCredential(#[source] CredentialError),
    #[error("discover GitHub organizations")]
    DiscoverOrgs(#[source] DiscoverOrgsError),
    #[error("resolve GitLab mirror credential for {url:?}")]
    GitLabCredential {
        url: String,
        source: CredentialError,
    },
    #[error("resolve Gitea mirror credential for {url:?}")]
    GiteaCredential {
        url: String,
        source: CredentialError,
    },
    #[error("resolve Gerrit mirror credential for {url:?}")]
    GerritCredential {
        url: String,
        source: CredentialError,
    },
    #[error("resolve Bitbucket Server mirror credential for {url:?}")]
    BitbucketServerCredential {
        url: String,
        source: CredentialError,
    },
    #[error("git mirror has an empty URL")]
    EmptyGitUrl,
}

impl Mirrors {
    /// Go ConvertMirrors: one invocation per GitHub org and user (after
    /// discovery and include/exclude), per git URL, and per other entry;
    /// credentials are written to temporary files on the way.
    pub async fn resolve(
        entries: &[MirrorEntry],
        repo_dir: &Path,
        exe: SelfExe,
    ) -> Result<Mirroring, ConvertError> {
        let mut invocations = Vec::new();
        let mut credentials = Vec::new();
        let mut temp_file = |credential: &CredentialRef| -> Result<SecretFile, CredentialError> {
            match credential.write_temp()? {
                TempCredential::File(file) => {
                    let path = SecretFile::Path(file.path().to_owned());
                    credentials.push(file);
                    Ok(path)
                }
                TempCredential::Empty => Ok(SecretFile::Unset),
            }
        };
        for entry in entries {
            match entry.source() {
                MirrorSource::GitHub(github) => {
                    let token = temp_file(&github.token).map_err(ConvertError::GitHubCredential)?;
                    let mut orgs = github.orgs.clone();
                    if !github.org.is_empty() {
                        orgs.push(github.org.clone());
                    }
                    let mut users = github.users.clone();
                    if !github.user.is_empty() {
                        users.push(github.user.clone());
                    }
                    if github.discover_orgs == OrgDiscovery::Discover {
                        let discovered = github
                            .discover_orgs()
                            .await
                            .map_err(ConvertError::DiscoverOrgs)?;
                        orgs.extend(discovered);
                    }
                    let include: HashSet<&str> =
                        github.include.iter().map(String::as_str).collect();
                    let exclude: HashSet<&str> =
                        github.exclude.iter().map(String::as_str).collect();
                    let owners = orgs
                        .into_iter()
                        .map(GitHubOwner::Org)
                        .chain(users.into_iter().map(GitHubOwner::User));
                    for owner in owners {
                        let (kind, name) = match &owner {
                            GitHubOwner::Org(name) => ("org", name.as_str()),
                            GitHubOwner::User(name) => ("user", name.as_str()),
                        };
                        if !include.is_empty() && !include.contains(name) {
                            tracing::info!(
                                kind,
                                name,
                                "github mirror: skipping owner not in include list"
                            );
                            continue;
                        }
                        if exclude.contains(name) {
                            tracing::info!(kind, name, "github mirror: excluding owner");
                            continue;
                        }
                        // ExecuteMirror runs the GitHub mirror when url, user
                        // or org is set; otherwise it ignores the entry.
                        if github.url.is_empty() && name.is_empty() {
                            invocations.push(MirrorInvocation::Inert);
                        } else {
                            invocations.push(MirrorInvocation::GitHub {
                                mirror: github.clone(),
                                owner,
                                token: token.clone(),
                            });
                        }
                    }
                }
                MirrorSource::GitLab(gitlab) => {
                    let token = temp_file(&gitlab.token).map_err(|source| {
                        ConvertError::GitLabCredential {
                            url: gitlab.url.clone(),
                            source,
                        }
                    })?;
                    invocations.push(if gitlab.url.is_empty() {
                        MirrorInvocation::Inert
                    } else {
                        MirrorInvocation::GitLab {
                            mirror: gitlab.clone(),
                            token,
                        }
                    });
                }
                MirrorSource::Gitea(gitea) => {
                    let token = temp_file(&gitea.token).map_err(|source| {
                        ConvertError::GiteaCredential {
                            url: gitea.url.clone(),
                            source,
                        }
                    })?;
                    invocations.push(if gitea.url.is_empty() {
                        MirrorInvocation::Inert
                    } else {
                        MirrorInvocation::Gitea {
                            mirror: gitea.clone(),
                            token,
                        }
                    });
                }
                MirrorSource::Gerrit(gerrit) => {
                    let http_credentials = temp_file(&gerrit.credentials).map_err(|source| {
                        ConvertError::GerritCredential {
                            url: gerrit.url.clone(),
                            source,
                        }
                    })?;
                    invocations.push(if gerrit.url.is_empty() {
                        MirrorInvocation::Inert
                    } else {
                        MirrorInvocation::Gerrit {
                            mirror: gerrit.clone(),
                            http_credentials,
                        }
                    });
                }
                MirrorSource::BitbucketServer(bitbucket) => {
                    let credentials_file = temp_file(&bitbucket.credentials).map_err(|source| {
                        ConvertError::BitbucketServerCredential {
                            url: bitbucket.url.clone(),
                            source,
                        }
                    })?;
                    invocations.push(if bitbucket.url.is_empty() {
                        MirrorInvocation::Inert
                    } else {
                        MirrorInvocation::BitbucketServer {
                            mirror: bitbucket.clone(),
                            credentials: credentials_file,
                        }
                    });
                }
                MirrorSource::Gitiles(gitiles) => {
                    invocations.push(if gitiles.url.is_empty() {
                        MirrorInvocation::Inert
                    } else {
                        MirrorInvocation::Gitiles {
                            mirror: gitiles.clone(),
                        }
                    });
                }
                MirrorSource::CGit(cgit) => {
                    invocations.push(if cgit.url.is_empty() {
                        MirrorInvocation::Inert
                    } else {
                        MirrorInvocation::CGit {
                            mirror: cgit.clone(),
                        }
                    });
                }
                MirrorSource::Git(git) => {
                    for repo in &git.urls {
                        if repo.url().is_empty() {
                            return Err(ConvertError::EmptyGitUrl);
                        }
                        invocations.push(MirrorInvocation::GitClone { repo: repo.clone() });
                    }
                }
                MirrorSource::Empty => {}
            }
        }
        if invocations.is_empty() {
            return Ok(Mirroring::Disabled);
        }
        Ok(Mirroring::Enabled(Mirrors {
            exe,
            repo_dir: repo_dir.to_owned(),
            invocations,
            _credentials: credentials,
        }))
    }

    /// Go ExecuteMirror over every invocation, in random order so that quota
    /// limits don't always hit the last host; `notify` gets each repository
    /// directory a mirror printed.
    pub(crate) async fn execute(&self, mut notify: impl FnMut(PathBuf)) {
        let mut order: Vec<&MirrorInvocation> = self.invocations.iter().collect();
        order.shuffle(&mut rand::rng());
        for invocation in order {
            for dir in self.run(invocation).await {
                notify(dir);
            }
        }
    }

    /// Runs one mirror subcommand (Go LoggedRun: stdout captured, stderr
    /// captured and copied to our stderr) and returns the non-empty lines it
    /// printed.
    pub(crate) async fn run(&self, invocation: &MirrorInvocation) -> Vec<PathBuf> {
        let mut command = match invocation.command(&self.exe, &self.repo_dir) {
            MirrorCommand::Spawn(command) => command,
            MirrorCommand::Ignored => {
                tracing::info!(
                    config = ?invocation,
                    "ExecuteMirror: ignoring config, no valid repository definition"
                );
                return Vec::new();
            }
        };
        let args: Vec<_> = std::iter::once(command.as_std().get_program())
            .chain(command.as_std().get_args())
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        tracing::info!(?args, "run");
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                tracing::error!(?args, %error, stdout = "", stderr = "", "command failed");
                return Vec::new();
            }
        };
        let mut stdout_pipe = child.stdout.take();
        let mut stderr_pipe = child.stderr.take();
        let read_stdout = async {
            let mut out = Vec::new();
            if let Some(pipe) = stdout_pipe.as_mut() {
                // A read error leaves what was read so far, like Go's buffer.
                let _ = pipe.read_to_end(&mut out).await;
            }
            out
        };
        let tee_stderr = async {
            let mut captured = Vec::new();
            if let Some(pipe) = stderr_pipe.as_mut() {
                let mut terminal = tokio::io::stderr();
                let mut chunk = [0u8; 8192];
                loop {
                    match pipe.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            captured.extend_from_slice(&chunk[..n]);
                            // Losing the copy to our stderr must not stop the capture.
                            let _ = terminal.write_all(&chunk[..n]).await;
                        }
                    }
                }
                let _ = terminal.flush().await;
            }
            captured
        };
        let (stdout, stderr) = tokio::join!(read_stdout, tee_stderr);
        match child.wait().await {
            Ok(status) if status.success() => {}
            Ok(status) => tracing::error!(
                ?args,
                error = %status,
                stdout = %String::from_utf8_lossy(&stdout),
                stderr = %String::from_utf8_lossy(&stderr),
                "command failed"
            ),
            Err(error) => tracing::error!(
                ?args,
                %error,
                stdout = %String::from_utf8_lossy(&stdout),
                stderr = %String::from_utf8_lossy(&stderr),
                "command failed"
            ),
        }
        stdout
            .split(|&byte| byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| {
                let dir = PathBuf::from(OsString::from_vec(line.to_vec()));
                tracing::info!(dir = %dir.display(), "mirror discovered repo");
                dir
            })
            .collect()
    }

    /// The first invocation that Go's mirrorSingleRepo would pick for a
    /// "host/owner/name" repository, scoped to that name.
    pub(crate) fn scoped(&self, owner: &str, repo_name: &str) -> ScopedMirror {
        self.invocations
            .iter()
            .map(|invocation| invocation.scoped(owner, repo_name))
            .find(|scoped| matches!(scoped, ScopedMirror::Matched(_)))
            .unwrap_or(ScopedMirror::Unmatched)
    }

    /// Go CleanupGitMirrorRepos: removes bare repositories under
    /// `<repo_dir>/git/` that no configured git mirror maps to.
    pub(crate) fn cleanup_stale_git_repos(&self) {
        let git_dir = self.repo_dir.join("git");
        let expected: HashSet<String> = self
            .invocations
            .iter()
            .filter_map(|invocation| match invocation {
                MirrorInvocation::GitClone { repo } => {
                    Some(format!("{}.git", GitMirrorName::from(repo).dir_name()))
                }
                _ => None,
            })
            .collect();
        // The directory may not exist yet.
        let Ok(entries) = std::fs::read_dir(&git_dir) else {
            return;
        };
        // Go's os.ReadDir returns the entries sorted by name.
        let mut entries: Vec<std::fs::DirEntry> = entries.flatten().collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !is_dir || !name.ends_with(".git") || expected.contains(name.as_ref()) {
                continue;
            }
            let path = entry.path();
            tracing::info!(path = %path.display(), "removing stale git mirror repo");
            if let Err(error) = std::fs::remove_dir_all(&path) {
                tracing::error!(
                    path = %path.display(),
                    %error,
                    "failed to remove stale git mirror repo"
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::config::mirror_entry::GitRepo;
    use crate::config::yaml::ConfigYaml;

    fn entries(yaml: &str) -> Vec<MirrorEntry> {
        let parsed: ConfigYaml = serde_norway::from_str(yaml).expect("parses");
        Config::try_from(parsed).expect("converts").mirrors
    }

    async fn resolve(yaml: &str, repo_dir: &Path) -> Result<Mirroring, ConvertError> {
        Mirrors::resolve(
            &entries(yaml),
            repo_dir,
            SelfExe::current().expect("current exe"),
        )
        .await
    }

    async fn enabled(yaml: &str) -> Mirrors {
        match resolve(yaml, Path::new("/data/repos")).await {
            Ok(Mirroring::Enabled(mirrors)) => mirrors,
            other => panic!("expected mirrors, got {other:?}"),
        }
    }

    fn github_owners(mirrors: &Mirrors) -> Vec<GitHubOwner> {
        mirrors
            .invocations
            .iter()
            .filter_map(|invocation| match invocation {
                MirrorInvocation::GitHub { owner, .. } => Some(owner.clone()),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn no_entries_disable_mirroring() {
        assert!(matches!(
            resolve("{}", Path::new("/data")).await,
            Ok(Mirroring::Disabled)
        ));
        assert!(matches!(
            resolve("mirrors:\n  - {}\n  - github: {}\n", Path::new("/data")).await,
            Ok(Mirroring::Disabled)
        ));
    }

    #[tokio::test]
    async fn github_entry_expands_to_orgs_then_users() {
        let mirrors =
            enabled("mirrors:\n  - github: {orgs: [o1, o2], org: o3, users: [u1], user: u2}\n")
                .await;
        assert_eq!(
            github_owners(&mirrors),
            [
                GitHubOwner::Org("o1".to_owned()),
                GitHubOwner::Org("o2".to_owned()),
                GitHubOwner::Org("o3".to_owned()),
                GitHubOwner::User("u1".to_owned()),
                GitHubOwner::User("u2".to_owned()),
            ]
        );
    }

    #[tokio::test]
    async fn github_include_and_exclude_lists_filter_owners() {
        let mirrors = enabled(
            "mirrors:\n  - github: {orgs: [a, b, c], users: [d], include: [a, b, d], exclude: [b]}\n",
        )
        .await;
        assert_eq!(
            github_owners(&mirrors),
            [
                GitHubOwner::Org("a".to_owned()),
                GitHubOwner::User("d".to_owned()),
            ]
        );
    }

    #[tokio::test]
    async fn github_owner_with_empty_name_and_no_url_is_inert() {
        let mirrors = enabled("mirrors:\n  - github: {users: [\"\"]}\n").await;
        assert!(matches!(
            mirrors.invocations.as_slice(),
            [MirrorInvocation::Inert]
        ));
        let mirrors =
            enabled("mirrors:\n  - github: {url: \"https://ghe.example.com\", users: [\"\"]}\n")
                .await;
        assert_eq!(github_owners(&mirrors), [GitHubOwner::User(String::new())]);
    }

    #[tokio::test]
    async fn hosts_without_url_are_inert() {
        let mirrors = enabled(
            "mirrors:\n  - gitlab: {}\n  - gitea: {}\n  - gerrit: {}\n  - bitbucket_server: {}\n  - gitiles: {}\n  - cgit: {}\n",
        )
        .await;
        assert_eq!(mirrors.invocations.len(), 6);
        assert!(
            mirrors
                .invocations
                .iter()
                .all(|invocation| matches!(invocation, MirrorInvocation::Inert))
        );
    }

    #[tokio::test]
    async fn each_host_with_url_gets_its_invocation() {
        let mirrors = enabled(
            "mirrors:\n  - gitlab: {url: a}\n  - gitea: {url: b}\n  - gerrit: {url: c}\n  - bitbucket_server: {url: d}\n  - gitiles: {url: e}\n  - cgit: {url: f}\n  - git: {urls: [g, {url: h, name: n}]}\n",
        )
        .await;
        assert!(matches!(
            mirrors.invocations.as_slice(),
            [
                MirrorInvocation::GitLab {
                    token: SecretFile::Unset,
                    ..
                },
                MirrorInvocation::Gitea {
                    token: SecretFile::Unset,
                    ..
                },
                MirrorInvocation::Gerrit {
                    http_credentials: SecretFile::Unset,
                    ..
                },
                MirrorInvocation::BitbucketServer {
                    credentials: SecretFile::Unset,
                    ..
                },
                MirrorInvocation::Gitiles { .. },
                MirrorInvocation::CGit { .. },
                MirrorInvocation::GitClone { .. },
                MirrorInvocation::GitClone { .. },
            ]
        ));
    }

    #[tokio::test]
    async fn git_mirror_with_empty_url_is_an_error() {
        let result = resolve(
            "mirrors:\n  - git: {urls: [ok, {name: nameless}]}\n",
            Path::new("/data"),
        )
        .await;
        assert!(
            matches!(result, Err(ConvertError::EmptyGitUrl)),
            "{result:?}"
        );
    }

    #[tokio::test]
    async fn credentials_are_written_to_files_that_live_as_long_as_the_mirrors() {
        let mirrors = enabled(
            "mirrors:\n  - github: {org: a, token: gh}\n  - gitlab: {url: x, token: gl}\n  - gerrit: {url: y, credentials: \"user:pw\"}\n",
        )
        .await;
        let paths: Vec<PathBuf> = mirrors
            .invocations
            .iter()
            .map(|invocation| match invocation {
                MirrorInvocation::GitHub {
                    token: SecretFile::Path(path),
                    ..
                }
                | MirrorInvocation::GitLab {
                    token: SecretFile::Path(path),
                    ..
                }
                | MirrorInvocation::Gerrit {
                    http_credentials: SecretFile::Path(path),
                    ..
                } => path.clone(),
                other => panic!("expected a credential file, got {other:?}"),
            })
            .collect();
        let contents: Vec<String> = paths
            .iter()
            .map(|path| std::fs::read_to_string(path).expect("read"))
            .collect();
        assert_eq!(contents, ["gh", "gl", "user:pw"]);
        drop(mirrors);
        assert!(paths.iter().all(|path| !path.exists()));
    }

    #[tokio::test]
    async fn github_owners_share_one_token_file() {
        let mirrors = enabled("mirrors:\n  - github: {orgs: [a, b], token: gh}\n").await;
        let [
            MirrorInvocation::GitHub {
                token: SecretFile::Path(first),
                ..
            },
            MirrorInvocation::GitHub {
                token: SecretFile::Path(second),
                ..
            },
        ] = mirrors.invocations.as_slice()
        else {
            panic!("expected two GitHub invocations");
        };
        assert_eq!(first, second);
        assert_eq!(mirrors._credentials.len(), 1);
    }

    #[tokio::test]
    async fn credential_errors_name_the_host() {
        let missing = "file:///nonexistent/zoekt-simple/token";
        let result = resolve(
            &format!("mirrors:\n  - github: {{org: a, token: \"{missing}\"}}\n"),
            Path::new("/data"),
        )
        .await;
        assert!(
            matches!(result, Err(ConvertError::GitHubCredential(_))),
            "{result:?}"
        );
        for (yaml, url) in [
            (format!("gitlab: {{url: u1, token: \"{missing}\"}}"), "u1"),
            (format!("gitea: {{url: u2, token: \"{missing}\"}}"), "u2"),
            (
                format!("gerrit: {{url: u3, credentials: \"{missing}\"}}"),
                "u3",
            ),
            (
                format!("bitbucket_server: {{url: u4, credentials: \"{missing}\"}}"),
                "u4",
            ),
        ] {
            let result = resolve(&format!("mirrors:\n  - {yaml}\n"), Path::new("/data")).await;
            let got = match result {
                Err(ConvertError::GitLabCredential { url, .. })
                | Err(ConvertError::GiteaCredential { url, .. })
                | Err(ConvertError::GerritCredential { url, .. })
                | Err(ConvertError::BitbucketServerCredential { url, .. }) => url,
                other => panic!("unexpected {other:?}"),
            };
            assert_eq!(got, url);
        }
    }

    #[tokio::test]
    async fn scoped_picks_the_first_matching_invocation() {
        let mirrors = enabled("mirrors:\n  - github: {orgs: [a, b]}\n  - gitlab: {url: x}\n").await;
        let ScopedMirror::Matched(scoped) = mirrors.scoped("b", "repo") else {
            panic!("expected a match");
        };
        let MirrorInvocation::GitHub { owner, mirror, .. } = *scoped else {
            panic!("expected GitHub");
        };
        assert_eq!(owner, GitHubOwner::Org("b".to_owned()));
        assert_eq!(mirror.name, "^repo$");
        assert!(matches!(
            mirrors.scoped("nobody", "repo"),
            ScopedMirror::Unmatched
        ));
    }

    #[tokio::test]
    async fn cleanup_removes_only_unconfigured_bare_git_mirrors() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo_dir = dir.path();
        let Ok(Mirroring::Enabled(mirrors)) = resolve(
            "mirrors:\n  - git: {urls: [\"https://example.com/keep.git\"]}\n",
            repo_dir,
        )
        .await
        else {
            panic!("expected mirrors");
        };
        let keep = GitMirrorName::from(&GitRepo::Url("https://example.com/keep.git".to_owned()))
            .dir_name();
        let git_dir = repo_dir.join("git");
        for name in [
            format!("{keep}.git"),
            "stale.git".to_owned(),
            "notbare".to_owned(),
        ] {
            std::fs::create_dir_all(git_dir.join(&name).join("objects")).expect("mkdir");
        }
        std::fs::write(git_dir.join("file.git"), "not a dir").expect("write");
        mirrors.cleanup_stale_git_repos();
        let mut left: Vec<String> = std::fs::read_dir(&git_dir)
            .expect("read_dir")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        left.sort();
        let mut want = vec![
            format!("{keep}.git"),
            "file.git".to_owned(),
            "notbare".to_owned(),
        ];
        want.sort();
        assert_eq!(left, want);
    }

    #[tokio::test]
    async fn cleanup_tolerates_a_missing_git_directory() {
        let dir = tempfile::tempdir().expect("tempdir");
        let Ok(Mirroring::Enabled(mirrors)) =
            resolve("mirrors:\n  - gitlab: {url: x}\n", dir.path()).await
        else {
            panic!("expected mirrors");
        };
        mirrors.cleanup_stale_git_repos();
        assert!(!dir.path().join("git").exists());
    }
}
