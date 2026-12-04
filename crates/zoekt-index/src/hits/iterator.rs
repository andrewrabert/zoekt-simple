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
