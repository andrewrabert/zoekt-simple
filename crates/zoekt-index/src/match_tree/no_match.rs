//! Go noMatchTree (index/matchiter.go): matches nothing, and carries the
//! ngram lookups made before an ngram turned out to be absent.

use crate::stats::Stats;

#[derive(Debug, Clone, Default)]
pub(crate) struct NoMatchTree {
    ngram_lookups: usize,
}

impl NoMatchTree {
    pub(crate) fn new(ngram_lookups: usize) -> NoMatchTree {
        NoMatchTree { ngram_lookups }
    }

    /// Report the lookups once.
    pub(crate) fn update_stats(&mut self, stats: &mut Stats) {
        stats.ngram_lookups += self.ngram_lookups;
        self.ngram_lookups = 0;
    }
}
