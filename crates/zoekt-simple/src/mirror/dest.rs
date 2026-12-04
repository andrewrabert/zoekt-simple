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
