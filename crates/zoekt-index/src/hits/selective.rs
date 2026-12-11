//! Go findSelectiveNgrams / minFrequencyNgramOffsets (index/indexdata.go):
//! choose the two ngrams of a pattern whose posting lists intersect least.

use crate::ngram::NgramOffset;

const NGRAM_SIZE: usize = 3;

/// A pattern's ngrams, sorted by (ngram, index), with their posting list
/// sizes in the same order.
#[derive(Debug, Clone)]
pub(crate) struct NgramFrequencies {
    offsets: Vec<NgramOffset>,
    index_map: Vec<usize>,
    frequencies: Vec<u32>,
}

impl NgramFrequencies {
    /// offsets are sorted by (ngram, index); frequencies[i] belongs to
    /// offsets[i].
    pub(crate) fn new(offsets: Vec<NgramOffset>, frequencies: Vec<u32>) -> NgramFrequencies {
        let mut index_map = vec![0; offsets.len()];
        for (i, offset) in offsets.iter().enumerate() {
            index_map[offset.index] = i;
        }
        NgramFrequencies {
            offsets,
            index_map,
            frequencies,
        }
    }

    /// The two least frequent ngrams, first before last in the pattern,
    /// moved apart when they overlap.
    pub(crate) fn selective(&self) -> (NgramOffset, NgramOffset) {
        let (mut first, mut last) = self.least_frequent();

        // Overlapping trigrams: shift one to shrink the intersection.
        if last.index - first.index < NGRAM_SIZE {
            let new_first_index = last.index.saturating_sub(NGRAM_SIZE);
            if new_first_index != first.index {
                first = self.offsets[self.index_map[new_first_index]];
            }

            let new_last_index = (first.index + NGRAM_SIZE).min(self.offsets.len() - 1);
            if new_last_index != last.index {
                last = self.offsets[self.index_map[new_last_index]];
            }
        }
        (first, last)
    }

    fn least_frequent(&self) -> (NgramOffset, NgramOffset) {
        let (mut idx0, mut idx1) = (0usize, 0usize);
        let (mut min0, mut min1) = (u32::MAX, u32::MAX);
        for (i, &x) in self.frequencies.iter().enumerate() {
            if x <= min0 {
                idx1 = idx0;
                idx0 = i;
                min1 = min0;
                min0 = x;
            } else if x <= min1 {
                idx1 = i;
                min1 = x;
            }
        }

        let (first, last) = (self.offsets[idx0], self.offsets[idx1]);
        if first.index > last.index {
            (last, first)
        } else {
            (first, last)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::ngram::Ngram;

    /// The pattern's ngrams sorted as callers sort them, with the frequency
    /// of the ngram at each pattern position.
    fn frequencies(pattern: &str, by_index: &[u32]) -> NgramFrequencies {
        let mut offsets = Ngram::split(pattern.as_bytes());
        offsets.sort();
        let frequencies = offsets
            .iter()
            .map(|offset| by_index[offset.index])
            .collect();
        NgramFrequencies::new(offsets, frequencies)
    }

    fn picked(frequencies: &NgramFrequencies) -> (String, usize, String, usize) {
        let (first, last) = frequencies.selective();
        (
            first.ngram.to_string(),
            first.index,
            last.ngram.to_string(),
            last.index,
        )
    }

    #[test]
    fn picks_the_two_rarest_ngrams_in_pattern_order() {
        assert_eq!(
            picked(&frequencies("abcdefg", &[1, 9, 9, 9, 1])),
            ("abc".to_owned(), 0, "efg".to_owned(), 4)
        );
    }

    #[test]
    fn moves_overlapping_picks_apart() {
        assert_eq!(
            picked(&frequencies("abcdef", &[10, 1, 1, 10])),
            ("abc".to_owned(), 0, "def".to_owned(), 3)
        );
    }

    #[test]
    fn single_ngram_pattern_picks_it_twice() {
        assert_eq!(
            picked(&frequencies("abc", &[5])),
            ("abc".to_owned(), 0, "abc".to_owned(), 0)
        );
    }

    #[test]
    fn short_overlapping_pattern_clamps_to_its_last_ngram() {
        assert_eq!(
            picked(&frequencies("abcd", &[3, 1])),
            ("abc".to_owned(), 0, "bcd".to_owned(), 1)
        );
    }

    #[test]
    fn maps_positions_through_sorted_ngram_order() {
        // Sorted order ("abz", "bza", "zab") differs from pattern order.
        assert_eq!(
            picked(&frequencies("zabza", &[1, 7, 1])),
            ("zab".to_owned(), 0, "bza".to_owned(), 2)
        );
    }
}
