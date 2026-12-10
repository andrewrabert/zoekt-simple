//! Text atoms: substrings and regular expressions (Go `query.Substring` and `query.Regexp`).

use std::fmt::{self, Display, Formatter};

use regex_syntax::hir::HirKind;

use crate::quote::GoQuoted;
use crate::regex::{Flags, Literal, Node, Regexp, SyntaxError};

/// Go `CaseSensitive`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    Sensitive,
    Insensitive,
}

/// Where a text atom matches (Go `FileName` / `Content`; both or neither is `Any`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Any,
    FileName,
    Content,
}

/// The most basic query: a substring.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Substring {
    pub pattern: String,
    pub case: Case,
    pub scope: Scope,
}

/// A regular expression query (Go `query.Regexp`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegexpQuery {
    pub regexp: Regexp,
    pub case: Case,
    pub scope: Scope,
}

/// A text atom: the operand of `sym:`, and what text tokens parse to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextQuery {
    Substring(Substring),
    Regexp(RegexpQuery),
}

impl TextQuery {
    /// Go `query.RegexpQuery`: parses an atom into a regular expression, or a substring when it is
    /// a plain literal. A case-folded literal such as (?i)foo stays a regexp.
    ///
    /// Go strips capturing groups first (`OptimizeRegexp`) so that (foo)bar is the literal
    /// foobar. Lowering to `Hir` does the same: captures are dropped and adjacent literals merge.
    pub(crate) fn parse(text: &str, scope: Scope) -> Result<TextQuery, SyntaxError> {
        let flags = Flags::CLASS_NL | Flags::PERL_X | Flags::UNICODE_GROUPS;
        let regexp = Regexp::parse(text, flags)?;
        Ok(match regexp.to_hir().kind() {
            HirKind::Literal(literal) => TextQuery::Substring(Substring {
                pattern: String::from_utf8_lossy(&literal.0).into_owned(),
                case: Case::Insensitive,
                scope,
            }),
            _ => TextQuery::Regexp(RegexpQuery {
                regexp,
                case: Case::Insensitive,
                scope,
            }),
        })
    }
}

impl From<&Substring> for RegexpQuery {
    /// The substring as a literal regexp without flags (Go's matchtree short-substring path).
    fn from(substring: &Substring) -> RegexpQuery {
        RegexpQuery {
            regexp: Regexp {
                flags: Flags::default(),
                node: Node::Literal(Literal::from(substring.pattern.as_str())),
            },
            case: substring.case,
            scope: substring.scope,
        }
    }
}

impl Display for Substring {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        if self.case == Case::Sensitive {
            f.write_str("case_")?;
        }
        match self.scope {
            Scope::FileName => f.write_str("file_")?,
            Scope::Content => f.write_str("content_")?,
            Scope::Any => {}
        }
        write!(f, "substr:{}", GoQuoted(&self.pattern))
    }
}

impl Display for RegexpQuery {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        if self.case == Case::Sensitive {
            f.write_str("case_")?;
        }
        // Go prefixes only file-scoped regexps.
        if self.scope == Scope::FileName {
            f.write_str("file_")?;
        }
        let pattern = self.regexp.to_hir().to_string();
        write!(f, "regex:{}", GoQuoted(&pattern))
    }
}

impl Display for TextQuery {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            TextQuery::Substring(substring) => substring.fmt(f),
            TextQuery::Regexp(regexp) => regexp.fmt(f),
        }
    }
}
