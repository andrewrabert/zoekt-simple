//! Building and writing one shard (Go Builder.buildShard / newShardBuilder /
//! writeShard).

use std::fs::{self, Permissions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::build::BuildError;
use crate::build::options::IndexDir;
use crate::build::rank::DocRank;
use crate::ctags::command::UniversalCtags;
use crate::document::ShardDocument;
use crate::metadata::ShardId;
use crate::repository::Repository;
use crate::shard::metadata::Xid;
use crate::shard::path::{ShardNumber, ShardPath};
use crate::shard::shard_builder::{ShardBuildError, ShardBuilder};
use crate::time::Timestamp;

/// Everything needed to build any shard of one repository build.
#[derive(Debug, Clone)]
pub(crate) struct ShardJob {
    repository: Repository,
    ctags: UniversalCtags,
    index_dir: IndexDir,
    index_time: Timestamp,
    id: ShardId,
}

/// A shard written to a temporary file, not yet published.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FinishedShard {
    temp: PathBuf,
    path: ShardPath,
    number: ShardNumber,
}

impl ShardJob {
    /// The repository must already carry its sub-repositories, symbol flag
    /// and options hash. The index time and shard ID are fixed here for every
    /// shard of the build, and the repository is validated by creating a
    /// shard builder once.
    pub(crate) fn new(
        repository: Repository,
        ctags: UniversalCtags,
        index_dir: IndexDir,
    ) -> Result<ShardJob, BuildError> {
        let index_time = Timestamp::now();
        let id = ShardId::from(Xid::new(&index_time));
        let job = ShardJob {
            repository,
            ctags,
            index_dir,
            index_time,
            id,
        };
        job.shard_builder()
            .map_err(|error| BuildError::Shard(Arc::new(error)))?;
        Ok(job)
    }

    /// Extracts symbols, sorts the documents and writes the shard to a
    /// temporary file next to its final name.
    pub(crate) fn build(
        &self,
        number: ShardNumber,
        documents: Vec<ShardDocument>,
    ) -> Result<FinishedShard, BuildError> {
        let mut documents = documents;
        self.ctags
            .symbolize(&mut documents)
            .map_err(|error| BuildError::Symbols(Arc::new(error)))?;

        let path = ShardPath::new(&self.index_dir, &self.repository.name, number);
        let mut shard = self
            .shard_builder()
            .map_err(|error| BuildError::Shard(Arc::new(error)))?;

        // The last rank component (the original index) is unique, so a stable
        // sort gives Go's unstable sort.Slice order.
        let mut ranked: Vec<(DocRank, ShardDocument)> = documents
            .into_iter()
            .enumerate()
            .map(|(index, document)| (DocRank::of(&document, index), document))
            .collect();
        ranked.sort_by_key(|left| left.0);
        for (_, document) in ranked {
            shard
                .add(document)
                .map_err(|error| BuildError::Shard(Arc::new(error)))?;
        }

        let mut finished = self.write(path, &shard)?;
        finished.number = number;
        Ok(finished)
    }

    fn shard_builder(&self) -> Result<ShardBuilder, ShardBuildError> {
        ShardBuilder::new(self.repository.clone(), self.index_time, self.id.clone())
    }

    /// Go os.CreateTemp(dir, base+".*.tmp") with mode 0666 minus the umask.
    fn write(&self, path: ShardPath, shard: &ShardBuilder) -> Result<FinishedShard, BuildError> {
        let io_error = |error: std::io::Error| BuildError::Io(Arc::new(error));
        let dir = path.as_path().parent().unwrap_or(Path::new("."));
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(io_error)?;

        let base = path
            .as_path()
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let temp = tempfile::Builder::new()
            .prefix(&format!("{base}."))
            .suffix(".tmp")
            .permissions(Permissions::from_mode(0o666))
            .tempfile_in(dir)
            .map_err(io_error)?;

        shard
            .write(temp.as_file())
            .map_err(|error| BuildError::Shard(Arc::new(error)))?;
        let size = temp.as_file().metadata().map_err(io_error)?.len();
        let temp = temp
            .into_temp_path()
            .keep()
            .map_err(|error| io_error(error.error))?;

        tracing::info!(
            shard = %path,
            index_bytes = size,
            overhead = size as f64 / (f64::from(shard.content_size()) + 1.0),
            files_processed = shard.num_files(),
            "finished shard"
        );
        Ok(FinishedShard {
            temp,
            path,
            number: ShardNumber::default(),
        })
    }
}

impl FinishedShard {
    pub(crate) fn temp(&self) -> &Path {
        &self.temp
    }

    pub(crate) fn path(&self) -> &ShardPath {
        &self.path
    }

    pub(crate) fn number(&self) -> ShardNumber {
        self.number
    }
}
