//! Go gitindex CloneRepo / clone_config.go / setFetch: creating a bare
//! mirror clone and keeping its `zoekt.*` settings in sync.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};

use crate::bare_repo::BareRepo;
use crate::clean_path::CleanPath;

/// `zoekt.*` git config settings, iterated in key order (Go sortedKeys).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GitSettings(BTreeMap<&'static str, String>);

/// The URL handed to `git clone`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CloneUrl(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ArchiveState {
    Archived,
    #[default]
    Active,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ForkState {
    Fork,
    #[default]
    Source,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Privacy {
    Private,
    #[default]
    Public,
}

/// What CloneRepo did; the mirrors print the directory unless `Unchanged`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CloneOutcome {
    Cloned(BareRepo),
    Reconfigured(BareRepo),
    Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsSync {
    Unchanged,
    Changed,
}

#[derive(Debug, thiserror::Error)]
pub enum GitCommandError {
    #[error(transparent)]
    Spawn(std::io::Error),
    #[error("git failed with {0}")]
    Exit(ExitStatus),
}

#[derive(Debug, thiserror::Error)]
pub enum GitConfigError {
    #[error("git config --get {key:?}")]
    Get {
        key: &'static str,
        #[source]
        source: GitCommandError,
    },
    #[error("git config --replace-all {key:?}")]
    Replace {
        key: &'static str,
        #[source]
        source: GitCommandError,
    },
    #[error("git config --unset-all {key:?}")]
    Unset {
        key: &'static str,
        #[source]
        source: GitCommandError,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum CloneError {
    #[error(transparent)]
    CreateDir(std::io::Error),
    #[error("update repository settings")]
    UpdateSettings(#[source] GitConfigError),
    #[error(transparent)]
    Clone(GitCommandError),
}

#[derive(Debug, thiserror::Error)]
pub enum RemoteConfigError {
    #[error(transparent)]
    Open(gix::Error),
    #[error(transparent)]
    Load(gix::Error),
    #[error(transparent)]
    Edit(gix::Error),
    #[error(transparent)]
    Write(std::io::Error),
}

impl GitSettings {
    pub(crate) fn set(&mut self, key: &'static str, value: String) {
        self.0.insert(key, value);
    }

    /// `zoekt.archived` as Go's marshalBool ("1" / "0").
    pub(crate) fn set_archived(&mut self, state: ArchiveState) {
        let value = match state {
            ArchiveState::Archived => "1",
            ArchiveState::Active => "0",
        };
        self.set("zoekt.archived", value.to_owned());
    }

    /// `zoekt.fork` as Go's marshalBool ("1" / "0").
    pub(crate) fn set_fork(&mut self, state: ForkState) {
        let value = match state {
            ForkState::Fork => "1",
            ForkState::Source => "0",
        };
        self.set("zoekt.fork", value.to_owned());
    }

    /// `zoekt.public` as Go's marshalBool ("1" / "0").
    pub(crate) fn set_privacy(&mut self, privacy: Privacy) {
        let value = match privacy {
            Privacy::Public => "1",
            Privacy::Private => "0",
        };
        self.set("zoekt.public", value.to_owned());
    }
}

impl CloneUrl {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for CloneUrl {
    fn from(url: String) -> CloneUrl {
        CloneUrl(url)
    }
}

impl BareRepo {
    /// Go updateZoektGitConfig: per key in order, `git config --get`, then
    /// `--replace-all` when the wanted value differs, or `--unset-all` when
    /// the wanted value is empty and the key is set.
    pub(crate) async fn update_settings(
        &self,
        settings: &GitSettings,
    ) -> Result<SettingsSync, GitConfigError> {
        let dir = self.dir().as_path();
        let mut sync = SettingsSync::Unchanged;
        for (&key, value) in &settings.0 {
            let output = tokio::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["config", "--get", key])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .await
                .map_err(|error| GitConfigError::Get {
                    key,
                    source: GitCommandError::Spawn(error),
                })?;
            let current = if output.status.success() {
                let text = String::from_utf8_lossy(&output.stdout);
                Some(text.strip_suffix('\n').unwrap_or(&text).to_owned())
            } else if output.status.code() == Some(1) {
                None
            } else {
                return Err(GitConfigError::Get {
                    key,
                    source: GitCommandError::Exit(output.status),
                });
            };

            if value.is_empty() {
                if current.is_none() {
                    continue;
                }
                let status = tokio::process::Command::new("git")
                    .arg("-C")
                    .arg(dir)
                    .args(["config", "--unset-all", key])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .await
                    .map_err(|error| GitConfigError::Unset {
                        key,
                        source: GitCommandError::Spawn(error),
                    })?;
                if !status.success() {
                    return Err(GitConfigError::Unset {
                        key,
                        source: GitCommandError::Exit(status),
                    });
                }
                sync = SettingsSync::Changed;
                continue;
            }

            if current.as_deref() == Some(value.as_str()) {
                continue;
            }
            let status = tokio::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["config", "--replace-all", key, value.as_str()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await
                .map_err(|error| GitConfigError::Replace {
                    key,
                    source: GitCommandError::Spawn(error),
                })?;
            if !status.success() {
                return Err(GitConfigError::Replace {
                    key,
                    source: GitCommandError::Exit(status),
                });
            }
            sync = SettingsSync::Changed;
        }
        Ok(sync)
    }

    /// Go setFetch(repo, "origin", refspec): replaces origin's fetch
    /// refspecs with `refspec`. A repository without an origin remote is
    /// left as it is.
    pub(crate) fn set_origin_fetch(&self, refspec: &str) -> Result<(), RemoteConfigError> {
        self.edit_origin_fetch(|fetch| {
            fetch.clear();
            fetch.push(refspec.to_owned());
        })
    }

    /// Go addMetaConfigFetch: appends `refspec` to origin's fetch refspecs
    /// unless it is already there.
    pub(crate) fn add_origin_fetch(&self, refspec: &str) -> Result<(), RemoteConfigError> {
        self.edit_origin_fetch(|fetch| {
            if !fetch.iter().any(|existing| existing == refspec) {
                fetch.push(refspec.to_owned());
            }
        })
    }

    /// Go CloneRepo: clones `clone_url` bare into
    /// `dest_dir/dir(name)/base(name).git`, or brings the settings of an
    /// existing clone in sync.
    pub(crate) async fn clone_from_url(
        dest_dir: &CleanPath,
        name: &CleanPath,
        clone_url: &CloneUrl,
        settings: &GitSettings,
    ) -> Result<CloneOutcome, CloneError> {
        let parent = dest_dir.join(name.dir().as_str());
        std::fs::create_dir_all(&parent).map_err(CloneError::CreateDir)?;
        let repo_dest = parent.join(&format!("{}.git", name.base()));
        let repo = BareRepo::at(zoekt_git::GitDir::from(PathBuf::from(repo_dest.as_str())));

        if std::fs::symlink_metadata(&repo_dest).is_ok() {
            return match repo
                .update_settings(settings)
                .await
                .map_err(CloneError::UpdateSettings)?
            {
                SettingsSync::Changed => Ok(CloneOutcome::Reconfigured(repo)),
                SettingsSync::Unchanged => Ok(CloneOutcome::Unchanged),
            };
        }

        let mut command = tokio::process::Command::new("git");
        command.args(["clone", "--bare", "--verbose", "--progress"]);
        for (key, value) in &settings.0 {
            if !value.is_empty() {
                command.arg("--config").arg(format!("{key}={value}"));
            }
        }
        command.arg(clone_url.as_str()).arg(repo_dest.as_str());
        let args: Vec<String> = std::iter::once(command.as_std().get_program())
            .chain(command.as_std().get_args())
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        tracing::info!(?args, "running command");
        // Empty stdin prevents prompting; Go leaves stdout and stderr unset.
        let status = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .map_err(|error| CloneError::Clone(GitCommandError::Spawn(error)))?;
        if !status.success() {
            return Err(CloneError::Clone(GitCommandError::Exit(status)));
        }

        if let Err(error) = repo.set_origin_fetch("+refs/heads/*:refs/heads/*") {
            tracing::warn!(%error, "addFetch failed");
        }
        Ok(CloneOutcome::Cloned(repo))
    }

    /// Opens the repository (go-git PlainOpen), loads its own config file,
    /// lets `edit` rewrite origin's fetch refspecs and writes the file back.
    fn edit_origin_fetch(
        &self,
        edit: impl FnOnce(&mut Vec<String>),
    ) -> Result<(), RemoteConfigError> {
        let repo = gix::open(self.dir().as_path()).map_err(RemoteConfigError::Open)?;
        let config_path = repo.git_dir().join("config");
        let mut config = gix::config::File::from_path_no_includes(
            config_path.clone(),
            gix::config::Source::Local,
        )
        .map_err(RemoteConfigError::Load)?;
        {
            let Ok(mut origin) = config.section_mut("remote", "origin") else {
                return Ok(());
            };
            let mut fetch: Vec<String> = origin
                .values("fetch")
                .iter()
                .map(|value| value.to_string())
                .collect();
            edit(&mut fetch);
            while origin.remove("fetch").is_some() {}
            for refspec in &fetch {
                origin
                    .push("fetch", refspec.as_str())
                    .map_err(RemoteConfigError::Edit)?;
            }
        }
        let mut bytes = Vec::new();
        config
            .write_to(&mut bytes)
            .map_err(RemoteConfigError::Write)?;
        std::fs::write(&config_path, bytes).map_err(RemoteConfigError::Write)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin_repo(remote: &str) -> (tempfile::TempDir, BareRepo) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("x.git");
        gix::init_bare(&path).expect("init");
        let config = path.join("config");
        let mut text = std::fs::read_to_string(&config).expect("read config");
        text.push_str(remote);
        std::fs::write(&config, text).expect("write config");
        (dir, BareRepo::at(zoekt_git::GitDir::from(path)))
    }

    fn fetch_refspecs(repo: &BareRepo) -> Vec<String> {
        let config = gix::config::File::from_path_no_includes(
            repo.dir().as_path().join("config"),
            gix::config::Source::Local,
        )
        .expect("load config");
        config
            .strings("remote.origin.fetch")
            .unwrap_or_default()
            .iter()
            .map(|value| value.to_string())
            .collect()
    }

    const ORIGIN: &str = "[remote \"origin\"]\n\turl = https://example.com/x.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n\tfetch = +refs/tags/*:refs/tags/*\n";

    #[test]
    fn settings_are_kept_in_key_order() {
        let mut settings = GitSettings::default();
        settings.set("zoekt.web-url", "https://example.com/x".to_owned());
        settings.set("zoekt.archived", "1".to_owned());
        settings.set("zoekt.name", "example.com/x".to_owned());
        let keys: Vec<&str> = settings.0.keys().copied().collect();
        assert_eq!(keys, ["zoekt.archived", "zoekt.name", "zoekt.web-url"]);
    }

    #[test]
    fn setting_a_key_again_replaces_its_value() {
        let mut settings = GitSettings::default();
        settings.set("zoekt.name", "a".to_owned());
        settings.set("zoekt.name", "b".to_owned());
        assert_eq!(settings.0.len(), 1);
        assert_eq!(settings.0["zoekt.name"], "b");
    }

    #[test]
    fn repository_states_marshal_as_go_bools() {
        let mut settings = GitSettings::default();
        settings.set_archived(ArchiveState::Archived);
        settings.set_fork(ForkState::Fork);
        settings.set_privacy(Privacy::Public);
        assert_eq!(settings.0["zoekt.archived"], "1");
        assert_eq!(settings.0["zoekt.fork"], "1");
        assert_eq!(settings.0["zoekt.public"], "1");
        settings.set_archived(ArchiveState::Active);
        settings.set_fork(ForkState::Source);
        settings.set_privacy(Privacy::Private);
        assert_eq!(settings.0["zoekt.archived"], "0");
        assert_eq!(settings.0["zoekt.fork"], "0");
        assert_eq!(settings.0["zoekt.public"], "0");
    }

    #[test]
    fn repository_state_defaults_are_active_source_and_public() {
        assert_eq!(ArchiveState::default(), ArchiveState::Active);
        assert_eq!(ForkState::default(), ForkState::Source);
        assert_eq!(Privacy::default(), Privacy::Public);
    }

    #[test]
    fn clone_url_keeps_its_text() {
        assert_eq!(
            CloneUrl::from("https://u:p@example.com/x.git".to_owned()).as_str(),
            "https://u:p@example.com/x.git"
        );
    }

    #[test]
    fn set_origin_fetch_replaces_every_refspec() {
        let (_dir, repo) = origin_repo(ORIGIN);
        repo.set_origin_fetch("+refs/heads/*:refs/heads/*")
            .expect("edits");
        assert_eq!(fetch_refspecs(&repo), ["+refs/heads/*:refs/heads/*"]);
        let config = std::fs::read_to_string(repo.dir().as_path().join("config")).expect("read");
        assert!(
            config.contains("url = https://example.com/x.git"),
            "{config}"
        );
    }

    #[test]
    fn add_origin_fetch_appends_a_new_refspec_once() {
        let (_dir, repo) = origin_repo(ORIGIN);
        let meta = "+refs/meta/config:refs/heads/meta-config";
        repo.add_origin_fetch(meta).expect("edits");
        repo.add_origin_fetch(meta).expect("edits");
        assert_eq!(
            fetch_refspecs(&repo),
            [
                "+refs/heads/*:refs/remotes/origin/*",
                "+refs/tags/*:refs/tags/*",
                meta
            ]
        );
    }

    #[test]
    fn add_origin_fetch_to_a_remote_without_refspecs() {
        let (_dir, repo) = origin_repo("[remote \"origin\"]\n\turl = https://example.com/x.git\n");
        repo.add_origin_fetch("+refs/heads/*:refs/heads/*")
            .expect("edits");
        assert_eq!(fetch_refspecs(&repo), ["+refs/heads/*:refs/heads/*"]);
    }

    #[test]
    fn repository_without_origin_is_left_unchanged() {
        let (_dir, repo) =
            origin_repo("[remote \"upstream\"]\n\tfetch = +refs/heads/*:refs/heads/*\n");
        let config_path = repo.dir().as_path().join("config");
        let before = std::fs::read_to_string(&config_path).expect("read");
        repo.set_origin_fetch("+refs/x:refs/x").expect("no-op");
        assert_eq!(std::fs::read_to_string(&config_path).expect("read"), before);
    }

    #[test]
    fn editing_a_non_repository_is_an_open_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = BareRepo::at(zoekt_git::GitDir::from(dir.path().join("missing.git")));
        assert!(matches!(
            repo.set_origin_fetch("+refs/heads/*:refs/heads/*"),
            Err(RemoteConfigError::Open(_))
        ));
    }
}
