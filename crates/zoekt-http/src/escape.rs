//! Go html/template's contextual escapers. Each template interpolation site
//! names the escaper of its Go context explicitly.

use std::fmt::{self, Write};

/// The html/template escaping pipeline of one interpolation context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Escaper {
    /// Text, RCDATA and quoted attribute values (htmlEscaper / attrEscaper / rcdataEscaper).
    Html,
    /// An unquoted attribute value (htmlNospaceEscaper).
    HtmlUnquotedAttr,
    /// The query or fragment part of a URL in a quoted attribute (urlEscaper, attrEscaper).
    UrlPartInAttr,
    /// A whole URL in a quoted attribute (urlFilter, urlNormalizer, attrEscaper).
    UrlInAttr,
    /// A JavaScript string literal in a script element (jsStrEscaper).
    JsString,
    /// A JavaScript string literal in an event handler attribute (jsStrEscaper; the
    /// attribute escaper after it is redundant and elided, as html/template does).
    JsStringInAttr,
}

/// Text that displays escaped for its context.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Escaped<'a> {
    escaper: Escaper,
    text: &'a [u8],
}

/// A Go int written as a JavaScript value (jsValEscaper): its JSON form,
/// padded with spaces because it starts or ends with an identifier character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct JsValue(pub(crate) i64);

/// How one rune is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Replacement {
    Keep,
    Text(&'static str),
    /// An HTML hexadecimal character reference, &#xNNNN;.
    HexEntity,
    /// A JavaScript escape, \uNNNN.
    UnicodeEscape,
}

/// Whether URL processing escapes reserved characters or keeps them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UrlProcessing {
    Escape,
    Normalize,
}

/// A byte that is not valid UTF-8, carried through a rendered template as two
/// private-use characters: U+10FFFF, then U+10FE00 plus the byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RawByte(u8);

const RAW_BYTE_MARK: char = '\u{10FFFF}';
const RAW_BYTE_BASE: u32 = 0x10_FE00;

impl RawByte {
    fn write(self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_char(RAW_BYTE_MARK)?;
        // 0x10FE00 + 0xFF is a valid scalar value, below 0x10FFFF.
        f.write_char(char::from_u32(RAW_BYTE_BASE + u32::from(self.0)).unwrap_or(RAW_BYTE_MARK))
    }
}

/// A rendered page as bytes, with every [`RawByte`] marker replaced by its
/// byte, as Go's escapers copy invalid UTF-8 through.
pub(crate) fn restore_raw_bytes(rendered: String) -> Vec<u8> {
    if !rendered.contains(RAW_BYTE_MARK) {
        return rendered.into_bytes();
    }
    let mut out = Vec::with_capacity(rendered.len());
    let mut chars = rendered.chars();
    while let Some(c) = chars.next() {
        if c == RAW_BYTE_MARK {
            match chars.next() {
                Some(next) if (RAW_BYTE_BASE..=RAW_BYTE_BASE + 0xFF).contains(&u32::from(next)) => {
                    out.push((u32::from(next) - RAW_BYTE_BASE) as u8);
                    continue;
                }
                Some(next) => {
                    let mut buf = [0; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                    out.extend_from_slice(next.encode_utf8(&mut buf).as_bytes());
                    continue;
                }
                None => {}
            }
        }
        let mut buf = [0; 4];
        out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
    }
    out
}

/// The value html/template substitutes for unsafe content.
const FILTER_FAILSAFE: &str = "ZgotmplZ";

impl Escaper {
    pub(crate) fn apply(self, text: &[u8]) -> Escaped<'_> {
        Escaped {
            escaper: self,
            text,
        }
    }

    fn html(c: char) -> Replacement {
        match c {
            '\0' => Replacement::Text("\u{FFFD}"),
            '"' => Replacement::Text("&#34;"),
            '&' => Replacement::Text("&amp;"),
            '\'' => Replacement::Text("&#39;"),
            '+' => Replacement::Text("&#43;"),
            '<' => Replacement::Text("&lt;"),
            '>' => Replacement::Text("&gt;"),
            _ => Replacement::Keep,
        }
    }

    fn html_unquoted(c: char) -> Replacement {
        match c {
            '\0' => Replacement::Text("&#xfffd;"),
            '\t' => Replacement::Text("&#9;"),
            '\n' => Replacement::Text("&#10;"),
            '\u{0B}' => Replacement::Text("&#11;"),
            '\u{0C}' => Replacement::Text("&#12;"),
            '\r' => Replacement::Text("&#13;"),
            ' ' => Replacement::Text("&#32;"),
            '"' => Replacement::Text("&#34;"),
            '&' => Replacement::Text("&amp;"),
            '\'' => Replacement::Text("&#39;"),
            '+' => Replacement::Text("&#43;"),
            '<' => Replacement::Text("&lt;"),
            '=' => Replacement::Text("&#61;"),
            '>' => Replacement::Text("&gt;"),
            '`' => Replacement::Text("&#96;"),
            '\u{FDD0}'..='\u{FDEF}' | '\u{FFF0}'..='\u{FFFF}' => Replacement::HexEntity,
            _ => Replacement::Keep,
        }
    }

    fn js_string(c: char) -> Replacement {
        match c {
            '\t' => Replacement::Text("\\t"),
            '\n' => Replacement::Text("\\n"),
            '\u{0C}' => Replacement::Text("\\f"),
            '\r' => Replacement::Text("\\r"),
            '\0'..='\u{1F}' => Replacement::UnicodeEscape,
            '"' => Replacement::Text("\\u0022"),
            '`' => Replacement::Text("\\u0060"),
            '&' => Replacement::Text("\\u0026"),
            '\'' => Replacement::Text("\\u0027"),
            '+' => Replacement::Text("\\u002b"),
            '/' => Replacement::Text("\\/"),
            '<' => Replacement::Text("\\u003c"),
            '>' => Replacement::Text("\\u003e"),
            '\\' => Replacement::Text("\\\\"),
            '\u{2028}' => Replacement::Text("\\u2028"),
            '\u{2029}' => Replacement::Text("\\u2029"),
            _ => Replacement::Keep,
        }
    }
}

