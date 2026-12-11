//! Go regexp matching (grafana/regexp, the same semantics as Go's regexp package).
//!
//! The Go-syntax parse tree is translated to a regex-syntax `Hir` so Go's parse rules are kept,
//! and haystacks are decoded the way Go decodes them: each byte of invalid UTF-8 is a U+FFFD rune
//! of width 1.

use std::fmt::{self, Display, Formatter};
use std::ops::Range;
use std::str::FromStr;

use regex_automata::{Input, meta};
use regex_syntax::hir::{Class, ClassUnicode, ClassUnicodeRange, Hir, Look, Repetition};

use super::ast::{FlagState, Flags, MAX_RUNE, Node, Regexp, RepeatMax, Rune};
use super::parse::{ErrorCode, SyntaxError};
use crate::text::{Case, RegexpQuery};

/// A compiled Go regular expression (Go `*regexp.Regexp` from `regexp.Compile`).
#[derive(Clone, Debug)]
pub struct GoRegex {
    source: String,
    engine: meta::Regex,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchOutcome {
    Matched,
    Unmatched,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FirstMatch {
    At(Range<usize>),
    Absent,
}

/// A haystack as Go's matcher sees it: valid UTF-8, with each invalid byte replaced by U+FFFD.
enum GoText<'h> {
    Utf8(&'h [u8]),
    Repaired {
        text: Vec<u8>,
        /// Offsets in `text` where a 3-byte U+FFFD stands for one original byte.
        replaced: Vec<usize>,
    },
}

impl<'h> GoText<'h> {
    fn new(haystack: &'h [u8]) -> GoText<'h> {
        if std::str::from_utf8(haystack).is_ok() {
            return GoText::Utf8(haystack);
        }
        let mut text = Vec::with_capacity(haystack.len() + 16);
        let mut replaced = Vec::new();
        let mut rest = haystack;
        loop {
            match std::str::from_utf8(rest) {
                Ok(valid) => {
                    text.extend_from_slice(valid.as_bytes());
                    break;
                }
                Err(error) => {
                    // Go's utf8.DecodeRune reports every invalid sequence as U+FFFD of width 1.
                    let valid = error.valid_up_to();
                    text.extend_from_slice(&rest[..valid]);
                    replaced.push(text.len());
                    text.extend_from_slice("\u{FFFD}".as_bytes());
                    rest = &rest[valid + 1..];
                }
            }
        }
        GoText::Repaired { text, replaced }
    }

    fn bytes(&self) -> &[u8] {
        match self {
            GoText::Utf8(bytes) => bytes,
            GoText::Repaired { text, .. } => text,
        }
    }

    /// Maps an offset of `bytes()` (on a rune boundary) back to the original haystack.
    fn original(&self, offset: usize) -> usize {
        match self {
            GoText::Utf8(_) => offset,
            GoText::Repaired { replaced, .. } => {
                offset - 2 * replaced.partition_point(|&at| at < offset)
            }
        }
    }

    fn original_range(&self, range: Range<usize>) -> Range<usize> {
        self.original(range.start)..self.original(range.end)
    }
}

impl GoRegex {
    /// Go `(*Regexp).String`: the text this was compiled from. For a regexp compiled from a
    /// query, that is the text of its `Hir`.
    pub fn as_str(&self) -> &str {
        &self.source
    }

    /// Go `(*Regexp).Match`.
    pub fn is_match(&self, haystack: &[u8]) -> MatchOutcome {
        let text = GoText::new(haystack);
        if self.engine.is_match(Input::new(text.bytes())) {
            MatchOutcome::Matched
        } else {
            MatchOutcome::Unmatched
        }
    }

    /// Go `(*Regexp).FindIndex`.
    pub fn find(&self, haystack: &[u8]) -> FirstMatch {
        let text = GoText::new(haystack);
        match self.engine.find(Input::new(text.bytes())) {
            Some(found) => FirstMatch::At(text.original_range(found.range())),
            None => FirstMatch::Absent,
        }
    }

    /// Go `(*Regexp).FindAllIndex(b, -1)`.
    pub fn find_all(&self, haystack: &[u8]) -> Vec<Range<usize>> {
        let text = GoText::new(haystack);
        let bytes = text.bytes();
        let end = bytes.len();
        let mut matches = Vec::new();
        let mut pos = 0;
        let mut prev_match_end = None;
        while pos <= end {
            let Some(found) = self.engine.find(Input::new(bytes).span(pos..end)) else {
                break;
            };
            let mut accept = true;
            if found.end() == pos {
                // An empty match right after a previous match is ignored.
                if prev_match_end == Some(found.start()) {
                    accept = false;
                }
                // Move to the next rune.
                let width = bytes.get(pos).map_or(0, |&lead| Rune::utf8_width(lead));
                if width > 0 {
                    pos += width;
                } else {
                    pos = end + 1;
                }
            } else {
                pos = found.end();
            }
            prev_match_end = Some(found.end());
            if accept {
                matches.push(text.original_range(found.range()));
            }
        }
        matches
    }

    /// Go `regexp.QuoteMeta`.
    pub fn quote_meta(literal: &str) -> String {
        let mut quoted = String::with_capacity(2 * literal.len());
        for c in literal.chars() {
            if "\\.+*?()|[]{}^$".contains(c) {
                quoted.push('\\');
            }
            quoted.push(c);
        }
        quoted
    }
}

impl Regexp {
    /// The regex-syntax equivalent of this Go regexp. Captures are dropped: only match
    /// positions are ever asked for.
    pub fn to_hir(&self) -> Hir {
        let greedy = self.flags.state(Flags::NON_GREEDY) == FlagState::Clear;
        let repeat = |sub: &Regexp, min: u32, max: Option<u32>| {
            Hir::repetition(Repetition {
                min,
                max,
                greedy,
                sub: Box::new(sub.to_hir()),
            })
        };
        match &self.node {
            Node::NoMatch => Hir::fail(),
            Node::EmptyMatch => Hir::empty(),
            Node::Literal(literal) => {
                let folded = self.flags.state(Flags::FOLD_CASE) == FlagState::Set;
                Hir::concat(
                    literal
                        .0
                        .iter()
                        .map(|&rune| {
                            if folded {
                                // The rune and its whole case-folding orbit.
                                let orbit: Vec<(u32, u32)> = rune
                                    .case_orbit()
                                    .runes()
                                    .iter()
                                    .map(|variant| (variant.0, variant.0))
                                    .collect();
                                if orbit.len() > 1 {
                                    return Regexp::class_hir(&orbit);
                                }
                            }
                            match char::from_u32(rune.0) {
                                Some(c) => Hir::literal(c.to_string().into_bytes()),
                                // Go never decodes a surrogate, so it never matches one.
                                None => Hir::fail(),
                            }
                        })
                        .collect(),
                )
            }
            Node::CharClass(class) => {
                let ranges: Vec<(u32, u32)> = class
                    .0
                    .iter()
                    .map(|range| (range.lo.0, range.hi.0))
                    .collect();
                Regexp::class_hir(&ranges)
            }
            Node::AnyCharNotNl => Regexp::class_hir(&[(0, 0x09), (0x0B, MAX_RUNE)]),
            Node::AnyChar => Regexp::class_hir(&[(0, MAX_RUNE)]),
            Node::BeginLine => Hir::look(Look::StartLF),
            Node::EndLine => Hir::look(Look::EndLF),
            Node::BeginText => Hir::look(Look::Start),
            Node::EndText => Hir::look(Look::End),
            // Go's \b and \B are ASCII word boundaries.
            Node::WordBoundary => Hir::look(Look::WordAscii),
            Node::NoWordBoundary => Hir::look(Look::WordAsciiNegate),
            Node::Capture { sub, .. } => sub.to_hir(),
            Node::Star(sub) => repeat(sub, 0, None),
            Node::Plus(sub) => repeat(sub, 1, None),
            Node::Quest(sub) => repeat(sub, 0, Some(1)),
            Node::Repeat { sub, min, max } => {
                let max = match max {
                    RepeatMax::Bounded(max) => Some(*max),
                    RepeatMax::Unbounded => None,
                };
                repeat(sub, *min, max)
            }
            Node::Concat(subs) => Hir::concat(subs.iter().map(Regexp::to_hir).collect()),
            Node::Alternate(subs) => Hir::alternation(subs.iter().map(Regexp::to_hir).collect()),
        }
    }

    /// A Unicode class of the given rune ranges; surrogates, which Go never decodes, are left out.
    fn class_hir(ranges: &[(u32, u32)]) -> Hir {
        let mut unicode = Vec::with_capacity(ranges.len() + 1);
        for &(lo, hi) in ranges {
            let hi = hi.min(MAX_RUNE);
            for (lo, hi) in [(lo, hi.min(0xD7FF)), (lo.max(0xE000), hi)] {
                if let (Some(lo), Some(hi)) = (char::from_u32(lo), char::from_u32(hi))
                    && lo <= hi
                {
                    unicode.push(ClassUnicodeRange::new(lo, hi));
                }
            }
        }
        Hir::class(Class::Unicode(ClassUnicode::new(unicode)))
    }
}

impl FromStr for GoRegex {
    type Err = SyntaxError;

    /// Go `regexp.Compile`: Perl syntax, leftmost-first matching.
    fn from_str(source: &str) -> Result<GoRegex, SyntaxError> {
        let parsed = Regexp::parse(source, Flags::PERL)?;
        GoRegex::new(source.to_owned(), &parsed.to_hir())
    }
}

impl TryFrom<&RegexpQuery> for GoRegex {
    type Error = SyntaxError;

    /// Go newRegexpMatchTree's `regexp.Compile` of "(?i)" (when case-insensitive) followed
    /// by the regexp's text.
    fn try_from(query: &RegexpQuery) -> Result<GoRegex, SyntaxError> {
        let hir = match query.case {
            Case::Sensitive => query.regexp.to_hir(),
            Case::Insensitive => query.regexp.case_folded().to_hir(),
        };
        GoRegex::new(hir.to_string(), &hir)
    }
}

impl GoRegex {
    fn new(source: String, hir: &Hir) -> Result<GoRegex, SyntaxError> {
        match meta::Builder::new()
            .configure(
                meta::Config::new()
                    .nfa_size_limit(None)
                    .onepass_size_limit(None),
            )
            .build_from_hir(hir)
        {
            Ok(engine) => Ok(GoRegex { source, engine }),
            Err(_) => Err(SyntaxError {
                code: ErrorCode::Large,
                expr: source,
            }),
        }
    }
}

impl Display for GoRegex {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.source)
    }
}

impl Rune {
    /// The UTF-8 width of the rune that a valid UTF-8 lead byte starts.
    fn utf8_width(lead: u8) -> usize {
        match lead {
            0x00..=0x7F => 1,
            0x80..=0xDF => 2,
            0xE0..=0xEF => 3,
            _ => 4,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{Scope, TextQuery};

    fn regex(pattern: &str) -> GoRegex {
        pattern.parse().unwrap()
    }

    #[test]
    fn keeps_source_text() {
        let re = regex("a+b");
        assert_eq!(re.as_str(), "a+b");
        assert_eq!(re.to_string(), "a+b");
    }

    #[test]
    fn rejects_invalid_syntax() {
        let err = "a(".parse::<GoRegex>().unwrap_err();
        assert_eq!(err.code(), ErrorCode::MissingParen);
    }

    #[test]
    fn matches_anywhere_in_haystack() {
        assert_eq!(regex("b+").is_match(b"abbc"), MatchOutcome::Matched);
        assert_eq!(regex("x").is_match(b"abbc"), MatchOutcome::Unmatched);
    }

    #[test]
    fn caret_and_dollar_anchor_whole_text() {
        assert_eq!(regex("^b").is_match(b"a\nb"), MatchOutcome::Unmatched);
        assert_eq!(regex("a$").is_match(b"a\nb"), MatchOutcome::Unmatched);
        assert_eq!(regex("(?m)^b").is_match(b"a\nb"), MatchOutcome::Matched);
    }

    #[test]
    fn dot_does_not_match_newline_unless_s_flag() {
        assert_eq!(regex("a.b").is_match(b"a\nb"), MatchOutcome::Unmatched);
        assert_eq!(regex("(?s)a.b").is_match(b"a\nb"), MatchOutcome::Matched);
    }

    #[test]
    fn word_boundary_is_ascii() {
        assert_eq!(
            regex(r"\bfoo\b").is_match(b"a foo b"),
            MatchOutcome::Matched
        );
        assert_eq!(regex(r"\bfoo\b").is_match(b"afoo"), MatchOutcome::Unmatched);
        // é is not an ASCII word character, so there is a boundary before foo.
        assert_eq!(
            regex(r"\bfoo").is_match("éfoo".as_bytes()),
            MatchOutcome::Matched
        );
    }

    #[test]
    fn alternation_is_leftmost_first() {
        assert_eq!(regex("a|ab").find(b"ab"), FirstMatch::At(0..1));
    }

    #[test]
    fn non_greedy_repetition_matches_shortest() {
        assert_eq!(regex("a+?").find(b"aaa"), FirstMatch::At(0..1));
        assert_eq!(regex("a+").find(b"aaa"), FirstMatch::At(0..3));
    }

    #[test]
    fn find_reports_first_match_byte_range() {
        assert_eq!(regex("b+").find(b"abbcbb"), FirstMatch::At(1..3));
        assert_eq!(regex("z").find(b"abc"), FirstMatch::Absent);
    }

    #[test]
    fn find_maps_offsets_past_invalid_utf8_to_original_bytes() {
        assert_eq!(regex("a").find(b"\xff\xfea"), FirstMatch::At(2..3));
    }

    #[test]
    fn invalid_utf8_byte_is_one_replacement_rune() {
        assert_eq!(regex("^.$").is_match(b"\xff"), MatchOutcome::Matched);
        assert_eq!(regex("\u{FFFD}").find(b"a\xffb"), FirstMatch::At(1..2));
        // A truncated multi-byte sequence is one rune per byte.
        assert_eq!(regex("^..$").is_match(b"\xe2\x82"), MatchOutcome::Matched);
    }

    #[test]
    fn find_all_returns_non_overlapping_matches() {
        assert_eq!(regex("ab").find_all(b"abxabab"), [0..2, 3..5, 5..7]);
        assert!(regex("z").find_all(b"abc").is_empty());
    }

    #[test]
    fn find_all_skips_empty_match_right_after_a_match() {
        assert_eq!(regex("a*").find_all(b"baaac"), [0..0, 1..4, 5..5]);
    }

    #[test]
    fn find_all_on_empty_haystack_finds_empty_match() {
        assert_eq!(regex("x*").find_all(b""), vec![0..0]);
    }

    #[test]
    fn find_all_steps_over_multibyte_runes() {
        assert_eq!(regex("").find_all("é".as_bytes()), [0..0, 2..2]);
    }

    #[test]
    fn find_all_maps_offsets_around_invalid_utf8() {
        assert_eq!(regex(".").find_all(b"a\xffb"), [0..1, 1..2, 2..3]);
    }

    #[test]
    fn quote_meta_escapes_regexp_metacharacters() {
        assert_eq!(
            GoRegex::quote_meta(r"a.b*c(d)[e]{f}^$|+?\"),
            r"a\.b\*c\(d\)\[e\]\{f\}\^\$\|\+\?\\"
        );
        assert_eq!(GoRegex::quote_meta("plain-text"), "plain-text");
    }

    #[test]
    fn quoted_literal_matches_itself() {
        let re = regex(&GoRegex::quote_meta("a.b"));
        assert_eq!(re.is_match(b"a.b"), MatchOutcome::Matched);
        assert_eq!(re.is_match(b"axb"), MatchOutcome::Unmatched);
    }

    #[test]
    fn surrogate_literal_never_matches() {
        let re = Regexp::parse(r"\x{D800}", Flags::PERL).unwrap();
        let compiled = GoRegex::new(re.to_hir().to_string(), &re.to_hir()).unwrap();
        assert_eq!(
            compiled.is_match("\u{FFFD}".as_bytes()),
            MatchOutcome::Unmatched
        );
        assert_eq!(compiled.is_match(b"\xed\xa0\x80"), MatchOutcome::Unmatched);
    }

    #[test]
    fn case_fold_literal_matches_whole_orbit() {
        let re = Regexp::parse("(?i)k", Flags::PERL).unwrap();
        let compiled = GoRegex::new(String::new(), &re.to_hir()).unwrap();
        for haystack in ["k", "K", "\u{212A}"] {
            assert_eq!(
                compiled.is_match(haystack.as_bytes()),
                MatchOutcome::Matched,
                "{haystack}"
            );
        }
    }

    #[test]
    fn compiles_insensitive_query_case_folded() {
        let TextQuery::Regexp(mut query) = TextQuery::parse("fo+", Scope::Any).unwrap() else {
            panic!("fo+ is not a literal");
        };
        let insensitive = GoRegex::try_from(&query).unwrap();
        assert_eq!(insensitive.is_match(b"FOO"), MatchOutcome::Matched);

        query.case = Case::Sensitive;
        let sensitive = GoRegex::try_from(&query).unwrap();
        assert_eq!(sensitive.is_match(b"FOO"), MatchOutcome::Unmatched);
        assert_eq!(sensitive.is_match(b"foo"), MatchOutcome::Matched);
        assert_eq!(sensitive.as_str(), "(?:fo+)");
    }

    #[test]
    fn to_hir_drops_captures() {
        let re = Regexp::parse("(a)(?P<x>b)", Flags::PERL).unwrap();
        assert_eq!(re.to_hir().to_string(), "(?:ab)");
    }

    #[test]
    fn to_hir_keeps_counted_repetition() {
        let re = Regexp::parse("a{2,5}?", Flags::PERL).unwrap();
        assert_eq!(re.to_hir().to_string(), "a{2,5}?");
    }

    #[test]
    fn to_hir_of_no_match_fails_everything() {
        let re = Regexp {
            flags: Flags::default(),
            node: Node::NoMatch,
        };
        let compiled = GoRegex::new(String::new(), &re.to_hir()).unwrap();
        assert_eq!(compiled.is_match(b""), MatchOutcome::Unmatched);
    }

    #[test]
    fn utf8_width_follows_lead_byte() {
        assert_eq!(Rune::utf8_width(b'a'), 1);
        assert_eq!(Rune::utf8_width(0xC3), 2);
        assert_eq!(Rune::utf8_width(0xE2), 3);
        assert_eq!(Rune::utf8_width(0xF0), 4);
    }
}
