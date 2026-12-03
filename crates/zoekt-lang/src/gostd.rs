//! The Go standard library behavior go-enry and Zoekt rely on (strings, bytes, path,
//! path/filepath and unicode/utf8), where Rust's std differs.

use std::borrow::Cow;

/// Go `filepath.Ext` (Unix): the suffix from the final dot of the last path element.
pub(crate) fn ext(path: &str) -> &str {
    for (i, byte) in path.bytes().enumerate().rev() {
        match byte {
            b'/' => break,
            b'.' => return &path[i..],
            _ => {}
        }
    }
    ""
}

/// Go `filepath.Base` / `path.Base` (Unix): the last path element.
pub(crate) fn base(path: &str) -> &str {
    if path.is_empty() {
        return ".";
    }
    let trimmed = path.trim_end_matches('/');
    let last = match trimmed.rfind('/') {
        Some(slash) => &trimmed[slash + 1..],
        None => trimmed,
    };
    if last.is_empty() { "/" } else { last }
}

/// Go `filepath.Clean` (Unix): the shortest lexically equivalent path.
pub(crate) fn clean(path: &str) -> String {
    if path.is_empty() {
        return ".".to_owned();
    }
    let path = path.as_bytes();
    let rooted = path[0] == b'/';
    let n = path.len();
    let mut out: Vec<u8> = Vec::with_capacity(n);
    let (mut r, mut dotdot) = (0, 0);
    if rooted {
        out.push(b'/');
        r = 1;
        dotdot = 1;
    }
    while r < n {
        if path[r] == b'/' || (path[r] == b'.' && (r + 1 == n || path[r + 1] == b'/')) {
            r += 1;
        } else if path[r] == b'.' && path[r + 1] == b'.' && (r + 2 == n || path[r + 2] == b'/') {
            r += 2;
            if out.len() > dotdot {
                out.pop();
                while out.len() > dotdot && out[out.len() - 1] != b'/' {
                    out.pop();
                }
            } else if !rooted {
                if !out.is_empty() {
                    out.push(b'/');
                }
                out.extend_from_slice(b"..");
                dotdot = out.len();
            }
        } else {
            if (rooted && out.len() != 1) || (!rooted && !out.is_empty()) {
                out.push(b'/');
            }
            while r < n && path[r] != b'/' {
                out.push(path[r]);
                r += 1;
            }
        }
    }
    if out.is_empty() {
        out.push(b'.');
    }
    // Only whole path elements and ASCII separators were copied, so the bytes stay UTF-8.
    String::from_utf8(out)
        .unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned())
}

/// Go `strings.ToLower`: `unicode.ToLower` applied to every rune (one rune out per rune in).
pub(crate) fn to_lower(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    s.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// Go's rune decoding of a byte slice (`utf8.DecodeRune` in a loop): (offset, width, rune), where
/// every byte that is not part of a valid UTF-8 sequence decodes as U+FFFD with width 1.
pub(crate) fn runes(s: &[u8]) -> Vec<(usize, usize, char)> {
    let mut decoded = Vec::with_capacity(s.len());
    let mut at = 0;
    for chunk in s.utf8_chunks() {
        for (i, c) in chunk.valid().char_indices() {
            decoded.push((at + i, c.len_utf8(), c));
        }
        at += chunk.valid().len();
        for _ in chunk.invalid() {
            decoded.push((at, 1, char::REPLACEMENT_CHARACTER));
            at += 1;
        }
    }
    decoded
}

/// The text Go's regexp sees in a byte slice: every invalid byte becomes U+FFFD. Matching a
/// Unicode-mode Rust regex against it decides like Go's regexp does against the raw bytes.
pub(crate) fn go_text(s: &[u8]) -> Cow<'_, [u8]> {
    if std::str::from_utf8(s).is_ok() {
        return Cow::Borrowed(s);
    }
    let mut text = Vec::with_capacity(s.len() + 8);
    for chunk in s.utf8_chunks() {
        text.extend_from_slice(chunk.valid().as_bytes());
        for _ in chunk.invalid() {
            text.extend_from_slice("\u{FFFD}".as_bytes());
        }
    }
    Cow::Owned(text)
}

/// Go `bytes.Fields`: the runs of non-space runes (`unicode.IsSpace`).
pub(crate) fn fields(s: &[u8]) -> Vec<&[u8]> {
    let mut fields = Vec::new();
    let mut start: Option<usize> = None;
    for (at, _, c) in runes(s) {
        match (c.is_whitespace(), start) {
            (true, Some(from)) => {
                fields.push(&s[from..at]);
                start = None;
            }
            (false, None) => start = Some(at),
            _ => {}
        }
    }
    if let Some(from) = start {
        fields.push(&s[from..]);
    }
    fields
}

/// Go `bytes.TrimSpace`: `s` without leading and trailing space runes.
pub(crate) fn trim_space(s: &[u8]) -> &[u8] {
    let decoded = runes(s);
    let first = decoded.iter().find(|(_, _, c)| !c.is_whitespace());
    let last = decoded.iter().rev().find(|(_, _, c)| !c.is_whitespace());
    match (first, last) {
        (Some(&(from, _, _)), Some(&(at, width, _))) => &s[from..at + width],
        _ => &s[s.len()..],
    }
}

/// Go `bytes.Split(s, nil)`: one slice per rune.
pub(crate) fn split_runes(s: &[u8]) -> Vec<&[u8]> {
    runes(s)
        .into_iter()
        .map(|(at, width, _)| &s[at..at + width])
        .collect()
}

/// Go `bytes.Contains`.
pub(crate) fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    needle.is_empty()
        || haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

/// Go `bytes.Count`: non-overlapping occurrences (rune count + 1 for an empty separator).
pub(crate) fn count(haystack: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() {
        return runes(haystack).len() + 1;
    }
    let mut found = 0;
    let mut at = 0;
    while at + needle.len() <= haystack.len() {
        if haystack[at..at + needle.len()] == *needle {
            found += 1;
            at += needle.len();
        } else {
            at += 1;
        }
    }
    found
}
