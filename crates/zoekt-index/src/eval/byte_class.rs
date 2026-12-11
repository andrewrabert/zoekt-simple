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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_letters_digits_space_and_punctuation() {
        let cases = [
            (b'a', ByteClass::Lower),
            (b'z', ByteClass::Lower),
            (b'A', ByteClass::Upper),
            (b'Z', ByteClass::Upper),
            (b'0', ByteClass::Digit),
            (b'9', ByteClass::Digit),
            (b' ', ByteClass::Space),
            (b'\n', ByteClass::Space),
            (b'.', ByteClass::Punct),
            (b',', ByteClass::Punct),
            (b';', ByteClass::Punct),
            (b'"', ByteClass::Punct),
            (b'\'', ByteClass::Punct),
        ];
        for (byte, class) in cases {
            assert_eq!(ByteClass::from(byte), class, "byte {:?}", byte as char);
        }
    }

    #[test]
    fn tabs_underscores_brackets_and_non_ascii_are_other() {
        for byte in [
            b'\t', b'\r', b'_', b'(', b')', b'/', b'-', b':', 0x00, 0x80, 0xc3, 0xff,
        ] {
            assert_eq!(ByteClass::from(byte), ByteClass::Other, "byte {byte:#x}");
        }
    }

    #[test]
    fn word_bytes_are_ascii_alphanumerics_and_underscore() {
        for byte in *b"azAZ09_" {
            assert_eq!(
                WordByte::from(byte),
                WordByte::Word,
                "byte {:?}",
                byte as char
            );
        }
    }

    #[test]
    fn punctuation_whitespace_and_non_ascii_are_not_word_bytes() {
        for byte in [
            b' ', b'\n', b'\t', b'.', b'-', b'$', b'@', b'[', b'`', b'{', 0x7f, 0xc3, 0xff,
        ] {
            assert_eq!(WordByte::from(byte), WordByte::Other, "byte {byte:#x}");
        }
    }
}
