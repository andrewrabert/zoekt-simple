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
