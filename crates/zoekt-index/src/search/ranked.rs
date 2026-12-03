//! Go rankedShard / mkRankedShard and searchOneShard / listOneShard: one
//! loaded shard with its rank, searched with crash recovery.

use std::any::Any;
use std::cmp::Ordering;
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::error::SearchError;
use crate::eval::error::{CorruptShard, EvalError};
use crate::shard::data::Shard;
use crate::{
    ListOptions, RepoList, Repository, SearchContext, SearchOptions, SearchResult, Stats, Tombstone,
};

#[derive(Debug)]
pub(crate) struct RankedShard {
    shard: Shard,
    priority: f64,
}

impl RankedShard {
    /// Go mkRankedShard: the priority is the largest RawConfig "priority" of
    /// the listed repositories, and never below 0.
    pub(crate) fn new(shard: Shard) -> RankedShard {
        let mut ranked = RankedShard {
            shard,
            priority: 0.0,
        };
        let priority = ranked.repos().map(Repository::priority).fold(0.0, f64::max);
        ranked.priority = priority;
        ranked
    }

    /// The repositories the shard lists (Go rankedShard.repos): the live
    /// ones, in shard order.
    pub(crate) fn repos(&self) -> impl Iterator<Item = &Repository> {
        self.shard
            .repos()
            .iter()
            .map(|repo| repo.repository())
            .filter(|repo| repo.tombstone == Tombstone::Searchable)
    }

    /// The shard ranking of Go's replace: higher priority first, then shards
    /// with a repository, then by repository name. Ordering::Less is Go's
    /// less(i, j) being true.
    pub(crate) fn rank_order(&self, other: &RankedShard) -> Ordering {
        let priority_diff = self.priority - other.priority;
        if priority_diff != 0.0 {
            return if priority_diff > 0.0 {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        match (self.repos().next(), other.repos().next()) {
            (Some(a), Some(b)) => a.name.cmp(&b.name),
            // Go: len(repos[i]) >= len(repos[j]).
            _ => {
                if self.repos().count() >= other.repos().count() {
                    Ordering::Less
                } else {
                    Ordering::Greater
                }
            }
        }
    }

    /// Go searchOneShard: a crashed shard yields a result with one crash.
    pub(crate) fn search(
        &self,
        ctx: &SearchContext,
        q: &zoekt_query::Q,
        opts: &SearchOptions,
    ) -> Result<SearchResult, SearchError> {
        let crashed = || SearchResult {
            stats: Stats {
                crashes: 1,
                ..Stats::default()
            },
            ..SearchResult::default()
        };
        match catch_unwind(AssertUnwindSafe(|| self.shard.search(ctx, q, opts))) {
            Ok(Ok(result)) => Ok(result),
            Ok(Err(EvalError::MatchTree(err))) => Err(err.into()),
            Ok(Err(EvalError::ListField(err))) => Err(err.into()),
            Ok(Err(EvalError::Crash(crash))) => {
                tracing::error!(operation = "search", shard = %self.shard, query = %q, error = %crash, "crashed shard");
                Ok(crashed())
            }
            Err(payload) => {
                self.log_panic("search", q, payload.as_ref());
                Ok(crashed())
            }
        }
    }

    /// Go listOneShard: a crashed shard yields a list with one crash.
    pub(crate) fn list(
        &self,
        ctx: &SearchContext,
        q: &zoekt_query::Q,
        opts: &ListOptions,
    ) -> Result<RepoList, SearchError> {
        let crashed = || RepoList {
            crashes: 1,
            ..RepoList::default()
        };
        match catch_unwind(AssertUnwindSafe(|| self.shard.list(ctx, q, opts))) {
            Ok(Ok(list)) => Ok(list),
            Ok(Err(EvalError::MatchTree(err))) => Err(err.into()),
            Ok(Err(EvalError::ListField(err))) => Err(err.into()),
            Ok(Err(EvalError::Crash(crash))) => {
                tracing::error!(operation = "list", shard = %self.shard, query = %q, error = %crash, "crashed shard");
                Ok(crashed())
            }
            Err(payload) => {
                self.log_panic("list", q, payload.as_ref());
                Ok(crashed())
            }
        }
    }

    /// Go logShardCrash for a recovered panic.
    fn log_panic(&self, operation: &'static str, q: &zoekt_query::Q, payload: &(dyn Any + Send)) {
        if let Some(corrupt) = payload.downcast_ref::<CorruptShard>() {
            tracing::error!(operation, shard = %self.shard, query = %q, error = %corrupt, "crashed shard");
        } else if let Some(message) = payload.downcast_ref::<&'static str>() {
            tracing::error!(operation, shard = %self.shard, query = %q, panic = %message, "crashed shard");
        } else if let Some(message) = payload.downcast_ref::<String>() {
            tracing::error!(operation, shard = %self.shard, query = %q, panic = %message, "crashed shard");
        } else {
            tracing::error!(operation, shard = %self.shard, query = %q, "crashed shard");
        }
    }
}