impl Escaped<'_> {
    /// Writes text rune by rune as Go's escapers decode it: each byte that is not
    /// part of a valid UTF-8 sequence is one U+FFFD rune. Go copies such bytes
    /// through unchanged where its table has no entry for U+FFFD; a formatter
    /// can only write UTF-8, so they are written as [`RawByte`] markers that
    /// [`restore_raw_bytes`] turns back into the bytes.
    fn write_runes(
        f: &mut fmt::Formatter<'_>,
        text: &[u8],
        replace: fn(char) -> Replacement,
    ) -> fmt::Result {
        for chunk in text.utf8_chunks() {
            let valid = chunk.valid();
            let mut written = 0;
            for (i, c) in valid.char_indices() {
                let replacement = replace(c);
                if replacement == Replacement::Keep {
                    continue;
                }
                f.write_str(&valid[written..i])?;
                Self::write_replacement(f, c, replacement)?;
                written = i + c.len_utf8();
            }
            f.write_str(&valid[written..])?;
            for &byte in chunk.invalid() {
                match replace(char::REPLACEMENT_CHARACTER) {
                    Replacement::Keep => RawByte(byte).write(f)?,
                    replacement => {
                        Self::write_replacement(f, char::REPLACEMENT_CHARACTER, replacement)?
                    }
                }
            }
        }
        Ok(())
    }

    fn write_replacement(
        f: &mut fmt::Formatter<'_>,
        c: char,
        replacement: Replacement,
    ) -> fmt::Result {
        match replacement {
            Replacement::Keep => f.write_char(c),
            Replacement::Text(text) => f.write_str(text),
            Replacement::HexEntity => write!(f, "&#x{:x};", u32::from(c)),
            Replacement::UnicodeEscape => write!(f, "\\u{:04x}", u32::from(c)),
        }
    }

    /// Go urlFilter's isSafeURL: a URL is safe when it has no scheme or its
    /// scheme is http, https or mailto (compared with Unicode case folding).
    fn is_safe_url(text: &[u8]) -> bool {
        let Some(colon) = text.iter().position(|&b| b == b':') else {
            return true;
        };
        let protocol = &text[..colon];
        if protocol.contains(&b'/') {
            return true;
        }
        ["http", "https", "mailto"].iter().any(|scheme| {
            protocol
                .utf8_chunks()
                .flat_map(|chunk| {
                    chunk
                        .valid()
                        .chars()
                        .chain(chunk.invalid().iter().map(|_| char::REPLACEMENT_CHARACTER))
                })
                .map(|c| match c {
                    '\u{17F}' => 's',
                    '\u{212A}' => 'k',
                    c => c.to_ascii_lowercase(),
                })
                .eq(scheme.chars())
        })
    }

    /// Go processURLOnto: percent-encodes every byte outside the unreserved set,
    /// keeping reserved characters and valid escapes when normalizing.
    fn process_url(text: &[u8], processing: UrlProcessing) -> String {
        let normalize = processing == UrlProcessing::Normalize;
        let mut out = String::with_capacity(text.len() + 16);
        for (i, &c) in text.iter().enumerate() {
            let keep = match c {
                b'!' | b'#' | b'$' | b'&' | b'*' | b'+' | b',' | b'/' | b':' | b';' | b'='
                | b'?' | b'@' | b'[' | b']' => normalize,
                b'-' | b'.' | b'_' | b'~' => true,
                b'%' => {
                    normalize
                        && i + 2 < text.len()
                        && text[i + 1].is_ascii_hexdigit()
                        && text[i + 2].is_ascii_hexdigit()
                }
                _ => c.is_ascii_alphanumeric(),
            };
            if keep {
                out.push(char::from(c));
            } else {
                // Writing to a String cannot fail.
                let _ = write!(out, "%{c:02x}");
            }
        }
        out
    }
}

