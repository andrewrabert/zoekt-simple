//! The Go standard library behavior go-enry and Zoekt rely on (strings, bytes, math, path,
//! path/filepath and unicode/utf8), where Rust's std differs.

mod shared;

use std::borrow::Cow;

use shared::runes;
pub(crate) use shared::{fields, go_log, split_runes, to_lower};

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_is_suffix_from_last_dot_of_last_element() {
        assert_eq!(ext("a/b.tar.gz"), ".gz");
        assert_eq!(ext("src/main.rs"), ".rs");
        assert_eq!(ext(".bashrc"), ".bashrc");
        assert_eq!(ext("trailing."), ".");
    }

    #[test]
    fn ext_ignores_dots_in_directories() {
        assert_eq!(ext("dir.d/file"), "");
        assert_eq!(ext("Makefile"), "");
        assert_eq!(ext(""), "");
    }

    #[test]
    fn base_is_last_element_ignoring_trailing_slashes() {
        assert_eq!(base("a/b/c.go"), "c.go");
        assert_eq!(base("a/b/"), "b");
        assert_eq!(base("name"), "name");
    }

    #[test]
    fn base_of_empty_and_root_paths() {
        assert_eq!(base(""), ".");
        assert_eq!(base("/"), "/");
        assert_eq!(base("///"), "/");
    }

    #[test]
    fn clean_collapses_separators_and_dot_elements() {
        assert_eq!(clean("a//b/./c/"), "a/b/c");
        assert_eq!(clean("./"), ".");
        assert_eq!(clean(""), ".");
        assert_eq!(clean("/"), "/");
    }

    #[test]
    fn clean_resolves_parent_elements() {
        assert_eq!(clean("a/../.."), "..");
        assert_eq!(clean("a/b/../../../c"), "../c");
        assert_eq!(clean("../../x"), "../../x");
    }

    #[test]
    fn clean_cannot_climb_above_root() {
        assert_eq!(clean("/../a"), "/a");
        assert_eq!(clean("/a/../.."), "/");
    }

    #[test]
    fn go_text_borrows_valid_utf8() {
        assert!(matches!(go_text("héllo".as_bytes()), Cow::Borrowed(b) if b == "héllo".as_bytes()));
    }

    #[test]
    fn go_text_replaces_each_invalid_byte_with_replacement_character() {
        assert_eq!(&*go_text(b"a\xff\xfeb"), "a\u{FFFD}\u{FFFD}b".as_bytes());
    }

    #[test]
    fn trim_space_strips_unicode_whitespace_at_both_ends() {
        assert_eq!(trim_space(b" \t hi there \n"), b"hi there");
        assert_eq!(trim_space("\u{a0}x\u{2003}".as_bytes()), b"x");
    }

    #[test]
    fn trim_space_of_only_whitespace_is_empty() {
        assert_eq!(trim_space(b" \t\r\n"), b"");
        assert_eq!(trim_space(b""), b"");
    }

    #[test]
    fn contains_finds_needle_and_accepts_empty_needle() {
        assert!(contains(b"#!/usr/bin/env -l", b"-l"));
        assert!(!contains(b"abc", b"abd"));
        assert!(contains(b"abc", b""));
        assert!(!contains(b"", b"a"));
    }

    #[test]
    fn count_counts_non_overlapping_occurrences() {
        assert_eq!(count(b"aaaa", b"aa"), 2);
        assert_eq!(count(b"aaa", b"aa"), 1);
        assert_eq!(count(b"var _i, _len, _i", b"_i"), 2);
        assert_eq!(count(b"abc", b"x"), 0);
    }

    #[test]
    fn count_of_empty_needle_is_rune_count_plus_one() {
        assert_eq!(count("héllo".as_bytes(), b""), 6);
        assert_eq!(count(b"", b""), 1);
        assert_eq!(count(b"a\xff", b""), 3);
    }

    #[test]
    fn to_lower_maps_ascii_and_unicode_one_rune_per_rune() {
        assert_eq!(to_lower("README.MD"), "readme.md");
        assert_eq!(to_lower("ÀÉÎ"), "àéî");
        assert_eq!(to_lower("İ"), "i");
    }

    #[test]
    fn fields_splits_on_runs_of_whitespace() {
        assert_eq!(fields(b"  a b\tc  "), vec![&b"a"[..], b"b", b"c"]);
        assert_eq!(fields("x\u{a0}y".as_bytes()), vec![&b"x"[..], b"y"]);
        assert!(fields(b"   ").is_empty());
    }

    #[test]
    fn split_runes_keeps_multibyte_runes_whole_and_invalid_bytes_single() {
        assert_eq!(
            split_runes("aé\u{1F600}".as_bytes()),
            vec!["a".as_bytes(), "é".as_bytes(), "\u{1F600}".as_bytes()]
        );
        assert_eq!(split_runes(b"\xff\xfe"), vec![&b"\xff"[..], b"\xfe"]);
    }

    #[test]
    fn go_log_special_values() {
        assert_eq!(go_log(1.0), 0.0);
        assert_eq!(go_log(0.0), f64::NEG_INFINITY);
        assert_eq!(go_log(f64::INFINITY), f64::INFINITY);
        assert!(go_log(-1.0).is_nan());
        assert!(go_log(f64::NAN).is_nan());
    }

    #[test]
    fn go_log_agrees_with_natural_logarithm() {
        for x in [2.0, 0.5, 10.0, 1e-9, 123_456.789, 5e-324] {
            let expected: f64 = f64::ln(x);
            assert!(
                (go_log(x) - expected).abs() <= expected.abs() * 4.0 * f64::EPSILON,
                "go_log({x}) = {} but ln = {expected}",
                go_log(x)
            );
        }
        assert_eq!(go_log(2.0), std::f64::consts::LN_2);
    }
}
