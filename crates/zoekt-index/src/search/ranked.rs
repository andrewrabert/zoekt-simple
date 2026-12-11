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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::set::tests::{repository, shard_file};
    use zoekt_query::Q;

    fn ranked(dir: &std::path::Path, repository: Repository) -> RankedShard {
        let path = shard_file(dir, repository, &[("a.go", "foo\n")]);
        RankedShard::new(Shard::open(&path).unwrap())
    }

    #[test]
    fn priority_comes_from_raw_config() {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = repository("alpha", 1);
        repo.raw_config
            .insert("priority".to_owned(), "7.5".to_owned());
        assert_eq!(ranked(dir.path(), repo).priority, 7.5);
    }

    #[test]
    fn negative_priority_is_raised_to_zero() {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = repository("alpha", 1);
        repo.raw_config
            .insert("priority".to_owned(), "-3".to_owned());
        assert_eq!(ranked(dir.path(), repo).priority, 0.0);
    }

    #[test]
    fn tombstoned_repositories_are_not_listed() {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = repository("alpha", 1);
        repo.tombstone = Tombstone::Tombstoned;
        assert_eq!(ranked(dir.path(), repo).repos().count(), 0);
    }

    #[test]
    fn higher_priority_ranks_first_then_name() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let mut important = repository("zeta", 1);
        important
            .raw_config
            .insert("priority".to_owned(), "2".to_owned());
        let important = ranked(first.path(), important);
        let alpha = ranked(second.path(), repository("alpha", 2));
        assert_eq!(important.rank_order(&alpha), Ordering::Less);
        assert_eq!(alpha.rank_order(&important), Ordering::Greater);

        let third = tempfile::tempdir().unwrap();
        let beta = ranked(third.path(), repository("beta", 3));
        assert_eq!(alpha.rank_order(&beta), Ordering::Less);
        assert_eq!(beta.rank_order(&alpha), Ordering::Greater);
        assert_eq!(alpha.rank_order(&alpha), Ordering::Equal);
    }

    #[test]
    fn shard_with_live_repository_ranks_before_one_without() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let mut gone = repository("aaa", 1);
        gone.tombstone = Tombstone::Tombstoned;
        let gone = ranked(first.path(), gone);
        let live = ranked(second.path(), repository("zzz", 2));
        assert_eq!(live.rank_order(&gone), Ordering::Less);
        assert_eq!(gone.rank_order(&live), Ordering::Greater);
    }

    #[test]
    fn search_and_list_answer_for_the_shard() {
        let dir = tempfile::tempdir().unwrap();
        let shard = ranked(dir.path(), repository("alpha", 1));
        let q: Q = "foo".parse().unwrap();
        let ctx = SearchContext::background();
        let result = shard.search(&ctx, &q, &SearchOptions::default()).unwrap();
        assert_eq!(result.files.len(), 1);
        assert_eq!(result.stats.crashes, 0);
        let list = shard.list(&ctx, &q, &ListOptions::default()).unwrap();
        assert!(matches!(list.repos, crate::ListedRepos::Entries(entries) if entries.len() == 1));
    }

    #[test]
    fn shard_errors_propagate_instead_of_counting_crashes() {
        let dir = tempfile::tempdir().unwrap();
        let shard = ranked(dir.path(), repository("alpha", 1));
        let ctx = SearchContext::background();
        let q: Q = "type:repo foo".parse().unwrap();
        assert!(matches!(
            shard.search(&ctx, &q, &SearchOptions::default()),
            Err(SearchError::MatchTree(_))
        ));
        let q: Q = "foo".parse().unwrap();
        assert!(matches!(
            shard.list(&ctx, &q, &ListOptions::from(7)),
            Err(SearchError::ListField(crate::ListFieldError::Unknown(7)))
        ));
    }
}