impl fmt::Display for Escaped<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.escaper {
            Escaper::Html => Self::write_runes(f, self.text, Escaper::html),
            Escaper::HtmlUnquotedAttr => {
                if self.text.is_empty() {
                    return f.write_str(FILTER_FAILSAFE);
                }
                Self::write_runes(f, self.text, Escaper::html_unquoted)
            }
            Escaper::UrlPartInAttr => {
                let escaped = Self::process_url(self.text, UrlProcessing::Escape);
                Self::write_runes(f, escaped.as_bytes(), Escaper::html)
            }
            Escaper::UrlInAttr => {
                let failsafe = format!("#{FILTER_FAILSAFE}");
                let filtered = if Self::is_safe_url(self.text) {
                    self.text
                } else {
                    failsafe.as_bytes()
                };
                let normalized = Self::process_url(filtered, UrlProcessing::Normalize);
                Self::write_runes(f, normalized.as_bytes(), Escaper::html)
            }
            Escaper::JsString | Escaper::JsStringInAttr => {
                Self::write_runes(f, self.text, Escaper::js_string)
            }
        }
    }
}

impl fmt::Display for JsValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, " {} ", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn escape(escaper: Escaper, text: &[u8]) -> Vec<u8> {
        restore_raw_bytes(escaper.apply(text).to_string())
    }

    #[test]
    fn html_escapes_markup_quotes_and_plus() {
        assert_eq!(
            escape(Escaper::Html, b"<a href=\"x\">&'+ b</a>"),
            b"&lt;a href=&#34;x&#34;&gt;&amp;&#39;&#43; b&lt;/a&gt;"
        );
    }

    #[test]
    fn html_replaces_nul_with_replacement_character() {
        assert_eq!(escape(Escaper::Html, b"a\0b"), "a\u{FFFD}b".as_bytes());
    }

    #[test]
    fn html_keeps_unicode_text() {
        assert_eq!(
            escape(Escaper::Html, "héllo ✓".as_bytes()),
            "héllo ✓".as_bytes()
        );
    }

    #[test]
    fn html_copies_invalid_utf8_bytes_through() {
        assert_eq!(escape(Escaper::Html, b"a\xffb\xc3<"), b"a\xffb\xc3&lt;");
    }

    #[test]
    fn unquoted_attribute_of_empty_text_is_the_failsafe() {
        assert_eq!(escape(Escaper::HtmlUnquotedAttr, b""), b"ZgotmplZ");
    }

    #[test]
    fn unquoted_attribute_escapes_whitespace_and_separators() {
        assert_eq!(
            escape(Escaper::HtmlUnquotedAttr, b"a b=c\t\x60d\n\0"),
            b"a&#32;b&#61;c&#9;&#96;d&#10;&#xfffd;"
        );
    }

    #[test]
    fn unquoted_attribute_escapes_noncharacters_as_hex_entities() {
        assert_eq!(
            escape(Escaper::HtmlUnquotedAttr, "\u{FDD0}\u{FFFE}".as_bytes()),
            b"&#xfdd0;&#xfffe;"
        );
    }

    #[test]
    fn unquoted_attribute_escapes_invalid_utf8_as_replacement_entity() {
        assert_eq!(escape(Escaper::HtmlUnquotedAttr, b"x\xff"), b"x&#xfffd;");
    }

    #[test]
    fn js_string_escapes_quotes_markup_and_slashes() {
        assert_eq!(
            escape(Escaper::JsString, b"a\"b'c</script>\\\x60&+"),
            b"a\\u0022b\\u0027c\\u003c\\/script\\u003e\\\\\\u0060\\u0026\\u002b"
        );
    }

    #[test]
    fn js_string_escapes_control_characters() {
        assert_eq!(
            escape(Escaper::JsString, b"\t\n\x0c\r\x01\x1f"),
            b"\\t\\n\\f\\r\\u0001\\u001f"
        );
    }

    #[test]
    fn js_string_escapes_line_and_paragraph_separators() {
        assert_eq!(
            escape(Escaper::JsStringInAttr, "\u{2028}\u{2029}".as_bytes()),
            b"\\u2028\\u2029"
        );
    }

    #[test]
    fn js_string_copies_invalid_utf8_through() {
        assert_eq!(escape(Escaper::JsString, b"\xfe"), b"\xfe");
    }

    #[test]
    fn url_part_percent_encodes_everything_but_unreserved() {
        assert_eq!(
            escape(Escaper::UrlPartInAttr, "a b&c/d?e=é-._~%41".as_bytes()),
            b"a%20b%26c%2fd%3fe%3d%c3%a9-._~%2541"
        );
    }

    #[test]
    fn whole_url_keeps_reserved_characters_and_html_escapes_ampersands() {
        assert_eq!(
            escape(Escaper::UrlInAttr, b"https://x.com/a b?q=1&r=%41"),
            b"https://x.com/a%20b?q=1&amp;r=%41"
        );
    }

    #[test]
    fn whole_url_escapes_an_invalid_percent_sequence() {
        assert_eq!(escape(Escaper::UrlInAttr, b"/a%zz%4"), b"/a%25zz%254");
    }

    #[test]
    fn whole_url_with_unsafe_scheme_becomes_failsafe() {
        assert_eq!(
            escape(Escaper::UrlInAttr, b"javascript:alert(1)"),
            b"#ZgotmplZ"
        );
        assert_eq!(
            escape(Escaper::UrlInAttr, b"data:text/html,x"),
            b"#ZgotmplZ"
        );
    }

    #[test]
    fn whole_url_schemes_compare_case_insensitively() {
        assert_eq!(escape(Escaper::UrlInAttr, b"HTTPS://x"), b"HTTPS://x");
        assert_eq!(escape(Escaper::UrlInAttr, b"MailTo:a@b"), b"MailTo:a@b");
    }

    #[test]
    fn whole_url_scheme_folds_long_s() {
        assert_eq!(
            escape(Escaper::UrlInAttr, "httpſ://x".as_bytes()),
            b"http%c5%bf://x"
        );
    }

    #[test]
    fn whole_url_with_slash_before_colon_has_no_scheme() {
        assert_eq!(escape(Escaper::UrlInAttr, b"/a:b"), b"/a:b");
        assert_eq!(escape(Escaper::UrlInAttr, b"relative"), b"relative");
    }

    #[test]
    fn js_value_is_padded_with_spaces() {
        assert_eq!(JsValue(5).to_string(), " 5 ");
        assert_eq!(JsValue(-12).to_string(), " -12 ");
    }

    #[test]
    fn rendering_without_markers_is_unchanged() {
        assert_eq!(
            restore_raw_bytes("plain ✓".to_owned()),
            "plain ✓".as_bytes()
        );
    }

    #[test]
    fn marker_followed_by_other_character_is_kept() {
        let rendered = format!("{RAW_BYTE_MARK}a");
        assert_eq!(restore_raw_bytes(rendered.clone()), rendered.as_bytes());
    }

    #[test]
    fn trailing_marker_is_kept() {
        let rendered = format!("x{RAW_BYTE_MARK}");
        assert_eq!(restore_raw_bytes(rendered.clone()), rendered.as_bytes());
    }

    #[test]
    fn every_byte_value_survives_a_marker_round_trip() {
        for byte in 0..=u8::MAX {
            let marker = format!(
                "{RAW_BYTE_MARK}{}",
                char::from_u32(RAW_BYTE_BASE + u32::from(byte)).unwrap()
            );
            assert_eq!(restore_raw_bytes(marker), [byte]);
        }
    }
}
