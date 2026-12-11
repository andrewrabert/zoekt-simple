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

#[cfg(test)]
mod tests {
    use super::*;

    use crate::ctags::command::CtagsCommand;

    fn options(ctags: CtagsLocation) -> BuildOptions {
        BuildOptions {
            index_dir: IndexDir::from(PathBuf::from("/idx")),
            parallelism: Parallelism::from(NonZeroUsize::new(4).expect("nonzero")),
            ctags,
        }
    }

    #[test]
    fn hashes_go_fixed_options_without_ctags() {
        assert_eq!(
            options(CtagsLocation::NotFound).options_hash(),
            IndexOptionsHash("dac8a34f85baa16c6aaa5d7a629e4b86ec451ae1".to_owned())
        );
    }

    #[test]
    fn hashes_the_ctags_path_first() {
        let ctags = CtagsLocation::Found(CtagsCommand::from(PathBuf::from("/usr/bin/ctags")));
        assert_eq!(
            options(ctags).options_hash(),
            IndexOptionsHash("078376fb9171290dd3934e72d22d71accc88eb51".to_owned())
        );
    }

    #[test]
    fn exposes_directory_and_parallelism() {
        let options = options(CtagsLocation::NotFound);
        assert_eq!(options.index_dir.as_path(), Path::new("/idx"));
        assert_eq!(options.parallelism.get(), 4);
    }
}
