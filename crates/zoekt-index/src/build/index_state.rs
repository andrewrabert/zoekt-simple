//! How the index on disk compares to the build options (Go
//! Options.IndexState).

use std::io;

use crate::build::options::BuildOptions;
use crate::repository::{Merged, Repository};
use crate::shard::load::LoadError;
use crate::shard::metadata::{Liveness, ShardMetadata};
use crate::shard::path::{ShardNumber, ShardPath};
use crate::shard::{FEATURE_VERSION, INDEX_FORMAT_VERSION, NEXT_INDEX_FORMAT_VERSION};

/// The state of a repository's index on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexState {
    Missing,
    Corrupt,
    VersionMismatch,
    OptionMismatch,
    MetaMismatch,
    ContentMismatch,
    Equal,
}

impl BuildOptions {
    /// Compares the first shard of the repository with these options. Equal
    /// means an incremental build can skip indexing.
    pub fn index_state(&self, repository: &Repository) -> IndexState {
        let path = ShardPath::new(&self.index_dir, &repository.name, ShardNumber(0));
        if std::fs::metadata(path.as_path()).is_err() {
            return IndexState::Missing;
        }
        let metadata = match ShardMetadata::read(path.as_path()) {
            Ok(metadata) => metadata,
            Err(LoadError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
                return IndexState::Missing;
            }
            Err(_) => return IndexState::Corrupt,
        };

        for format in [INDEX_FORMAT_VERSION, NEXT_INDEX_FORMAT_VERSION] {
            if metadata.index.index_format_version == format
                && metadata.index.index_feature_version != FEATURE_VERSION
            {
                return IndexState::VersionMismatch;
            }
        }

        let mut existing = match metadata.alive_named(&repository.name) {
            Liveness::Alive(existing) => existing.clone(),
            Liveness::Missing => return IndexState::Corrupt,
        };

        if existing.index_options != self.options_hash() {
            return IndexState::OptionMismatch;
        }

        if existing.branches != repository.branches {
            return IndexState::ContentMismatch;
        }

        match existing.merge_mutable(repository) {
            Err(error) => {
                tracing::warn!(error = %error, "immutable field changed, requires re-index");
                IndexState::ContentMismatch
            }
            Ok(Merged::Updated) => IndexState::MetaMismatch,
            Ok(Merged::Unchanged) => IndexState::Equal,
        }
    }
}
