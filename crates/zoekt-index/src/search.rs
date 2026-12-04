//! Searching the live set of shards in an index directory.

pub(crate) mod collect;
pub(crate) mod directory;
pub(crate) mod error;
pub(crate) mod human_list;
pub(crate) mod list;
pub(crate) mod loader;
pub(crate) mod ranked;
pub(crate) mod sched;
pub(crate) mod select;
pub(crate) mod set;
pub(crate) mod shard_version;
pub(crate) mod stream;
pub(crate) mod watcher;
