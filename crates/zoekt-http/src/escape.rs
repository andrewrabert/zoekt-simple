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
