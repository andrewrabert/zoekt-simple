//! The trigram key (Go `ngram`): three 21-bit runes packed into a u64.

use std::fmt;

use crate::go_utf8::GoRunes;

const NGRAM_SIZE: usize = 3;
const RUNE_MASK: u64 = (1 << 21) - 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(crate) struct Ngram(u64);

/// An ngram and its position in the list `Ngram::split` returned (Go
/// `runeNgramOff`); ordered by ngram, then position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct NgramOffset {
    pub(crate) ngram: Ngram,
    pub(crate) index: usize,
}

impl Ngram {
    /// Go `ngramToRunes`.
    pub(crate) fn runes(self) -> [u32; 3] {
        [
            ((self.0 >> 42) & RUNE_MASK) as u32,
            ((self.0 >> 21) & RUNE_MASK) as u32,
            (self.0 & RUNE_MASK) as u32,
        ]
    }

    /// Go `generateCaseNgrams`: every combination of the runes' simple case
    /// folds, in Go's odometer order, ending with the ngram itself.
    pub(crate) fn case_variants(self) -> Vec<Ngram> {
        let original = self.runes();
        // Go steps each rune with `unicode.SimpleFold`: to the next larger case variant,
        // wrapping to the least. Values that are not scalar values have no variants.
        let orbits = original.map(|rune| match char::from_u32(rune) {
            Some(c) => zoekt_query::Rune::from(c)
                .case_orbit()
                .runes()
                .iter()
                .map(|&variant| u32::from(variant))
                .collect(),
            None => vec![rune],
        });
        let mut at: [usize; NGRAM_SIZE] =
            std::array::from_fn(|i| orbits[i].partition_point(|&variant| variant < original[i]));
        let mut current = original;
        let mut variants = Vec::with_capacity(8);
        loop {
            for i in 0..NGRAM_SIZE {
                at[i] = (at[i] + 1) % orbits[i].len();
                current[i] = orbits[i][at[i]];
                if current[i] != original[i] {
                    break;
                }
            }
            variants.push(Ngram::from_runes(current));
            if current == original {
                break;
            }
        }
        variants
    }

    /// Go `splitNGrams`: the ngram at every rune position of `text`
    /// (invalid UTF-8 bytes decode to U+FFFD, one per byte).
    pub(crate) fn split(text: &[u8]) -> Vec<NgramOffset> {
        let mut gram = ['\0'; NGRAM_SIZE];
        let mut rune_count = 0;
        let mut result = Vec::with_capacity(text.len());
        for rune in GoRunes::from(text) {
            gram = [gram[1], gram[2], rune];
            rune_count += 1;
            if rune_count < NGRAM_SIZE {
                continue;
            }
            let index = result.len();
            result.push(NgramOffset {
                ngram: Ngram::from(gram),
                index,
            });
        }
        result
    }

    /// Go `runesToNGram`.
    fn from_runes(runes: [u32; 3]) -> Ngram {
        Ngram(u64::from(runes[0]) << 42 | u64::from(runes[1]) << 21 | u64::from(runes[2]))
    }
}

impl From<[char; 3]> for Ngram {
    fn from(runes: [char; 3]) -> Ngram {
        Ngram::from_runes(runes.map(u32::from))
    }
}

impl From<u64> for Ngram {
    fn from(value: u64) -> Ngram {
        Ngram(value)
    }
}

impl From<Ngram> for u64 {
    fn from(ngram: Ngram) -> u64 {
        ngram.0
    }
}

impl fmt::Display for Ngram {
    /// Go's `string([]rune)`: runes that are not scalar values print as U+FFFD.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.runes().into_iter().try_for_each(|rune| {
            fmt::Write::write_char(
                f,
                char::from_u32(rune).unwrap_or(char::REPLACEMENT_CHARACTER),
            )
        })
    }
}
