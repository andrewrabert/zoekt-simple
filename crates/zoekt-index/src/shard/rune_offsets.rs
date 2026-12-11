//! Byte offsets of sampled runes (Go runeOffsetMap).

use crate::corpus::{CorpusOffset, RuneOffset};

/// Runes between samples.
const RUNE_OFFSET_FREQUENCY: u32 = 100;

/// Where the byte offset of a sampled rune stops following the ASCII
/// assumption of one byte per rune.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RuneOffsetCorrection {
    rune: RuneOffset,
    byte: CorpusOffset,
}

/// The corrections, in rune order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct RuneOffsetMap(Vec<RuneOffsetCorrection>);

impl RuneOffsetMap {
    /// The byte offset of the nearest sampled rune at or before `rune`, and
    /// the number of runes left to walk from there.
    pub(crate) fn lookup(&self, rune: RuneOffset) -> (u64, u32) {
        let left = rune.0 % RUNE_OFFSET_FREQUENCY;
        let sampled = rune.0 - left;
        let preceding = self
            .0
            .partition_point(|correction| correction.rune.0 <= sampled);
        let byte = match preceding.checked_sub(1).map(|index| self.0[index]) {
            Some(correction) => {
                u64::from(correction.byte.0) + u64::from(sampled) - u64::from(correction.rune.0)
            }
            None => u64::from(sampled),
        };
        (byte, left)
    }

    pub(crate) fn size_bytes(&self) -> usize {
        8 * self.0.len()
    }
}

impl From<&[u32]> for RuneOffsetMap {
    /// Go makeRuneOffsetMap: keeps the samples whose byte offset differs from
    /// the one expected if every rune since the last correction was 1 byte.
    fn from(offsets: &[u32]) -> RuneOffsetMap {
        let mut expected: u32 = 0;
        let mut corrections = Vec::new();
        for (index, &byte) in offsets.iter().enumerate() {
            if byte != expected {
                corrections.push(RuneOffsetCorrection {
                    rune: RuneOffset((index as u32).wrapping_mul(RUNE_OFFSET_FREQUENCY)),
                    byte: CorpusOffset(byte),
                });
                expected = byte;
            }
            expected = expected.wrapping_add(RUNE_OFFSET_FREQUENCY);
        }
        corrections.shrink_to_fit();
        RuneOffsetMap(corrections)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_samples_that_break_the_ascii_assumption() {
        let map = RuneOffsetMap::from(&[0, 100, 250, 350][..]);
        assert_eq!(
            map,
            RuneOffsetMap(vec![RuneOffsetCorrection {
                rune: RuneOffset(200),
                byte: CorpusOffset(250),
            }])
        );
        assert_eq!(map.size_bytes(), 8);
    }

    #[test]
    fn looks_up_from_the_nearest_preceding_sample() {
        let map = RuneOffsetMap::from(&[0, 100, 250, 350][..]);
        assert_eq!(map.lookup(RuneOffset(0)), (0, 0));
        assert_eq!(map.lookup(RuneOffset(150)), (100, 50));
        assert_eq!(map.lookup(RuneOffset(230)), (250, 30));
        assert_eq!(map.lookup(RuneOffset(330)), (350, 30));
    }

    #[test]
    fn ascii_corpus_needs_no_corrections() {
        let map = RuneOffsetMap::from(&[0, 100, 200][..]);
        assert_eq!(map, RuneOffsetMap::default());
        assert_eq!(map.lookup(RuneOffset(257)), (200, 57));
    }

    #[test]
    fn records_a_correction_at_the_first_sample() {
        let map = RuneOffsetMap::from(&[5][..]);
        assert_eq!(map.lookup(RuneOffset(10)), (5, 10));
        assert_eq!(map.lookup(RuneOffset(120)), (105, 20));
    }
}
