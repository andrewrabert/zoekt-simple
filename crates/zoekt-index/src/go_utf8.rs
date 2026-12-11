//! Go's UTF-8 decoding (`utf8.DecodeRune`, `for range string`).
//!
//! Each byte that does not start a valid UTF-8 sequence decodes to U+FFFD
//! with width 1, so invalid input gives one U+FFFD per byte, unlike
//! `String::from_utf8_lossy`. Surrogates and overlong forms are invalid.

/// The runes of a byte string, decoded as Go decodes them.
#[derive(Debug, Clone)]
pub struct GoRunes<'a>(&'a [u8]);

impl<'a> GoRunes<'a> {
    /// Go `utf8.DecodeRune`: the next rune and the number of bytes it used.
    pub fn next_with_width(&mut self) -> Option<(char, usize)> {
        let first = *self.0.first()?;
        let decoded = if first < 0x80 {
            (char::from(first), 1)
        } else {
            let width = match first {
                0xC2..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF4 => 4,
                _ => 0,
            };
            self.0
                .get(..width)
                .filter(|_| width > 0)
                .and_then(|sequence| std::str::from_utf8(sequence).ok())
                .and_then(|text| text.chars().next())
                .map_or((char::REPLACEMENT_CHARACTER, 1), |c| (c, width))
        };
        self.0 = &self.0[decoded.1..];
        Some(decoded)
    }

    /// The bytes not decoded yet.
    pub fn as_bytes(&self) -> &'a [u8] {
        self.0
    }
}

impl<'a> From<&'a [u8]> for GoRunes<'a> {
    fn from(bytes: &'a [u8]) -> GoRunes<'a> {
        GoRunes(bytes)
    }
}

impl Iterator for GoRunes<'_> {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        self.next_with_width().map(|(rune, _)| rune)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.0.len().div_ceil(4), Some(self.0.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(bytes: &[u8]) -> Vec<(char, usize)> {
        let mut runes = GoRunes::from(bytes);
        std::iter::from_fn(|| runes.next_with_width()).collect()
    }

    #[test]
    fn decodes_ascii_and_multibyte_runes_with_their_widths() {
        assert_eq!(
            decode("aé€😀".as_bytes()),
            vec![('a', 1), ('é', 2), ('€', 3), ('😀', 4)]
        );
    }

    #[test]
    fn invalid_lead_byte_decodes_to_one_replacement_per_byte() {
        assert_eq!(
            decode(&[0xFF, b'x', 0x80]),
            vec![('\u{FFFD}', 1), ('x', 1), ('\u{FFFD}', 1)]
        );
    }

    #[test]
    fn truncated_sequence_decodes_each_byte_as_replacement() {
        assert_eq!(
            decode(&[0xE2, 0x82]),
            vec![('\u{FFFD}', 1), ('\u{FFFD}', 1)]
        );
    }

    #[test]
    fn surrogate_encoding_is_invalid() {
        assert_eq!(
            GoRunes::from(&[0xED, 0xA0, 0x80][..]).collect::<String>(),
            "\u{FFFD}\u{FFFD}\u{FFFD}"
        );
    }

    #[test]
    fn overlong_encoding_is_invalid() {
        assert_eq!(
            GoRunes::from(&[0xC0, 0x80][..]).collect::<String>(),
            "\u{FFFD}\u{FFFD}"
        );
        assert_eq!(
            GoRunes::from(&[0xE0, 0x80, 0x80][..]).collect::<String>(),
            "\u{FFFD}\u{FFFD}\u{FFFD}"
        );
    }

    #[test]
    fn code_points_above_unicode_range_are_invalid() {
        assert_eq!(
            GoRunes::from(&[0xF4, 0x90, 0x80, 0x80][..]).count(),
            4,
            "U+110000 must decode as four replacement runes"
        );
        assert_eq!(GoRunes::from(&[0xF5, 0x80][..]).count(), 2);
    }

    #[test]
    fn remaining_bytes_follow_the_decoded_rune() {
        let mut runes = GoRunes::from("€b".as_bytes());
        assert_eq!(runes.next(), Some('€'));
        assert_eq!(runes.as_bytes(), b"b");
        assert_eq!(runes.next(), Some('b'));
        assert_eq!(runes.as_bytes(), b"");
        assert_eq!(runes.next(), None);
    }

    #[test]
    fn size_hint_bounds_rune_count_by_byte_count() {
        assert_eq!(GoRunes::from(&b"hello"[..]).size_hint(), (2, Some(5)));
        assert_eq!(GoRunes::from(&b""[..]).size_hint(), (0, Some(0)));
    }
}
