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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regex::ErrorCode;

    #[test]
    fn parses_plain_literal_as_insensitive_substring() {
        assert_eq!(
            TextQuery::parse("foo", Scope::Any).unwrap(),
            TextQuery::Substring(Substring {
                pattern: "foo".to_owned(),
                case: Case::Insensitive,
                scope: Scope::Any,
            })
        );
    }

    #[test]
    fn strips_capture_groups_from_literals() {
        assert_eq!(
            TextQuery::parse("(foo)bar", Scope::FileName).unwrap(),
            TextQuery::Substring(Substring {
                pattern: "foobar".to_owned(),
                case: Case::Insensitive,
                scope: Scope::FileName,
            })
        );
    }

    #[test]
    fn unescapes_escaped_metacharacters_into_substring() {
        assert_eq!(
            TextQuery::parse(r"a\.b", Scope::Content).unwrap(),
            TextQuery::Substring(Substring {
                pattern: "a.b".to_owned(),
                case: Case::Insensitive,
                scope: Scope::Content,
            })
        );
    }

    #[test]
    fn keeps_metacharacters_as_regexp() {
        let TextQuery::Regexp(regexp) = TextQuery::parse("a.b", Scope::Content).unwrap() else {
            panic!("a.b should be a regexp");
        };
        assert_eq!(regexp.case, Case::Insensitive);
        assert_eq!(regexp.scope, Scope::Content);
        assert!(matches!(regexp.regexp.node, Node::Concat(_)));
    }

    #[test]
    fn keeps_case_folded_literal_as_regexp() {
        assert!(matches!(
            TextQuery::parse("(?i)foo", Scope::Any).unwrap(),
            TextQuery::Regexp(_)
        ));
    }

    #[test]
    fn rejects_invalid_regexp() {
        let err = TextQuery::parse("foo(", Scope::Any).unwrap_err();
        assert_eq!(err.code(), ErrorCode::MissingParen);
    }

    #[test]
    fn displays_substring_prefixes_for_case_and_scope() {
        let mut substring = Substring {
            pattern: "x".to_owned(),
            case: Case::Insensitive,
            scope: Scope::Any,
        };
        assert_eq!(substring.to_string(), r#"substr:"x""#);
        substring.scope = Scope::FileName;
        assert_eq!(substring.to_string(), r#"file_substr:"x""#);
        substring.scope = Scope::Content;
        substring.case = Case::Sensitive;
        assert_eq!(substring.to_string(), r#"case_content_substr:"x""#);
    }

    #[test]
    fn displays_regexp_with_file_prefix_but_no_content_prefix() {
        let TextQuery::Regexp(mut regexp) = TextQuery::parse("a+", Scope::Content).unwrap() else {
            panic!("a+ should be a regexp");
        };
        assert_eq!(regexp.to_string(), r#"regex:"a+""#);
        regexp.scope = Scope::FileName;
        regexp.case = Case::Sensitive;
        assert_eq!(regexp.to_string(), r#"case_file_regex:"a+""#);
    }

    #[test]
    fn displays_text_query_as_its_atom() {
        assert_eq!(
            TextQuery::parse("foo", Scope::Any).unwrap().to_string(),
            r#"substr:"foo""#
        );
        assert_eq!(
            TextQuery::parse("x*", Scope::Any).unwrap().to_string(),
            r#"regex:"x*""#
        );
    }

    #[test]
    fn converts_substring_into_flagless_literal_regexp() {
        let substring = Substring {
            pattern: "a.b".to_owned(),
            case: Case::Sensitive,
            scope: Scope::FileName,
        };
        let regexp = RegexpQuery::from(&substring);
        assert_eq!(regexp.case, Case::Sensitive);
        assert_eq!(regexp.scope, Scope::FileName);
        assert_eq!(regexp.regexp.flags, Flags::default());
        assert!(
            matches!(regexp.regexp.node, Node::Literal(ref literal) if *literal == Literal::from("a.b"))
        );
        assert_eq!(regexp.to_string(), r#"case_file_regex:"(?:a\\.b)""#);
    }
}
