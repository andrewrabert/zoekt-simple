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

#[cfg(test)]
mod tests {
    use super::*;

    use crate::corpus::RuneOffset;
    use crate::hits::postings::CompressedPostings;

    fn hits(iter: &mut MergedHits<'_>) -> Vec<u32> {
        let mut found = Vec::new();
        loop {
            let hit = iter.first();
            if hit == Hit::End {
                return found;
            }
            found.push(u32::from(hit));
            iter.next(hit);
        }
    }

    #[test]
    fn yields_the_sorted_union_of_its_iterators() {
        // 1, 4, 9 and 2, 4, 10.
        let (a, b) = ([1, 3, 5], [2, 2, 6]);
        let mut merged = MergedHits::new(
            vec![
                HitIterator::Postings(CompressedPostings::new(&a)),
                HitIterator::Postings(CompressedPostings::new(&b)),
            ],
            2,
        );
        assert_eq!(hits(&mut merged), [1, 2, 4, 9, 10]);
    }

    #[test]
    fn without_iterators_has_no_hits() {
        let mut merged = MergedHits::new(Vec::new(), 0);
        assert_eq!(merged.first(), Hit::End);
    }

    #[test]
    fn next_skips_every_iterator_to_the_limit() {
        let (a, b) = ([1, 3, 5], [2, 2, 6]);
        let mut merged = MergedHits::new(
            vec![
                HitIterator::Postings(CompressedPostings::new(&a)),
                HitIterator::Postings(CompressedPostings::new(&b)),
            ],
            0,
        );
        merged.next(Hit::At(RuneOffset(4)));
        assert_eq!(merged.first(), Hit::At(RuneOffset(9)));
    }

    #[test]
    fn reports_its_own_and_child_lookups() {
        let a = [1];
        let mut merged = MergedHits::new(
            vec![HitIterator::Postings(
                CompressedPostings::new(&a).with_lookups(1),
            )],
            3,
        );
        let mut stats = Stats::default();
        merged.update_stats(&mut stats);
        assert_eq!(stats.ngram_lookups, 4);
        assert_eq!(stats.index_bytes_loaded, 1);
        merged.update_stats(&mut stats);
        assert_eq!(stats.ngram_lookups, 4);
    }
}
