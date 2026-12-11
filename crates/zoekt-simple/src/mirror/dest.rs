//! The `--dest` directory every mirror command writes under.

use std::str::FromStr;

use crate::clean_path::CleanPath;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DestDir(CleanPath);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DestDirError {
    #[error("must set --dest")]
    Empty,
}

impl DestDir {
    pub(crate) fn path(&self) -> &CleanPath {
        &self.0
    }

    /// Go `filepath.Join(dest, elem)`.
    pub(crate) fn join(&self, elem: &str) -> CleanPath {
        self.0.join(elem)
    }
}

impl FromStr for DestDir {
    type Err = DestDirError;

    fn from_str(dest: &str) -> Result<DestDir, DestDirError> {
        if dest.is_empty() {
            return Err(DestDirError::Empty);
        }
        Ok(DestDir(std::iter::once(dest).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_destination_is_rejected() {
        assert_eq!("".parse::<DestDir>(), Err(DestDirError::Empty));
        assert_eq!(DestDirError::Empty.to_string(), "must set --dest");
    }

    #[test]
    fn destination_is_cleaned() {
        let dest: DestDir = "/data//repos/./x/../".parse().expect("dest");
        assert_eq!(dest.path().as_str(), "/data/repos");
        let relative: DestDir = "./repos/".parse().expect("dest");
        assert_eq!(relative.path().as_str(), "repos");
    }

    #[test]
    fn joins_like_go_filepath_join() {
        let dest: DestDir = "/data".parse().expect("dest");
        assert_eq!(dest.join("github.com").as_str(), "/data/github.com");
        assert_eq!(dest.join("").as_str(), "/data");
        assert_eq!(dest.join("/abs/../x").as_str(), "/data/x");
        assert_eq!(dest.join("../escape").as_str(), "/escape");
    }
}
