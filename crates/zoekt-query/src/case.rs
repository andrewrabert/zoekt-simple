//! The `case:` directive (Go `caseQ` and `setCase`).

use std::fmt::{self, Display, Formatter};
use std::str::FromStr;

use crate::parse::ParseError;
use crate::regex::{Flags, Literal, Node, Regexp, Rune};
use crate::text::{Case, RegexpQuery, Substring, TextQuery};

/// How a list's text atoms treat case (Go `caseQ.Flavor`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseMode {
    Yes,
    No,
    /// Case-sensitive when the pattern has upper-case ASCII letters.
    Auto,
}

impl Substring {
    pub(crate) fn apply_case(&mut self, mode: CaseMode) {
        self.case = match mode {
            CaseMode::Yes => Case::Sensitive,
            CaseMode::No => Case::Insensitive,
            CaseMode::Auto if self.pattern != self.pattern.to_ascii_lowercase() => Case::Sensitive,
            CaseMode::Auto => Case::Insensitive,
        };
    }
}

impl RegexpQuery {
    pub(crate) fn apply_case(&mut self, mode: CaseMode) {
        self.case = match mode {
            CaseMode::Yes => Case::Sensitive,
            CaseMode::No => Case::Insensitive,
            CaseMode::Auto if self.regexp != self.regexp.to_ascii_lowercase() => Case::Sensitive,
            CaseMode::Auto => Case::Insensitive,
        };
    }
}

impl TextQuery {
    pub(crate) fn apply_case(&mut self, mode: CaseMode) {
        match self {
            TextQuery::Substring(substring) => substring.apply_case(mode),
            TextQuery::Regexp(regexp) => regexp.apply_case(mode),
        }
    }
}

impl Regexp {
    /// Go `query.LowerRegexp`: lowers A-Z in every literal and class rune.
    pub(crate) fn to_ascii_lowercase(&self) -> Regexp {
        let lower = |rune: Rune| match char::from_u32(rune.0) {
            Some(c) if c.is_ascii_uppercase() => Rune(rune.0 + 32),
            _ => rune,
        };
        let node = match &self.node {
            Node::Literal(literal) => {
                Node::Literal(Literal(literal.0.iter().copied().map(lower).collect()))
            }
            Node::CharClass(class) => Node::CharClass(class.to_ascii_lowercase()),
            Node::Capture { index, name, sub } => Node::Capture {
                index: *index,
                name: name.clone(),
                sub: Box::new(sub.to_ascii_lowercase()),
            },
            Node::Star(sub) => Node::Star(Box::new(sub.to_ascii_lowercase())),
            Node::Plus(sub) => Node::Plus(Box::new(sub.to_ascii_lowercase())),
            Node::Quest(sub) => Node::Quest(Box::new(sub.to_ascii_lowercase())),
            Node::Repeat { sub, min, max } => Node::Repeat {
                sub: Box::new(sub.to_ascii_lowercase()),
                min: *min,
                max: *max,
            },
            Node::Concat(subs) => {
                Node::Concat(subs.iter().map(Regexp::to_ascii_lowercase).collect())
            }
            Node::Alternate(subs) => {
                Node::Alternate(subs.iter().map(Regexp::to_ascii_lowercase).collect())
            }
            node => node.clone(),
        };
        Regexp {
            flags: self.flags,
            node,
        }
    }
}

impl Regexp {
    /// The regexp Go parses from "(?i)" followed by this one's text: every literal and class
    /// also matches the case variants of its runes.
    pub(crate) fn case_folded(&self) -> Regexp {
        let (flags, node) = match &self.node {
            Node::Literal(literal) => (
                self.flags | Flags::FOLD_CASE,
                Node::Literal(literal.clone()),
            ),
            Node::CharClass(class) => (self.flags, Node::CharClass(class.case_folded())),
            Node::Capture { index, name, sub } => (
                self.flags,
                Node::Capture {
                    index: *index,
                    name: name.clone(),
                    sub: Box::new(sub.case_folded()),
                },
            ),
            Node::Star(sub) => (self.flags, Node::Star(Box::new(sub.case_folded()))),
            Node::Plus(sub) => (self.flags, Node::Plus(Box::new(sub.case_folded()))),
            Node::Quest(sub) => (self.flags, Node::Quest(Box::new(sub.case_folded()))),
            Node::Repeat { sub, min, max } => (
                self.flags,
                Node::Repeat {
                    sub: Box::new(sub.case_folded()),
                    min: *min,
                    max: *max,
                },
            ),
            Node::Concat(subs) => (
                self.flags,
                Node::Concat(subs.iter().map(Regexp::case_folded).collect()),
            ),
            Node::Alternate(subs) => (
                self.flags,
                Node::Alternate(subs.iter().map(Regexp::case_folded).collect()),
            ),
            node => (self.flags, node.clone()),
        };
        Regexp { flags, node }
    }
}

impl FromStr for CaseMode {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<CaseMode, ParseError> {
        match s {
            "yes" => Ok(CaseMode::Yes),
            "no" => Ok(CaseMode::No),
            "auto" => Ok(CaseMode::Auto),
            _ => Err(ParseError::UnknownCase { arg: s.to_owned() }),
        }
    }
}

impl Display for CaseMode {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CaseMode::Yes => "yes",
            CaseMode::No => "no",
            CaseMode::Auto => "auto",
        })
    }
}
