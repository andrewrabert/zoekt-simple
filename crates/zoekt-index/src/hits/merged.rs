//! Go mergingIterator (index/hititer.go): the union of several hit
//! iterators (the case variants of one ngram).

use crate::hits::hit::Hit;
use crate::hits::iterator::HitIterator;
use crate::stats::Stats;

#[derive(Debug)]
pub(crate) struct MergedHits<'s> {
    iters: Vec<HitIterator<'s>>,
    ngram_lookups: usize,
}

impl<'s> MergedHits<'s> {
    pub(crate) fn new(iters: Vec<HitIterator<'s>>, ngram_lookups: usize) -> MergedHits<'s> {
        MergedHits {
            iters,
            ngram_lookups,
        }
    }

    pub(crate) fn first(&mut self) -> Hit {
        self.iters
            .iter_mut()
            .map(HitIterator::first)
            .fold(Hit::End, Hit::min)
    }

    pub(crate) fn next(&mut self, limit: Hit) {
        for iter in &mut self.iters {
            iter.next(limit);
        }
    }

    pub(crate) fn update_stats(&mut self, stats: &mut Stats) {
        stats.ngram_lookups += self.ngram_lookups;
        self.ngram_lookups = 0;
        for iter in &mut self.iters {
            iter.update_stats(stats);
        }
    }
}
