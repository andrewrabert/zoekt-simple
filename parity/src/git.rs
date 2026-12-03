//! Builds fixture repositories with the git CLI under a fixed identity and clock,
//! so every run produces the same commits.

use std::path::{Path, PathBuf};
use std::process::Command;

const EPOCH: u64 = 1_577_836_800; // 2020-01-01T00:00:00Z

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("run git {args}")]
    Spawn {
        args: String,
        source: std::io::Error,
    },
    #[error("git {args} failed with {status}: {stderr}")]
    Failed {
        args: String,
        status: std::process::ExitStatus,
        stderr: String,
    },
    #[error("write {}", path.display())]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
}

/// A non-bare repository being assembled commit by commit.
#[derive(Debug)]
pub struct WorkTree {
    dir: PathBuf,
    commits: u64,
}

impl WorkTree {
    pub fn init(dir: PathBuf) -> Result<WorkTree, GitError> {
        std::fs::create_dir_all(&dir).map_err(|source| GitError::Write {
            path: dir.clone(),
            source,
        })?;
        let tree = WorkTree { dir, commits: 0 };
        tree.git(&["init", "--quiet", "--initial-branch=main"])?;
        Ok(tree)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn write(&self, path: &str, contents: impl AsRef<[u8]>) -> Result<(), GitError> {
        let full = self.dir.join(path);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|source| GitError::Write {
                path: parent.to_owned(),
                source,
            })?;
        }
        std::fs::write(&full, contents).map_err(|source| GitError::Write { path: full, source })
    }

    pub fn symlink(&self, path: &str, target: &str) -> Result<(), GitError> {
        let full = self.dir.join(path);
        std::os::unix::fs::symlink(target, &full)
            .map_err(|source| GitError::Write { path: full, source })
    }

    /// Stages everything and commits it at the next tick of the fixture clock.
    pub fn commit(&mut self, message: &str) -> Result<(), GitError> {
        self.commits += 1;
        self.git(&["add", "--all"])?;
        self.git(&["commit", "--quiet", "--message", message])
    }

    pub fn branch(&self, name: &str) -> Result<(), GitError> {
        self.git(&["checkout", "--quiet", "-b", name])
    }

    pub fn checkout(&self, name: &str) -> Result<(), GitError> {
        self.git(&["checkout", "--quiet", name])
    }

    pub fn tag(&self, name: &str) -> Result<(), GitError> {
        self.git(&["tag", name])
    }

    pub fn add_submodule(&mut self, source: &Path, path: &str, url: &str) -> Result<(), GitError> {
        let source = source.to_string_lossy();
        self.git(&[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "--quiet",
            "add",
            &source,
            path,
        ])?;
        self.git(&[
            "config",
            "--file",
            ".gitmodules",
            &format!("submodule.{path}.url"),
            url,
        ])?;
        self.commit("add submodule")
    }

    /// Clones this repository as a bare mirror at `dest`, the layout zoekt-simple keeps under `data_dir/repos`.
    pub fn publish(&self, dest: &Path) -> Result<(), GitError> {
        bare_clone(&self.dir, dest)
    }

    fn git(&self, args: &[&str]) -> Result<(), GitError> {
        let date = format!("@{} +0000", EPOCH + self.commits * 3600);
        let mut command = Command::new("git");
        command
            .current_dir(&self.dir)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Parity Fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.com")
            .env("GIT_COMMITTER_NAME", "Parity Fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.com")
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date);
        run(command, args)
    }
}

/// Points a bare mirror's origin at `https://<name>.git`, as zoekt-simple's mirrors are.
/// go-git applies a mirror's own `url.*.insteadOf` rules when naming repositories, so
/// the rewrite back to the local source lives in the servers' global git config.
pub fn set_origin(bare: &Path, name: &str) -> Result<(), GitError> {
    let url = format!("https://{name}.git");
    let git_dir = bare.to_string_lossy();
    let args = ["--git-dir", &*git_dir, "config", "remote.origin.url", &*url];
    let mut command = Command::new("git");
    command
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    run(command, &args)
}

pub fn bare_clone(source: &Path, dest: &Path) -> Result<(), GitError> {
    let source = source.to_string_lossy();
    let dest_text = dest.to_string_lossy();
    let args = [
        "clone",
        "--quiet",
        "--bare",
        "--no-local",
        &*source,
        &*dest_text,
    ];
    let mut command = Command::new("git");
    command
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    run(command, &args)
}

fn run(mut command: Command, args: &[&str]) -> Result<(), GitError> {
    let joined = args.join(" ");
    let output = command.output().map_err(|source| GitError::Spawn {
        args: joined.clone(),
        source,
    })?;
    if output.status.success() {
        Ok(())
    } else {
        Err(GitError::Failed {
            args: joined,
            status: output.status,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}
