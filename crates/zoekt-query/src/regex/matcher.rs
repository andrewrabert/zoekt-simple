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
