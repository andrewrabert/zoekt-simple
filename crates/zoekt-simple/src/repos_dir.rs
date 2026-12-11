use std::path::{Path, PathBuf};

use crate::clean_path::CleanPath;

/// The directory holding the bare repositories (`<data_dir>/repos`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReposDir(CleanPath);

/// A repository named by its path under the repos directory, without the
/// `.git` suffix, e.g. `github.com/org/repo`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct RepoPath(String);

#[derive(Debug, Clone, thiserror::Error)]
#[error("invalid repository path {:?}, expected host/owner/name", .0.as_str())]
pub struct InvalidRepoPath(RepoPath);

impl ReposDir {
    pub(crate) fn as_path(&self) -> &Path {
        self.0.as_ref()
    }

    /// Go: `filepath.Join(reposDir, repo+".git")`.
    pub(crate) fn bare_dir(&self, repo: &RepoPath) -> zoekt_git::GitDir {
        let dir = self.0.join(&format!("{}.git", repo.as_str()));
        zoekt_git::GitDir::from(PathBuf::from(dir.as_str()))
    }

    /// Go: `filepath.Rel(reposDir, dir)` with the `.git` suffix trimmed.
    /// When Rel fails the name is empty, as Go leaves `repoName` unset.
    pub(crate) fn repo_path(&self, dir: &zoekt_git::GitDir) -> RepoPath {
        let target_text = dir.as_path().to_string_lossy();
        let target_clean: CleanPath = std::iter::once(target_text.as_ref()).collect();
        let targ = match target_clean.as_str() {
            "" => ".",
            clean => clean,
        };
        let base = match self.0.as_str() {
            "" => ".",
            clean => clean,
        };
        if targ == base {
            return RepoPath(".".to_owned());
        }
        let base = if base == "." { "" } else { base };
        if base.starts_with('/') != targ.starts_with('/') {
            return RepoPath(String::new());
        }

        // Position base[b0..bi] and targ[t0..ti] at the first differing elements.
        let (b, t) = (base.as_bytes(), targ.as_bytes());
        let (bl, tl) = (b.len(), t.len());
        let (mut b0, mut bi, mut t0, mut ti) = (0, 0, 0, 0);
        loop {
            while bi < bl && b[bi] != b'/' {
                bi += 1;
            }
            while ti < tl && t[ti] != b'/' {
                ti += 1;
            }
            if t[t0..ti] != b[b0..bi] {
                break;
            }
            if bi < bl {
                bi += 1;
            }
            if ti < tl {
                ti += 1;
            }
            b0 = bi;
            t0 = ti;
        }
        if &b[b0..bi] == b".." {
            return RepoPath(String::new());
        }
        let rel = if b0 != bl {
            // Base elements left: go up before going down.
            let seps = b[b0..bl].iter().filter(|&&c| c == b'/').count();
            let mut rel = String::from("..");
            for _ in 0..seps {
                rel.push_str("/..");
            }
            if t0 != tl {
                rel.push('/');
                rel.push_str(&targ[t0..]);
            }
            rel
        } else {
            targ[t0..].to_owned()
        };
        match rel.strip_suffix(".git") {
            Some(name) => RepoPath(name.to_owned()),
            None => RepoPath(rel),
        }
    }
}

impl RepoPath {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// Splits "host/owner/name" (Go `strings.SplitN(repo, "/", 3)`).
    pub(crate) fn owner_and_name(&self) -> Result<(&str, &str), InvalidRepoPath> {
        let mut parts = self.0.splitn(3, '/');
        match (parts.next(), parts.next(), parts.next()) {
            (Some(_), Some(owner), Some(name)) => Ok((owner, name)),
            _ => Err(InvalidRepoPath(self.clone())),
        }
    }
}

impl From<CleanPath> for ReposDir {
    fn from(dir: CleanPath) -> ReposDir {
        ReposDir(dir)
    }
}

impl From<&ReposDir> for zoekt_git::RepoCacheDir {
    fn from(dir: &ReposDir) -> zoekt_git::RepoCacheDir {
        zoekt_git::RepoCacheDir::from(PathBuf::from(dir.0.as_str()))
    }
}

impl From<String> for RepoPath {
    fn from(path: String) -> RepoPath {
        RepoPath(path)
    }
}

