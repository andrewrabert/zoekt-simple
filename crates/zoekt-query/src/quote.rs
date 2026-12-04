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
