use std::path::{Path, PathBuf};

use crate::clean_path::CleanPath;
use crate::config::IndexName;
use crate::repos_dir::ReposDir;

/// The on-disk layout under the configured data directory: `repos/`,
/// `index/<name>/` and `log/`, joined with Go `filepath.Join` semantics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DataDir(CleanPath);

impl DataDir {
    pub(crate) fn repos(&self) -> ReposDir {
        ReposDir::from(self.0.join("repos"))
    }

    pub(crate) fn index_dir(&self, index: &IndexName) -> zoekt_index::IndexDir {
        let dir = self.0.join("index").join(index.as_str());
        zoekt_index::IndexDir::from(PathBuf::from(dir.as_str()))
    }

    pub(crate) fn log_dir(&self) -> PathBuf {
        PathBuf::from(self.0.join("log").as_str())
    }
}

/// An empty data directory means `/data`, as zoekt-server's main sets it.
impl From<&Path> for DataDir {
    fn from(path: &Path) -> DataDir {
        let configured = path.to_string_lossy();
        let dir: &str = if configured.is_empty() {
            "/data"
        } else {
            &configured
        };
        DataDir(std::iter::once(dir).collect())
    }
}
