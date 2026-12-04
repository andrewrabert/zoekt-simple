//! Go shardedSearcher: the live set of loaded shards, searched and listed
//! as one.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Instant;

use super::collect::{Aggregate, Collector};
use super::error::SearchError;
use super::ranked::RankedShard;
use super::sched::{Admission, Scheduler};
use crate::context::SearchPurpose;
use crate::shard::data::Shard;
use crate::{
    GoSort, ListOptions, NanoDuration, RepoList, SchedulingClass, SearchContext, SearchOptions,
    SearchResult, ShardPath,
};

/// Whether every shard present at startup has been loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Readiness {
    Loading,
    Ready,
}

/// What happens to one shard path in [`ShardSet::replace`].
#[derive(Debug)]
pub(crate) enum ShardChange {
    Loaded(Box<Shard>),
    Dropped,
}

/// A snapshot of the ranked shards (Go loaded).
#[derive(Debug, Clone)]
pub(crate) struct Loaded {
    pub(crate) shards: Arc<[Arc<RankedShard>]>,
    pub(crate) readiness: Readiness,
}

#[derive(Debug)]
pub(crate) struct ShardSet {
    scheduler: Scheduler,
    shards: Mutex<HashMap<ShardPath, Arc<RankedShard>>>,
    ready: RwLock<Readiness>,
    ranked: RwLock<Arc<[Arc<RankedShard>]>>,
}

impl ShardSet {
    pub(crate) fn new() -> ShardSet {
        let capacity = std::thread::available_parallelism().unwrap_or(NonZeroUsize::MIN);
        ShardSet {
            scheduler: Scheduler::new(capacity),
            shards: Mutex::new(HashMap::new()),
            ready: RwLock::new(Readiness::Loading),
            ranked: RwLock::new(Arc::from(Vec::new())),
        }
    }

    /// Go shardedSearcher.Search.
    pub(crate) fn search(
        &self,
        ctx: &SearchContext,
        q: &zoekt_query::Q,
        opts: &SearchOptions,
    ) -> Result<SearchResult, SearchError> {
        let admission = match ctx.purpose() {
            SearchPurpose::Query => Admission::Shed,
            SearchPurpose::HealthCheck => Admission::HealthCheck,
        };
        // MaxWallTime counts from the request's arrival, so it also bounds
        // the wait for the scheduler.
        let ctx = match opts.max_wall_time {
            NanoDuration(0) => ctx.with_cancel(),
            limit => ctx.with_timeout(limit),
        };

        let mut collector = Collector::new(opts);

        let start = Instant::now();
        let mut process = self
            .scheduler
            .acquire(&ctx, opts.scheduling_class, admission)?;
        let wait = start.elapsed();
        let start = Instant::now();

        let loaded = self.loaded();
        loaded
            .select(q.clone())
            .search(&ctx, &mut process, opts, &mut collector)?;

        let mut aggregate = match collector.finish() {
            Aggregate::Collected(result) => *result,
            Aggregate::Empty => SearchResult::default(),
        };

        if loaded.readiness == Readiness::Loading {
            // We may have missed results due to not being fully loaded.
            aggregate.stats.crashes += 1;
        }

        aggregate.stats.wait = NanoDuration::from(wait);
        aggregate.stats.duration = NanoDuration::from(start.elapsed());

        Ok(aggregate)
    }

    /// Go shardedSearcher.List. List is never shed: clients use it to learn
    /// what is indexed.
    pub(crate) fn list(
        &self,
        ctx: &SearchContext,
        q: &zoekt_query::Q,
        opts: &ListOptions,
    ) -> Result<RepoList, SearchError> {
        let q = q.clone().simplify();

        let _process =
            self.scheduler
                .acquire(ctx, SchedulingClass::Interactive, Admission::Wait)?;

        let loaded = self.loaded();
        let mut list = loaded.select(q).list(ctx, opts)?;

        if loaded.readiness == Readiness::Loading {
            // We may have missed results due to not being fully loaded.
            list.crashes += 1;
        }

        Ok(list)
    }

    /// Applies a batch of loaded and dropped shards and re-ranks the set.
    /// Dropped shards close once the last search holding them finishes.
    pub(crate) fn replace(&self, changes: HashMap<ShardPath, ShardChange>) {
        if changes.is_empty() {
            return;
        }

        let mut shards = self.shards.lock().unwrap_or_else(PoisonError::into_inner);
        for (path, change) in changes {
            match change {
                ShardChange::Loaded(shard) => {
                    shards.insert(path, Arc::new(RankedShard::new(*shard)));
                }
                ShardChange::Dropped => {
                    shards.remove(&path);
                }
            }
        }

        let mut ranked: Vec<Arc<RankedShard>> = shards.values().cloned().collect();
        ranked.go_sort_by(|a, b| a.rank_order(b));

        *self.ranked.write().unwrap_or_else(PoisonError::into_inner) = Arc::from(ranked);
    }

    /// Called once every shard present at startup has been passed to
    /// [`ShardSet::replace`]; from then on results stop reporting a crash.
    pub(crate) fn mark_ready(&self) {
        *self.ready.write().unwrap_or_else(PoisonError::into_inner) = Readiness::Ready;
    }

    fn loaded(&self) -> Loaded {
        // Readiness is read before the ranked shards so a ready snapshot
        // always holds the final startup set.
        let readiness = *self.ready.read().unwrap_or_else(PoisonError::into_inner);
        let shards = Arc::clone(&self.ranked.read().unwrap_or_else(PoisonError::into_inner));
        Loaded { shards, readiness }
    }
}
