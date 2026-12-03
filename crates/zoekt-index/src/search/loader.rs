//! Go loader.load / loader.drop and loadShard.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::human_list::HumanList;
use super::sched::Semaphore;
use super::set::{ShardChange, ShardSet};
use crate::shard::data::Shard;
use crate::shard::file::IndexFile;
use crate::{Deadline, LoadError, SearchContext, ShardPath};

#[derive(Debug, thiserror::Error)]
pub(crate) enum ShardLoadError {
    #[error(transparent)]
    Open(LoadError),
    #[error("load shard {path}")]
    Searcher { path: ShardPath, source: LoadError },
}

impl Shard {
    /// Go loadShard: open and map the file, then read the shard.
    pub(crate) fn open(path: &ShardPath) -> Result<Shard, ShardLoadError> {
        let file = IndexFile::open(path.as_path()).map_err(ShardLoadError::Open)?;
        Shard::load(file).map_err(|source| ShardLoadError::Searcher {
            path: path.clone(),
            source,
        })
    }
}

impl ShardSet {
    /// Loads (or reloads) `paths` in parallel, publishing what has loaded
    /// every 5 seconds, and marks the set ready afterwards. Shards that fail
    /// to load are logged and skipped.
    pub(crate) fn load(&self, mut paths: Vec<ShardPath>) {
        if paths.is_empty() {
            // Nothing to load, but the set is now ready.
            self.mark_ready();
            return;
        }

        let loaded: Mutex<HashMap<ShardPath, ShardChange>> = Mutex::new(HashMap::new());
        let publish = || {
            let chunk = std::mem::take(&mut *loaded.lock().unwrap_or_else(PoisonError::into_inner));
            self.replace(chunk);
        };

        // Logging sorts the paths, which is also the order they load in.
        tracing::info!(count = paths.len(), shards = %HumanList::new(&mut paths, 5), "loading shards");

        let parallelism = std::thread::available_parallelism().unwrap_or(NonZeroUsize::MIN);
        let slots = Semaphore::new(parallelism);
        let background = SearchContext::background();

        std::thread::scope(|scope| {
            let mut last_progress = Instant::now();
            for (i, path) in paths.iter().enumerate() {
                // If start-up takes a while, report progress and publish what
                // has loaded so far.
                if last_progress.elapsed() > Duration::from_secs(5) {
                    tracing::info!(count = paths.len() - i, "still loading shards");
                    last_progress = Instant::now();
                    publish();
                }

                // A background context never ends, so this only waits.
                let slot = slots.acquire(&background, Deadline::Unbounded);
                let loaded = &loaded;
                scope.spawn(move || {
                    let _slot = slot;
                    match Shard::open(path) {
                        Ok(shard) => {
                            loaded
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .insert(path.clone(), ShardChange::Loaded(Box::new(shard)));
                        }
                        Err(err) => {
                            tracing::error!(shard = %path, error = %err, "failed to reload shard");
                        }
                    }
                });
            }
        });

        publish();
        self.mark_ready();
    }

    /// Drops `paths` from the set.
    pub(crate) fn unload(&self, paths: Vec<ShardPath>) {
        self.replace(
            paths
                .into_iter()
                .map(|path| (path, ShardChange::Dropped))
                .collect(),
        );
    }
}
