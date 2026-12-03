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
