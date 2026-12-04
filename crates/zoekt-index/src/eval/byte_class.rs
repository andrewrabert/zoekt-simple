//! Go byteClass / characterClass (index/bits.go).

/// The character class Go's scoreLine compares on both sides of a match
/// boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ByteClass {
    Lower,
    Upper,
    Digit,
    Punct,
    Other,
    Space,
}

/// Whether a byte is a word character for wordMatchTree (`[A-Za-z0-9_]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WordByte {
    Word,
    Other,
}

impl From<u8> for ByteClass {
    fn from(c: u8) -> ByteClass {
        match c {
            b'a'..=b'z' => ByteClass::Lower,
            b'A'..=b'Z' => ByteClass::Upper,
            b'0'..=b'9' => ByteClass::Digit,
            b' ' | b'\n' => ByteClass::Space,
            b'.' | b',' | b';' | b'"' | b'\'' => ByteClass::Punct,
            _ => ByteClass::Other,
        }
    }
}

impl From<u8> for WordByte {
    fn from(c: u8) -> WordByte {
        match c {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' => WordByte::Word,
            _ => WordByte::Other,
        }
    }
}
