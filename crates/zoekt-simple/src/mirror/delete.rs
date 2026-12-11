//! Go gitindex ListRepos / DeleteRepos: removing local mirrors of
//! repositories that are gone from the host.

use std::collections::HashSet;
use std::path::Path;

use super::dest::DestDir;
use super::filter::{Admission, Filter};
use crate::clean_path::CleanPath;

/// The bare repositories under `base_dir/host/path` of a URL prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MirroredRepos {
    base_dir: CleanPath,
    prefix: CleanPath,
}

#[derive(Debug, thiserror::Error)]
pub enum DeleteError {
    #[error(transparent)]
    Walk(std::io::Error),
    #[error("remove repositories: {0:?}")]
    Remove(Vec<std::io::Error>),
}

impl MirroredRepos {
    pub(crate) fn new(base_dir: &DestDir, url_prefix: &zoekt_index::GoUrl) -> MirroredRepos {
        MirroredRepos {
            base_dir: base_dir.path().clone(),
            prefix: [url_prefix.host(), url_prefix.path()].into_iter().collect(),
        }
    }

    /// Go ListRepos: walks `base_dir/prefix` in lexical order (not following
    /// symlinks) and returns, relative to `base_dir`, every directory named
    /// "*.git" (but not ".../.git") that opens as a git repository, without
    /// descending into it.
    pub(crate) fn list(&self) -> Result<Vec<CleanPath>, DeleteError> {
        let root = self.base_dir.join(self.prefix.as_str());
        let mut paths = Vec::new();
        let mut stack = vec![root];
        // Depth-first, children in sorted order: push them reversed.
        while let Some(path) = stack.pop() {
            let metadata = std::fs::symlink_metadata(&path).map_err(DeleteError::Walk)?;
            if !metadata.is_dir() {
                continue;
            }
            let text = path.as_str();
            if text.ends_with(".git") && !text.ends_with("/.git") {
                if gix::open(Path::new(text)).is_ok() {
                    paths.push(self.relative(&path));
                }
                continue;
            }
            let mut names: Vec<String> = std::fs::read_dir(&path)
                .map_err(DeleteError::Walk)?
                .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
                .collect::<Result<_, _>>()
                .map_err(DeleteError::Walk)?;
            names.sort();
            stack.extend(names.iter().rev().map(|name| path.join(name)));
        }
        Ok(paths)
    }

