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

#[cfg(test)]
mod tests {
    use super::*;

    fn ngram(text: &str) -> Ngram {
        let runes: Vec<char> = text.chars().collect();
        Ngram::from([runes[0], runes[1], runes[2]])
    }

    #[test]
    fn packs_three_runes_into_21_bit_fields() {
        let packed = ngram("abc");
        assert_eq!(u64::from(packed), 0x61 << 42 | 0x62 << 21 | 0x63);
        assert_eq!(packed.runes(), [0x61, 0x62, 0x63]);
        assert_eq!(packed.to_string(), "abc");
    }

    #[test]
    fn round_trips_through_u64() {
        let packed = ngram("x\u{1F600}z");
        assert_eq!(Ngram::from(u64::from(packed)), packed);
        assert_eq!(packed.runes(), [0x78, 0x1F600, 0x7A]);
    }

    #[test]
    fn displays_non_scalar_runes_as_replacement_characters() {
        assert_eq!(Ngram::from(0xD800_u64).to_string(), "\0\0\u{FFFD}");
    }

    #[test]
    fn splits_text_into_an_ngram_per_rune_position() {
        assert_eq!(
            Ngram::split(b"abcd"),
            [
                NgramOffset {
                    ngram: ngram("abc"),
                    index: 0
                },
                NgramOffset {
                    ngram: ngram("bcd"),
                    index: 1
                },
            ]
        );
    }

    #[test]
    fn splits_text_shorter_than_three_runes_into_nothing() {
        assert!(Ngram::split(b"").is_empty());
        assert!(Ngram::split(b"ab").is_empty());
    }

    #[test]
    fn splits_multibyte_runes_as_single_positions() {
        let grams: Vec<String> = Ngram::split("h\u{e9}llo".as_bytes())
            .into_iter()
            .map(|offset| offset.ngram.to_string())
            .collect();
        assert_eq!(grams, ["h\u{e9}l", "\u{e9}ll", "llo"]);
    }

    #[test]
    fn splits_each_invalid_byte_into_a_replacement_rune() {
        let grams: Vec<Ngram> = Ngram::split(&[b'a', 0xFF, 0xFE, b'b'])
            .into_iter()
            .map(|offset| offset.ngram)
            .collect();
        assert_eq!(
            grams,
            [
                Ngram::from(['a', '\u{FFFD}', '\u{FFFD}']),
                Ngram::from(['\u{FFFD}', '\u{FFFD}', 'b']),
            ]
        );
    }

    #[test]
    fn enumerates_case_variants_in_odometer_order_ending_with_itself() {
        let variants: Vec<String> = ngram("aBc")
            .case_variants()
            .into_iter()
            .map(|variant| variant.to_string())
            .collect();
        assert_eq!(
            variants,
            ["ABc", "abc", "Abc", "aBC", "ABC", "abC", "AbC", "aBc"]
        );
    }

    #[test]
    fn caseless_ngram_has_only_itself_as_variant() {
        assert_eq!(ngram("1-2").case_variants(), [ngram("1-2")]);
    }

    #[test]
    fn non_scalar_runes_have_no_case_variants() {
        let surrogate = Ngram::from(0xD800_u64);
        assert_eq!(surrogate.case_variants(), [surrogate]);
    }

    #[test]
    fn orders_offsets_by_ngram_then_index() {
        let mut offsets = vec![
            NgramOffset {
                ngram: ngram("bbb"),
                index: 0,
            },
            NgramOffset {
                ngram: ngram("aaa"),
                index: 2,
            },
            NgramOffset {
                ngram: ngram("aaa"),
                index: 1,
            },
        ];
        offsets.sort();
        let order: Vec<(String, usize)> = offsets
            .into_iter()
            .map(|offset| (offset.ngram.to_string(), offset.index))
            .collect();
        assert_eq!(
            order,
            [
                ("aaa".to_owned(), 1),
                ("aaa".to_owned(), 2),
                ("bbb".to_owned(), 0)
            ]
        );
    }
}
