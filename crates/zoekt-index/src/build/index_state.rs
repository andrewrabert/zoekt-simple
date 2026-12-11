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

#[cfg(test)]
mod tests {
    use super::*;

    use std::num::NonZeroUsize;
    use std::path::Path;

    use crate::build::options::{IndexDir, Parallelism};
    use crate::ctags::command::CtagsLocation;
    use crate::go_vec::GoVec;
    use crate::metadata::ShardId;
    use crate::repository::{BranchName, CommitId, RepoName, RepoUrl, RepositoryBranch, Tombstone};
    use crate::shard::shard_builder::ShardBuilder;
    use crate::time::Timestamp;

    fn options(dir: &Path) -> BuildOptions {
        BuildOptions {
            index_dir: IndexDir::from(dir.to_path_buf()),
            parallelism: Parallelism::from(NonZeroUsize::MIN),
            ctags: CtagsLocation::NotFound,
        }
    }

    fn repository(options: &BuildOptions) -> Repository {
        Repository {
            name: RepoName("repo".to_owned()),
            branches: GoVec(vec![RepositoryBranch {
                name: BranchName("main".to_owned()),
                version: CommitId("c0ffee".to_owned()),
            }]),
            index_options: options.options_hash(),
            ..Repository::default()
        }
    }

    fn write_shard_zero(options: &BuildOptions, repository: Repository) {
        let path = ShardPath::new(&options.index_dir, &repository.name, ShardNumber(0));
        let builder = ShardBuilder::new(repository, Timestamp::default(), ShardId("id".to_owned()))
            .expect("valid repository");
        builder
            .write(std::fs::File::create(path.as_path()).expect("creates shard"))
            .expect("writes shard");
    }

    #[test]
    fn missing_shard_zero_is_missing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let options = options(dir.path());
        assert_eq!(
            options.index_state(&repository(&options)),
            IndexState::Missing
        );
    }

    #[test]
    fn unreadable_shard_is_corrupt() {
        let dir = tempfile::tempdir().expect("temp dir");
        let options = options(dir.path());
        let repository = repository(&options);
        let path = ShardPath::new(&options.index_dir, &repository.name, ShardNumber(0));
        std::fs::write(path.as_path(), b"garbage").expect("writes");
        assert_eq!(options.index_state(&repository), IndexState::Corrupt);
    }

    #[test]
    fn identical_repository_is_equal() {
        let dir = tempfile::tempdir().expect("temp dir");
        let options = options(dir.path());
        write_shard_zero(&options, repository(&options));
        assert_eq!(
            options.index_state(&repository(&options)),
            IndexState::Equal
        );
    }

    #[test]
    fn different_options_hash_is_an_option_mismatch() {
        let dir = tempfile::tempdir().expect("temp dir");
        let options = options(dir.path());
        let mut stored = repository(&options);
        stored.index_options = crate::repository::IndexOptionsHash("old".to_owned());
        write_shard_zero(&options, stored);
        assert_eq!(
            options.index_state(&repository(&options)),
            IndexState::OptionMismatch
        );
    }

    #[test]
    fn different_branch_versions_are_a_content_mismatch() {
        let dir = tempfile::tempdir().expect("temp dir");
        let options = options(dir.path());
        write_shard_zero(&options, repository(&options));
        let mut current = repository(&options);
        current.branches.0[0].version = CommitId("beef".to_owned());
        assert_eq!(options.index_state(&current), IndexState::ContentMismatch);
    }

    #[test]
    fn changed_immutable_id_is_a_content_mismatch() {
        let dir = tempfile::tempdir().expect("temp dir");
        let options = options(dir.path());
        write_shard_zero(&options, repository(&options));
        let mut current = repository(&options);
        current.id = zoekt_query::RepoId::from(5);
        assert_eq!(options.index_state(&current), IndexState::ContentMismatch);
    }

    #[test]
    fn changed_mutable_metadata_is_a_meta_mismatch() {
        let dir = tempfile::tempdir().expect("temp dir");
        let options = options(dir.path());
        write_shard_zero(&options, repository(&options));
        let mut current = repository(&options);
        current.url = RepoUrl("https://example.com/repo".to_owned());
        assert_eq!(options.index_state(&current), IndexState::MetaMismatch);
    }

    #[test]
    fn tombstoned_repository_is_corrupt() {
        let dir = tempfile::tempdir().expect("temp dir");
        let options = options(dir.path());
        let mut stored = repository(&options);
        stored.tombstone = Tombstone::Tombstoned;
        write_shard_zero(&options, stored);
        assert_eq!(
            options.index_state(&repository(&options)),
            IndexState::Corrupt
        );
    }
}
