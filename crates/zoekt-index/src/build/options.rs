//! Build options (the parts of Go index.Options that zoekt-simple sets).

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use sha1::{Digest, Sha1};

use crate::ctags::command::CtagsLocation;
use crate::repository::IndexOptionsHash;

/// The directory that holds the *.zoekt shard files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexDir(PathBuf);

/// The maximum number of shards built at the same time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parallelism(NonZeroUsize);

/// How to build the shards of a repository.
#[derive(Debug, Clone)]
pub struct BuildOptions {
    pub index_dir: IndexDir,
    pub parallelism: Parallelism,
    pub ctags: CtagsLocation,
}

impl IndexDir {
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

impl From<PathBuf> for IndexDir {
    fn from(path: PathBuf) -> IndexDir {
        IndexDir(path)
    }
}

impl Parallelism {
    pub(crate) fn get(self) -> usize {
        self.0.get()
    }
}

impl From<NonZeroUsize> for Parallelism {
    fn from(parallelism: NonZeroUsize) -> Parallelism {
        Parallelism(parallelism)
    }
}

impl BuildOptions {
    /// Go Options.GetHash: the SHA-1 of the options whose change requires a
    /// reindex. Only the ctags path varies; the rest are Go's fixed values
    /// (CTagsMustSucceed true, SizeMax 2 MiB, no LargeFiles, ctags enabled).
    pub(crate) fn options_hash(&self) -> IndexOptionsHash {
        let mut hasher = Sha1::new();
        if let CtagsLocation::Found(command) = &self.ctags {
            hasher.update(command.as_path().as_os_str().as_encoded_bytes());
        }
        hasher.update(b"true");
        hasher.update(b"2097152");
        hasher.update(b"[]");
        hasher.update(b"false");
        let digest = hasher.finalize();
        IndexOptionsHash(digest.iter().map(|byte| format!("{byte:02x}")).collect())
    }
}
