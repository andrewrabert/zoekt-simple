//! Go's hitIterator interface (index/hititer.go) as a closed enum.

use crate::hits::distance::DistanceHits;
use crate::hits::hit::Hit;
use crate::hits::merged::MergedHits;
use crate::hits::postings::CompressedPostings;
use crate::stats::Stats;

/// Finds potential matches, as rune offsets in the concatenation of all
/// documents of a corpus.
#[derive(Debug)]
pub(crate) enum HitIterator<'s> {
    Postings(CompressedPostings<'s>),
    Merged(MergedHits<'s>),
    Distance(Box<DistanceHits<'s>>),
}

impl HitIterator<'_> {
    /// The first hit, or End.
    pub(crate) fn first(&mut self) -> Hit {
        match self {
            HitIterator::Postings(postings) => postings.first(),
            HitIterator::Merged(merged) => merged.first(),
            HitIterator::Distance(distance) => distance.first(),
        }
    }

    /// Skip hits up to and including limit. End skips everything.
    pub(crate) fn next(&mut self, limit: Hit) {
        match self {
            HitIterator::Postings(postings) => postings.next(limit),
            HitIterator::Merged(merged) => merged.next(limit),
            HitIterator::Distance(distance) => distance.next(limit),
        }
    }

    pub(crate) fn update_stats(&mut self, stats: &mut Stats) {
        match self {
            HitIterator::Postings(postings) => postings.update_stats(stats),
            HitIterator::Merged(merged) => merged.update_stats(stats),
            HitIterator::Distance(distance) => distance.update_stats(stats),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::corpus::RuneOffset;

    #[test]
    fn dispatches_to_nested_iterators() {
        // Merged postings 1, 10 and 5; distance partner at 4, 13.
        let (left_a, left_b, right) = ([1, 9], [5], [4, 9]);
        let first = HitIterator::Merged(MergedHits::new(
            vec![
                HitIterator::Postings(CompressedPostings::new(&left_a)),
                HitIterator::Postings(CompressedPostings::new(&left_b)),
            ],
            2,
        ));
        let second = HitIterator::Postings(CompressedPostings::new(&right));
        let mut iter = HitIterator::Distance(Box::new(DistanceHits::new(first, second, 3)));
        assert_eq!(iter.first(), Hit::At(RuneOffset(1)));
        iter.next(Hit::At(RuneOffset(1)));
        assert_eq!(iter.first(), Hit::At(RuneOffset(10)));
        iter.next(Hit::At(RuneOffset(10)));
        assert_eq!(iter.first(), Hit::End);

        let mut stats = Stats::default();
        iter.update_stats(&mut stats);
        assert_eq!(stats.ngram_lookups, 2);
    }
}