    /// Go DeleteRepos: removes every listed repository whose name (its path
    /// with the URL prefix cut out) passes `filter` and is not in `keep`.
    pub(crate) fn delete_stale(
        &self,
        keep: &HashSet<CleanPath>,
        filter: &Filter,
    ) -> Result<(), DeleteError> {
        let to_delete: Vec<CleanPath> = self
            .list()?
            .into_iter()
            .filter(|path| {
                let replaced = path.as_str().replacen(self.prefix.as_str(), "", 1);
                let repo_name = replaced.strip_prefix('/').unwrap_or(&replaced);
                filter.include(repo_name) == Admission::Admitted && !keep.contains(path)
            })
            .collect();
        if !to_delete.is_empty() {
            let paths: Vec<&str> = to_delete.iter().map(CleanPath::as_str).collect();
            tracing::info!(?paths, "deleting repos");
        }
        let errors: Vec<std::io::Error> = to_delete
            .iter()
            .filter_map(|path| std::fs::remove_dir_all(self.base_dir.join(path.as_str())).err())
            .collect();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(DeleteError::Remove(errors))
        }
    }

    /// Go filepath.Rel(base_dir, path) for a path under base_dir.
    fn relative(&self, path: &CleanPath) -> CleanPath {
        let base = self.base_dir.as_str();
        let text = path.as_str();
        let rest = match base {
            "." => text,
            "/" => text.strip_prefix('/').unwrap_or(text),
            _ => text
                .strip_prefix(base)
                .and_then(|rest| rest.strip_prefix('/'))
                .unwrap_or(text),
        };
        std::iter::once(rest).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repos(base: &Path, url: &str) -> MirroredRepos {
        let dest: DestDir = base.to_str().expect("utf-8 path").parse().expect("dest");
        MirroredRepos::new(&dest, &url.parse().expect("url"))
    }

    fn strings(paths: &[CleanPath]) -> Vec<&str> {
        paths.iter().map(CleanPath::as_str).collect()
    }

    /// base/github.com/acme with two bare repositories, a plain "*.git"
    /// directory, a work tree's ".git" and a repository of another owner.
    fn mirror_tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let acme = dir.path().join("github.com/acme");
        gix::init_bare(acme.join("b.git")).expect("init");
        gix::init_bare(acme.join("sub/a.git")).expect("init");
        std::fs::create_dir_all(acme.join("plain.git/objects")).expect("mkdir");
        gix::init_bare(acme.join("worktree/.git")).expect("init");
        gix::init_bare(dir.path().join("github.com/other/c.git")).expect("init");
        dir
    }

    #[test]
    fn prefix_is_url_host_and_path() {
        let listed = repos(Path::new("/data"), "https://github.com:443/acme/");
        assert_eq!(listed.base_dir.as_str(), "/data");
        assert_eq!(listed.prefix.as_str(), "github.com:443/acme");
    }

    #[test]
    fn lists_bare_repositories_under_the_prefix_in_lexical_order() {
        let dir = mirror_tree();
        let listed = repos(dir.path(), "https://github.com/acme")
            .list()
            .expect("lists");
        assert_eq!(
            strings(&listed),
            ["github.com/acme/b.git", "github.com/acme/sub/a.git"]
        );
    }

    #[test]
    fn lists_every_owner_for_a_host_prefix() {
        let dir = mirror_tree();
        let listed = repos(dir.path(), "https://github.com")
            .list()
            .expect("lists");
        assert_eq!(
            strings(&listed),
            [
                "github.com/acme/b.git",
                "github.com/acme/sub/a.git",
                "github.com/other/c.git"
            ]
        );
    }

    #[test]
    fn symlinks_are_not_followed() {
        let dir = mirror_tree();
        std::os::unix::fs::symlink(
            dir.path().join("github.com/other"),
            dir.path().join("github.com/acme/link"),
        )
        .expect("symlink");
        std::os::unix::fs::symlink(
            dir.path().join("github.com/other/c.git"),
            dir.path().join("github.com/acme/linked.git"),
        )
        .expect("symlink");
        let listed = repos(dir.path(), "https://github.com/acme")
            .list()
            .expect("lists");
        assert_eq!(
            strings(&listed),
            ["github.com/acme/b.git", "github.com/acme/sub/a.git"]
        );
    }

    #[test]
    fn missing_prefix_directory_is_a_walk_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let result = repos(dir.path(), "https://github.com/nobody").list();
        match result {
            Err(DeleteError::Walk(error)) => {
                assert_eq!(error.kind(), std::io::ErrorKind::NotFound)
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn prefix_that_is_a_file_lists_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("host"), "").expect("write");
        assert_eq!(
            repos(dir.path(), "https://host").list().expect("lists"),
            Vec::<CleanPath>::new()
        );
    }

    #[test]
    fn deletes_listed_repositories_that_are_not_kept() {
        let dir = mirror_tree();
        let keep: HashSet<CleanPath> = [std::iter::once("github.com/acme/b.git").collect()].into();
        repos(dir.path(), "https://github.com/acme")
            .delete_stale(&keep, &Filter::new("", "").expect("filter"))
            .expect("deletes");
        let acme = dir.path().join("github.com/acme");
        assert!(acme.join("b.git").exists());
        assert!(!acme.join("sub/a.git").exists());
        assert!(acme.join("sub").exists());
        assert!(acme.join("plain.git").exists());
        assert!(dir.path().join("github.com/other/c.git").exists());
    }

    #[test]
    fn filter_sees_the_name_below_the_prefix() {
        let dir = mirror_tree();
        repos(dir.path(), "https://github.com/acme")
            .delete_stale(&HashSet::new(), &Filter::new("", "^sub/a").expect("filter"))
            .expect("deletes");
        let acme = dir.path().join("github.com/acme");
        assert!(!acme.join("b.git").exists());
        assert!(acme.join("sub/a.git").exists());
    }

    #[test]
    fn delete_propagates_walk_errors() {
        let dir = tempfile::tempdir().expect("tempdir");
        let result = repos(dir.path(), "https://github.com/nobody")
            .delete_stale(&HashSet::new(), &Filter::new("", "").expect("filter"));
        assert!(matches!(result, Err(DeleteError::Walk(_))), "{result:?}");
    }

    #[test]
    fn relative_paths_strip_the_base_directory() {
        let at = |base: &str| MirroredRepos {
            base_dir: std::iter::once(base).collect(),
            prefix: std::iter::once("h").collect(),
        };
        let path = |text: &str| -> CleanPath { std::iter::once(text).collect() };
        assert_eq!(
            at("/data").relative(&path("/data/h/x.git")).as_str(),
            "h/x.git"
        );
        assert_eq!(at("/").relative(&path("/h/x.git")).as_str(), "h/x.git");
        assert_eq!(at(".").relative(&path("h/x.git")).as_str(), "h/x.git");
        assert_eq!(
            at("/data").relative(&path("/database/x.git")).as_str(),
            "/database/x.git"
        );
    }
}
