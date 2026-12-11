use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use zoekt_index::{DirectorySearcher, ListOptions, RepoStats, SearchContext, SearchError};
use zoekt_query::{Const, Q};

/// How long fetched repository statistics are reused (Go statsStaleNess).
const STALENESS: Duration = Duration::from_secs(30);

/// The index-wide repository statistics the search box and about pages show (Go fetchStats).
#[derive(Debug, Default)]
pub(crate) struct StatsCache {
    last: Mutex<CachedStats>,
}

#[derive(Debug, Clone, Default)]
enum CachedStats {
    #[default]
    Unfetched,
    Fetched {
        stats: RepoStats,
        fetched_at: Instant,
    },
}

impl StatsCache {
    /// Returns the cached statistics while they are at most 30 s old, and lists
    /// every repository to refresh them otherwise. The lock is not held while listing.
    pub(crate) fn fetch(
        &self,
        ctx: &SearchContext,
        searcher: &DirectorySearcher,
    ) -> Result<RepoStats, SearchError> {
        let cached = self
            .last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let CachedStats::Fetched { stats, fetched_at } = cached
            && fetched_at.elapsed() <= STALENESS
        {
            return Ok(stats);
        }

        let list = searcher.list(ctx, &Q::Const(Const::MatchAll), &ListOptions::default())?;
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = CachedStats::Fetched {
            stats: list.stats.clone(),
            fetched_at: Instant::now(),
        };
        Ok(list.stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zoekt_index::{ContextError, IndexDir};

    fn empty_index() -> (tempfile::TempDir, DirectorySearcher) {
        let dir = tempfile::tempdir().unwrap();
        let searcher = DirectorySearcher::new(IndexDir::from(dir.path().to_path_buf()));
        (dir, searcher)
    }

    fn cached(repos: usize, age: Duration) -> StatsCache {
        StatsCache {
            last: Mutex::new(CachedStats::Fetched {
                stats: RepoStats {
                    repos,
                    ..Default::default()
                },
                fetched_at: Instant::now() - age,
            }),
        }
    }

    #[test]
    fn first_fetch_lists_the_index_and_remembers_it() {
        let (_dir, searcher) = empty_index();
        let cache = StatsCache::default();
        let stats = cache
            .fetch(&SearchContext::background(), &searcher)
            .unwrap();
        assert_eq!(stats.repos, 0);
        assert!(matches!(
            *cache.last.lock().unwrap(),
            CachedStats::Fetched { .. }
        ));
    }

    #[test]
    fn fresh_statistics_are_reused() {
        let (_dir, searcher) = empty_index();
        let cache = cached(7, Duration::from_secs(1));
        let stats = cache
            .fetch(&SearchContext::background(), &searcher)
            .unwrap();
        assert_eq!(stats.repos, 7);
    }

    #[test]
    fn stale_statistics_are_refreshed() {
        let (_dir, searcher) = empty_index();
        let cache = cached(7, Duration::from_secs(31));
        let stats = cache
            .fetch(&SearchContext::background(), &searcher)
            .unwrap();
        assert_eq!(stats.repos, 0);
    }

    #[test]
    fn failed_refresh_keeps_nothing_cached() {
        let (_dir, searcher) = empty_index();
        let cache = StatsCache::default();
        let ctx = SearchContext::background().with_cancel();
        ctx.cancel();
        let err = cache.fetch(&ctx, &searcher).unwrap_err();
        assert!(
            matches!(err, SearchError::Context(ContextError::Canceled)),
            "{err:?}"
        );
        assert!(matches!(
            *cache.last.lock().unwrap(),
            CachedStats::Unfetched
        ));
    }
}
