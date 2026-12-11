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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_its_ngram_lookups_only_once() {
        let mut tree = NoMatchTree::new(3);
        let mut stats = Stats {
            ngram_lookups: 2,
            ..Stats::default()
        };
        tree.update_stats(&mut stats);
        assert_eq!(stats.ngram_lookups, 5);
        tree.update_stats(&mut stats);
        assert_eq!(stats.ngram_lookups, 5);
    }

    #[test]
    fn constant_no_match_reports_no_lookups() {
        let mut stats = Stats::default();
        NoMatchTree::default().update_stats(&mut stats);
        assert_eq!(stats.ngram_lookups, 0);
    }
}
