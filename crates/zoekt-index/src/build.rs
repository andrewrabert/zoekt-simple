//! Building the shards of one repository (Go index Builder and Options).

pub(crate) mod builder;
pub(crate) mod checker;
pub(crate) mod index_state;
pub(crate) mod job;
pub(crate) mod options;
pub(crate) mod rank;

use std::sync::Arc;

use crate::ctags::CtagsError;
use crate::ctags::command::CtagsBinaryError;
use crate::shard::path::ShardPath;
use crate::shard::shard_builder::ShardBuildError;

/// Why building a repository's shards failed. Clone because the failure of
/// one shard build is reported again by every later call.
#[derive(Debug, Clone, thiserror::Error)]
pub enum BuildError {
    #[error("repository name is required")]
    MissingName,
    #[error(transparent)]
    Ctags(Arc<CtagsBinaryError>),
    #[error(transparent)]
    Symbols(Arc<CtagsError>),
    #[error(transparent)]
    Shard(Arc<ShardBuildError>),
    #[error(transparent)]
    Io(Arc<std::io::Error>),
    #[error("find old shard paths for {shard}")]
    OldShardPaths {
        shard: ShardPath,
        source: Arc<std::io::Error>,
    },
}
