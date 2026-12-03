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
