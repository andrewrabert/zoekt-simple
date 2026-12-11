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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn index_name(name: &str) -> IndexName {
        Config {
            listen: String::new(),
            data_dir: PathBuf::new(),
            index_dir: PathBuf::new(),
            fetch_interval: Default::default(),
            mirror_interval: Default::default(),
            index_timeout: Default::default(),
            cpu_fraction: 0.0,
            max_log_age: Default::default(),
            branches: Default::default(),
            instructions: String::new(),
            instructions_file: PathBuf::new(),
            default_index: name.to_owned(),
            indexes: Default::default(),
            mirrors: Vec::new(),
        }
        .resolved_default_index()
    }

    #[test]
    fn empty_data_dir_means_slash_data() {
        let data = DataDir::from(Path::new(""));
        assert_eq!(data.repos().as_path(), Path::new("/data/repos"));
        assert_eq!(data.log_dir(), PathBuf::from("/data/log"));
        assert_eq!(
            data.index_dir(&index_name("default")).as_path(),
            Path::new("/data/index/default")
        );
    }

    #[test]
    fn lays_out_repos_index_and_log_under_the_configured_dir() {
        let data = DataDir::from(Path::new("/srv/zoekt/"));
        assert_eq!(data.repos().as_path(), Path::new("/srv/zoekt/repos"));
        assert_eq!(data.log_dir(), PathBuf::from("/srv/zoekt/log"));
        assert_eq!(
            data.index_dir(&index_name("work")).as_path(),
            Path::new("/srv/zoekt/index/work")
        );
    }

    #[test]
    fn cleans_relative_and_dotted_data_dirs() {
        let data = DataDir::from(Path::new("./var//zoekt/../data"));
        assert_eq!(data.repos().as_path(), Path::new("var/data/repos"));
        assert_eq!(data.log_dir(), PathBuf::from("var/data/log"));
    }

    #[test]
    fn index_names_are_joined_with_go_semantics() {
        let data = DataDir::from(Path::new("/data"));
        assert_eq!(
            data.index_dir(&index_name("../escape")).as_path(),
            Path::new("/data/escape")
        );
        assert_eq!(
            data.index_dir(&index_name("a/b")).as_path(),
            Path::new("/data/index/a/b")
        );
    }
}
