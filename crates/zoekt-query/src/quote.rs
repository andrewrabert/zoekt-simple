//! Go's `%q` formatting of strings (strconv.Quote), used in query strings.

use std::fmt::{self, Display, Formatter, Write};

use crate::regex::{Printability, Rune};

/// Formats a string as Go's `strconv.Quote` does: double-quoted, with unprintable runes escaped.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GoQuoted<'s>(pub(crate) &'s str);

impl Display for GoQuoted<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_char('"')?;
        for c in self.0.chars() {
            match c {
                '"' | '\\' => {
                    f.write_char('\\')?;
                    f.write_char(c)?;
                }
                c if Rune::from(c).printability() == Printability::Printable => f.write_char(c)?,
                '\u{07}' => f.write_str("\\a")?,
                '\u{08}' => f.write_str("\\b")?,
                '\u{0C}' => f.write_str("\\f")?,
                '\n' => f.write_str("\\n")?,
                '\r' => f.write_str("\\r")?,
                '\t' => f.write_str("\\t")?,
                '\u{0B}' => f.write_str("\\v")?,
                c if c < ' ' || c == '\u{7F}' => write!(f, "\\x{:02x}", u32::from(c))?,
                c if u32::from(c) < 0x1_0000 => write!(f, "\\u{:04x}", u32::from(c))?,
                c => write!(f, "\\U{:08x}", u32::from(c))?,
            }
        }
        f.write_char('"')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_plain_ascii_unchanged() {
        assert_eq!(GoQuoted("foo bar").to_string(), r#""foo bar""#);
    }

    #[test]
    fn quotes_empty_string_as_empty_quotes() {
        assert_eq!(GoQuoted("").to_string(), r#""""#);
    }

    #[test]
    fn escapes_double_quote_and_backslash() {
        assert_eq!(GoQuoted(r#"a"b\c"#).to_string(), r#""a\"b\\c""#);
    }

    #[test]
    fn escapes_c_control_characters_by_name() {
        assert_eq!(
            GoQuoted("\u{07}\u{08}\u{0C}\n\r\t\u{0B}").to_string(),
            r#""\a\b\f\n\r\t\v""#
        );
    }

    #[test]
    fn escapes_other_ascii_controls_as_hex() {
        assert_eq!(
            GoQuoted("\u{00}\u{1F}\u{7F}").to_string(),
            r#""\x00\x1f\x7f""#
        );
    }

    #[test]
    fn keeps_printable_unicode_unescaped() {
        assert_eq!(GoQuoted("héllo ☺ Δ").to_string(), "\"héllo ☺ Δ\"");
    }

    #[test]
    fn escapes_unprintable_bmp_runes_as_short_unicode() {
        // No-break space (Zs) and zero-width space (Cf) are not printable in Go.
        assert_eq!(GoQuoted("\u{A0}\u{200B}").to_string(), r#""\u00a0\u200b""#);
    }

    #[test]
    fn escapes_unprintable_supplementary_runes_as_long_unicode() {
        assert_eq!(GoQuoted("\u{E0001}").to_string(), r#""\U000e0001""#);
    }
}
