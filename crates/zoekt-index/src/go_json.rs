//! JSON as Go's encoding/json writes it, for the requests sent to
//! universal-ctags: a request's encoded length decides whether it fits in
//! ctags' line buffer, and so which files get symbols, so it must match Go's
//! byte for byte. That is serde_json's output with HTML characters, U+2028
//! and U+2029 escaped inside strings, and floats in Go's shortest form.

use std::io;

/// Go's json.Marshal formatting on top of serde_json's: `<`, `>` and `&` are
/// written as `\u003c`, `\u003e` and `\u0026`, U+2028 and U+2029 as `\u2028` and
/// `\u2029`, and floats as Go's floatEncoder writes them (`8501`, not
/// `8501.0`; exponent form below 1e-6 and from 1e21).
#[derive(Debug, Clone, Copy, Default)]
pub struct GoJsonFormatter;

impl serde_json::ser::Formatter for GoJsonFormatter {
    fn write_string_fragment<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        fragment: &str,
    ) -> io::Result<()> {
        // Every escaped rune starts with one of these bytes: U+2028 and
        // U+2029 are E2 80 A8 and E2 80 A9 in UTF-8.
        let bytes = fragment.as_bytes();
        if !bytes
            .iter()
            .any(|&byte| matches!(byte, b'<' | b'>' | b'&' | 0xE2))
        {
            return writer.write_all(bytes);
        }
        let mut start = 0;
        let mut index = 0;
        while index < bytes.len() {
            let (escaped, width) = match bytes[index] {
                b'<' => ("\\u003c", 1),
                b'>' => ("\\u003e", 1),
                b'&' => ("\\u0026", 1),
                0xE2 => match bytes.get(index + 1..index + 3) {
                    Some([0x80, 0xA8]) => ("\\u2028", 3),
                    Some([0x80, 0xA9]) => ("\\u2029", 3),
                    _ => {
                        index += 1;
                        continue;
                    }
                },
                _ => {
                    index += 1;
                    continue;
                }
            };
            writer.write_all(&bytes[start..index])?;
            writer.write_all(escaped.as_bytes())?;
            index += width;
            start = index;
        }
        writer.write_all(&bytes[start..])
    }

    fn write_f64<W: ?Sized + io::Write>(&mut self, writer: &mut W, value: f64) -> io::Result<()> {
        GoFloat::from(value).write(writer)
    }

    fn write_f32<W: ?Sized + io::Write>(&mut self, writer: &mut W, value: f32) -> io::Result<()> {
        GoFloat::from(f64::from(value)).write(writer)
    }
}

/// A float as Go's encoding/json floatEncoder writes a float64.
#[derive(Debug, Clone, Copy)]
struct GoFloat(f64);

impl From<f64> for GoFloat {
    fn from(value: f64) -> GoFloat {
        GoFloat(value)
    }
}

impl GoFloat {
    /// Writes `text`; the common case, a plain decimal, without allocating.
    fn write<W: ?Sized + io::Write>(self, writer: &mut W) -> io::Result<()> {
        match self.is_plain() {
            true => write!(writer, "{}", self.0),
            false => writer.write_all(self.text().as_bytes()),
        }
    }

    fn is_plain(self) -> bool {
        let abs = self.0.abs();
        abs == 0.0 || (1e-6..1e21).contains(&abs)
    }

    /// strconv.AppendFloat(f, 'f', -1) for 1e-6 <= |f| < 1e21 (and 0), else
    /// 'e' with a signed exponent of at least one digit ("1e-7", "1e+21").
    fn text(self) -> String {
        if self.is_plain() {
            return format!("{}", self.0);
        }
        let exponent_form = format!("{:e}", self.0);
        match exponent_form.split_once('e') {
            Some((mantissa, exponent)) if !exponent.starts_with('-') => {
                format!("{mantissa}e+{exponent}")
            }
            _ => exponent_form,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(value: &impl serde::Serialize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut serializer = serde_json::Serializer::with_formatter(&mut out, GoJsonFormatter);
        value.serialize(&mut serializer).expect("encodes");
        out
    }

    #[test]
    fn escapes_html_and_line_separators() {
        let out = encode(&"<a&b>\u{2028}\u{2029} \u{2027}\u{e2}x");
        assert_eq!(
            out,
            "\"\\u003ca\\u0026b\\u003e\\u2028\\u2029 \u{2027}\u{e2}x\"".as_bytes()
        );
    }

    #[test]
    fn writes_floats_through_the_formatter() {
        assert_eq!(encode(&[1e21, 0.25]), b"[1e+21,0.25]");
    }

    #[test]
    fn writes_floats_like_go() {
        let cases = [
            (8501.0, "8501"),
            (0.5, "0.5"),
            (0.0, "0"),
            (1e-7, "1e-7"),
            (1e21, "1e+21"),
            (-2.5e22, "-2.5e+22"),
            (1e20, "100000000000000000000"),
        ];
        for (value, want) in cases {
            assert_eq!(GoFloat::from(value).text(), want, "{value}");
        }
    }
}