impl std::fmt::Display for RepoPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repos_dir(dir: &str) -> ReposDir {
        ReposDir::from(std::iter::once(dir).collect::<CleanPath>())
    }

    fn repo_path(base: &str, dir: &str) -> String {
        repos_dir(base)
            .repo_path(&zoekt_git::GitDir::from(PathBuf::from(dir)))
            .as_str()
            .to_owned()
    }

    #[test]
    fn bare_dir_appends_dot_git_under_the_repos_dir() {
        let dir =
            repos_dir("/data/repos").bare_dir(&RepoPath::from("github.com/org/repo".to_owned()));
        assert_eq!(
            dir.as_path(),
            Path::new("/data/repos/github.com/org/repo.git")
        );
    }

    #[test]
    fn bare_dir_cleans_the_repository_path() {
        let dir = repos_dir("/data/repos").bare_dir(&RepoPath::from("a//b/../c".to_owned()));
        assert_eq!(dir.as_path(), Path::new("/data/repos/a/c.git"));
        let escaped = repos_dir("/data/repos").bare_dir(&RepoPath::from("../../etc/x".to_owned()));
        assert_eq!(escaped.as_path(), Path::new("/etc/x.git"));
    }

    #[test]
    fn repo_path_is_relative_to_the_repos_dir_without_dot_git() {
        assert_eq!(
            repo_path("/data/repos", "/data/repos/github.com/o/r.git"),
            "github.com/o/r"
        );
        assert_eq!(
            repo_path("/data/repos", "/data/repos/github.com/o/r.git/"),
            "github.com/o/r"
        );
        assert_eq!(
            repo_path("/data/repos", "/data/repos/h/o/plain"),
            "h/o/plain"
        );
        assert_eq!(repo_path("repos", "repos/./h/o/r.git"), "h/o/r");
    }

    #[test]
    fn repo_path_of_the_repos_dir_itself_is_dot() {
        assert_eq!(repo_path("/data/repos", "/data/repos"), ".");
        assert_eq!(repo_path("/data/repos", "/data/repos/"), ".");
    }

    #[test]
    fn repo_path_outside_the_repos_dir_climbs_with_dot_dot() {
        assert_eq!(repo_path("/data/repos", "/data/other/x.git"), "../other/x");
        assert_eq!(repo_path("/a/b", "/"), "../..");
        assert_eq!(
            repo_path("/data/repos", "/data/repos-old/x.git"),
            "../repos-old/x"
        );
    }

    #[test]
    fn repo_path_from_a_dot_repos_dir_is_the_cleaned_dir() {
        assert_eq!(repo_path(".", "h/o/r.git"), "h/o/r");
    }

    #[test]
    fn repo_path_is_empty_when_go_rel_fails() {
        // Mixing absolute and relative paths.
        assert_eq!(repo_path("/data/repos", "h/o/r.git"), "");
        assert_eq!(repo_path("repos", "/data/repos/h/o/r.git"), "");
        // A base that climbs out of the working directory.
        assert_eq!(repo_path("../repos", "x.git"), "");
    }

    #[test]
    fn splits_host_owner_and_name() {
        let repo = RepoPath::from("github.com/org/repo".to_owned());
        assert_eq!(repo.owner_and_name().unwrap(), ("org", "repo"));
        let nested = RepoPath::from("gitlab.com/group/sub/repo".to_owned());
        assert_eq!(nested.owner_and_name().unwrap(), ("group", "sub/repo"));
        let empty_parts = RepoPath::from("h//".to_owned());
        assert_eq!(empty_parts.owner_and_name().unwrap(), ("", ""));
    }

    #[test]
    fn a_path_without_owner_and_name_is_invalid() {
        for path in ["", "github.com", "github.com/org"] {
            let err = RepoPath::from(path.to_owned())
                .owner_and_name()
                .unwrap_err();
            assert_eq!(
                err.to_string(),
                format!("invalid repository path {path:?}, expected host/owner/name")
            );
        }
    }

    #[test]
    fn converts_to_the_repo_cache_dir_and_displays_its_path() {
        let dir = repos_dir("/data/repos");
        assert_eq!(dir.as_path(), Path::new("/data/repos"));
        assert_eq!(
            zoekt_git::RepoCacheDir::from(&dir),
            zoekt_git::RepoCacheDir::from(PathBuf::from("/data/repos"))
        );
        assert_eq!(RepoPath::from("h/o/r".to_owned()).to_string(), "h/o/r");
    }
}
