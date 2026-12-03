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
