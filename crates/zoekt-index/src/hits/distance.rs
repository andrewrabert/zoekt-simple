//! Go distanceHitIterator (index/hititer.go): hits of two ngrams a fixed
//! number of runes apart.

use crate::hits::hit::Hit;
use crate::hits::iterator::HitIterator;
use crate::stats::Stats;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DistanceState {
    Unstarted,
    Started,
}

#[derive(Debug)]
pub(crate) struct DistanceHits<'s> {
    first: HitIterator<'s>,
    second: HitIterator<'s>,
    distance: u32,
    state: DistanceState,
}

impl<'s> DistanceHits<'s> {
    pub(crate) fn new(
        first: HitIterator<'s>,
        second: HitIterator<'s>,
        distance: u32,
    ) -> DistanceHits<'s> {
        DistanceHits {
            first,
            second,
            distance,
            state: DistanceState::Unstarted,
        }
    }

    pub(crate) fn first(&mut self) -> Hit {
        if self.state == DistanceState::Unstarted {
            self.find_next();
            self.state = DistanceState::Started;
        }
        self.first.first()
    }

    pub(crate) fn next(&mut self, limit: Hit) {
        self.first.next(limit);
        let limit = u32::from(limit);
        let second_limit = limit.saturating_add(self.distance);
        self.second.next(Hit::from(second_limit));
        self.find_next();
    }

    pub(crate) fn update_stats(&mut self, stats: &mut Stats) {
        self.first.update_stats(stats);
        self.second.update_stats(stats);
    }

    /// Advance both iterators until the second hit is exactly distance
    /// runes after the first, using Go's wrapping uint32 arithmetic.
    fn find_next(&mut self) {
        loop {
            let (p1, p2) = (self.first.first(), self.second.first());
            if p1 == Hit::End || p2 == Hit::End {
                self.first.next(Hit::End);
                break;
            }
            let (p1, p2) = (u32::from(p1), u32::from(p2));
            let shifted = p1.wrapping_add(self.distance);
            if shifted < p2 {
                self.first
                    .next(Hit::from(p2.wrapping_sub(self.distance).wrapping_sub(1)));
            } else if shifted > p2 {
                self.second.next(Hit::from(shifted.wrapping_sub(1)));
            } else {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::corpus::RuneOffset;
    use crate::hits::postings::CompressedPostings;

    fn hits(iter: &mut DistanceHits<'_>) -> Vec<u32> {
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
    fn yields_first_hits_followed_by_a_second_hit_at_the_distance() {
        // first: 1, 10, 20; second: 4, 13, 30.
        let (first, second) = ([1, 9, 10], [4, 9, 17]);
        let mut distance = DistanceHits::new(
            HitIterator::Postings(CompressedPostings::new(&first)),
            HitIterator::Postings(CompressedPostings::new(&second)),
            3,
        );
        assert_eq!(hits(&mut distance), [1, 10]);
    }

    #[test]
    fn has_no_hits_when_nothing_lines_up() {
        let (first, second) = ([1, 9], [5, 9]);
        let mut distance = DistanceHits::new(
            HitIterator::Postings(CompressedPostings::new(&first)),
            HitIterator::Postings(CompressedPostings::new(&second)),
            3,
        );
        assert_eq!(distance.first(), Hit::End);
    }

    #[test]
    fn next_skips_to_pairs_after_the_limit() {
        // first: 1, 10, 20; second: 4, 13, 23.
        let (first, second) = ([1, 9, 10], [4, 9, 10]);
        let mut distance = DistanceHits::new(
            HitIterator::Postings(CompressedPostings::new(&first)),
            HitIterator::Postings(CompressedPostings::new(&second)),
            3,
        );
        distance.next(Hit::At(RuneOffset(15)));
        assert_eq!(distance.first(), Hit::At(RuneOffset(20)));
    }

    #[test]
    fn reports_stats_of_both_iterators() {
        let (first, second) = ([1], [4]);
        let mut distance = DistanceHits::new(
            HitIterator::Postings(CompressedPostings::new(&first).with_lookups(1)),
            HitIterator::Postings(CompressedPostings::new(&second).with_lookups(2)),
            3,
        );
        let mut stats = Stats::default();
        distance.update_stats(&mut stats);
        assert_eq!(stats.ngram_lookups, 3);
        assert_eq!(stats.index_bytes_loaded, 2);
    }
}
