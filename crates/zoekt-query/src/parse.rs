//! The query parser (Go `query.Parse`).

use std::fmt::{self, Display, Formatter};
use std::str::FromStr;

use zoekt_lang::{Language, LanguageLookup};

use crate::branch::{Branch, BranchMatch};
use crate::case::CaseMode;
use crate::q::{Const, Q};
use crate::regex::{GoRegex, SyntaxError};
use crate::repo::{Meta, RawConfig, Repo};
use crate::result_type::{ResultType, Type, TypeChild};
use crate::text::{Scope, TextQuery};
use crate::token::{Lexed, Token, TokenKind};

#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("missing character after \\")]
    MissingEscapedChar,
    #[error("unterminated quoted string")]
    UnterminatedString,
    #[error("lone backslash at end of query")]
    LoneBackslash,
    #[error("unexpected trailing input {rest:?}")]
    ExtraTokens { rest: String },
    #[error("unknown case argument {arg:?}, expected yes, no or auto")]
    UnknownCase { arg: String },
    #[error("unknown archived argument {arg:?}, expected yes or no")]
    UnknownArchived { arg: String },
    #[error("unknown fork argument {arg:?}, expected yes or no")]
    UnknownFork { arg: String },
    #[error("unknown public argument {arg:?}, expected yes or no")]
    UnknownPublic { arg: String },
    #[error("unknown type argument {arg:?}, expected filematch, filename or repo")]
    UnknownType { arg: String },
    #[error("sym: atom requires an argument")]
    EmptySymbol,
    #[error("missing closing parenthesis, found {found}")]
    MissingCloseParen { found: GotToken },
    #[error("'-' operator requires an argument")]
    NegationWithoutArgument,
    #[error("'-' operator cannot negate {text:?}")]
    NegatedDirective { text: String },
    #[error("invalid meta field syntax {text:?}")]
    InvalidMetaSyntax { text: String },
    #[error("invalid regular expression in meta value")]
    InvalidMetaRegexp(#[source] SyntaxError),
    #[error("OR operator requires an operand")]
    MissingOrOperand,
    #[error(transparent)]
    Regexp(#[from] SyntaxError),
}

/// The token found where a closing parenthesis was expected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GotToken {
    Token(String),
    EndOfInput,
}

/// The result of parsing one expression: a query and the bytes consumed, or nothing (end of
/// input, a closing parenthesis, or a token that starts no expression).
enum ParsedExpr {
    Expr { q: Q, consumed: usize },
    End,
}

impl Display for GotToken {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            GotToken::Token(token) => write!(f, "token {token}"),
            GotToken::EndOfInput => f.write_str("end of input"),
        }
    }
}

/// Go `isSpace`: the separators that end a token.
const SPACES: [char; 4] = [' ', '\t', '\n', '\r'];

impl Q {
    /// Go `parseExpr`: parses a single expression.
    fn parse_expr(input: &str) -> Result<ParsedExpr, ParseError> {
        let mut b = input.trim_start_matches(SPACES);
        let token = match Token::next(b)? {
            Lexed::Token(token) => token,
            Lexed::EndOfInput => return Ok(ParsedExpr::End),
        };
        b = &b[token.input_len..];
        let text = token.text;

        let q = match token.kind {
            TokenKind::Case => Q::Case(text.parse::<CaseMode>()?),
            TokenKind::Repo => Q::Repo(Repo {
                regex: text.parse::<GoRegex>()?,
            }),
            TokenKind::Archived => match text.as_str() {
                "yes" => Q::RawConfig(RawConfig::OnlyArchived),
                "no" => Q::RawConfig(RawConfig::NoArchived),
                _ => return Err(ParseError::UnknownArchived { arg: text }),
            },
            TokenKind::Fork => match text.as_str() {
                "yes" => Q::RawConfig(RawConfig::OnlyForks),
                "no" => Q::RawConfig(RawConfig::NoForks),
                _ => return Err(ParseError::UnknownFork { arg: text }),
            },
            TokenKind::Public => match text.as_str() {
                "yes" => Q::RawConfig(RawConfig::OnlyPublic),
                "no" => Q::RawConfig(RawConfig::OnlyPrivate),
                _ => return Err(ParseError::UnknownPublic { arg: text }),
            },
            TokenKind::Branch => Q::Branch(Branch {
                pattern: text,
                matching: BranchMatch::Substring,
            }),
            TokenKind::Text | TokenKind::Regex => Q::from(TextQuery::parse(&text, Scope::Any)?),
            TokenKind::File => Q::from(TextQuery::parse(&text, Scope::FileName)?),
            TokenKind::Content => Q::from(TextQuery::parse(&text, Scope::Content)?),
            TokenKind::Lang => match Language::resolve(&text) {
                LanguageLookup::Known(language) => Q::Language(language),
                LanguageLookup::Unknown => Q::Const(Const::MatchNothing),
            },
            TokenKind::Sym => {
                if text.is_empty() {
                    return Err(ParseError::EmptySymbol);
                }
                Q::Symbol(TextQuery::parse(&text, Scope::Any)?)
            }
            // The caller consumes the parenthesis; `or` starts no expression here.
            TokenKind::ParenClose | TokenKind::Or => return Ok(ParsedExpr::End),
            TokenKind::ParenOpen => {
                let (list, consumed) = Q::parse_list(b)?;
                b = &b[consumed..];
                let close = match Token::next(b)? {
                    Lexed::Token(close) if close.kind == TokenKind::ParenClose => close,
                    Lexed::Token(other) => {
                        return Err(ParseError::MissingCloseParen {
                            found: GotToken::Token(other.to_string()),
                        });
                    }
                    Lexed::EndOfInput => {
                        return Err(ParseError::MissingCloseParen {
                            found: GotToken::EndOfInput,
                        });
                    }
                };
                b = &b[close.input_len..];
                Q::parse_operators(list)?
            }
            TokenKind::Negate => {
                let ParsedExpr::Expr { q: sub, consumed } = Q::parse_expr(b)? else {
                    return Err(ParseError::NegationWithoutArgument);
                };
                // case: and type: apply to the list they are in, and parse_list takes them out of
                // it; a negated one would stay in the query.
                if matches!(sub, Q::Case(_) | Q::Type(_)) {
                    return Err(ParseError::NegatedDirective {
                        text: b[..consumed].trim().to_owned(),
                    });
                }
                b = &b[consumed..];
                Q::Not(Box::new(sub))
            }
            TokenKind::Type => {
                // Later this is lifted into a root, like case:.
                Q::Type(Type {
                    kind: text.parse::<ResultType>()?,
                    child: TypeChild::Unbound,
                })
            }
            TokenKind::Meta => {
                // Split on ':' to separate field and value.
                let Some((field, value)) = text.split_once(':') else {
                    return Err(ParseError::InvalidMetaSyntax { text });
                };
                let value = value
                    .parse::<GoRegex>()
                    .map_err(ParseError::InvalidMetaRegexp)?;
                Q::Meta(Meta {
                    field: field.to_owned(),
                    value,
                })
            }
        };
        Ok(ParsedExpr::Expr {
            q,
            consumed: input.len() - b.len(),
        })
    }

    /// Go `parseExprList`: parses a list of expressions, applies its `case:` and `type:`
    /// directives, and returns the list with the number of bytes consumed.
    fn parse_list(input: &str) -> Result<(Vec<Q>, usize), ParseError> {
        let mut b = input;
        let mut list = Vec::new();
        while !b.is_empty() {
            b = b.trim_start_matches(SPACES);
            match Token::next(b) {
                Ok(Lexed::Token(token)) if token.kind == TokenKind::ParenClose => break,
                Ok(Lexed::Token(token)) if token.kind == TokenKind::Or => {
                    list.push(Q::OrOperator);
                    b = &b[token.input_len..];
                    continue;
                }
                _ => {}
            }
            match Q::parse_expr(b)? {
                // End of input or a ')'.
                ParsedExpr::End => break,
                ParsedExpr::Expr { q, consumed } => {
                    list.push(q);
                    b = &b[consumed..];
                }
            }
        }

        let mut case_mode = CaseMode::Auto;
        let mut case_scoped = false;
        let mut result_type: Option<ResultType> = None;
        let mut rest = Vec::with_capacity(list.len());
        for q in list {
            match q {
                Q::Case(mode) => {
                    case_mode = mode;
                    case_scoped = true;
                }
                Q::Type(Type { kind, .. }) => {
                    result_type = Some(result_type.map_or(kind, |current| current.min(kind)));
                }
                q => rest.push(q),
            }
        }
        let mut list: Vec<Q> = rest
            .into_iter()
            .map(|q| {
                q.map(&mut |q| match q {
                    Q::Substring(mut substring) => {
                        substring.apply_case(case_mode);
                        Q::Substring(substring)
                    }
                    Q::Regexp(mut regexp) => {
                        regexp.apply_case(case_mode);
                        Q::Regexp(regexp)
                    }
                    Q::Symbol(mut text) => {
                        text.apply_case(case_mode);
                        Q::Symbol(text)
                    }
                    q => q,
                })
            })
            .collect();
        if let Some(kind) = result_type {
            let child = Q::parse_operators(list)?;
            list = vec![Q::Type(Type {
                kind,
                child: TypeChild::Bound(Box::new(child)),
            })];
        }
        if case_scoped {
            list = list
                .into_iter()
                .map(|q| match q {
                    Q::OrOperator => Q::OrOperator,
                    q => Q::CaseScope(Box::new(q)),
                })
                .collect();
        }
        Ok((list, input.len() - b.len()))
    }

    /// Go `parseOperators`: interprets the `or` operators in a list as (or (and ...) ...).
    fn parse_operators(list: Vec<Q>) -> Result<Q, ParseError> {
        let mut top = Vec::new();
        let mut current = Vec::new();
        let mut seen_or = false;
        for q in list {
            match q {
                Q::OrOperator => {
                    seen_or = true;
                    if current.is_empty() {
                        return Err(ParseError::MissingOrOperand);
                    }
                    top.push(Q::And(std::mem::take(&mut current)));
                }
                q => current.push(q),
            }
        }
        if seen_or && current.is_empty() {
            return Err(ParseError::MissingOrOperand);
        }
        top.push(Q::And(current));
        Ok(Q::Or(top))
    }

    /// Go `stripCaseScopes`: unwraps every parse-time case scope.
    fn strip_case_scopes(self) -> Q {
        match self {
            Q::And(children) => Q::And(children.into_iter().map(Q::strip_case_scopes).collect()),
            Q::Or(children) => Q::Or(children.into_iter().map(Q::strip_case_scopes).collect()),
            Q::Not(child) => Q::Not(Box::new(child.strip_case_scopes())),
            Q::Type(Type {
                kind,
                child: TypeChild::Bound(child),
            }) => Q::Type(Type {
                kind,
                child: TypeChild::Bound(Box::new(child.strip_case_scopes())),
            }),
            Q::CaseScope(child) => child.strip_case_scopes(),
            q => q,
        }
    }
}

impl FromStr for Q {
    type Err = ParseError;

    /// Go `query.Parse`: parses and simplifies a query.
    fn from_str(s: &str) -> Result<Q, ParseError> {
        let (list, consumed) = Q::parse_list(s)?;
        if consumed != s.len() {
            return Err(ParseError::ExtraTokens {
                rest: s[consumed..].to_owned(),
            });
        }
        Ok(Q::parse_operators(list)?.strip_case_scopes().simplify())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regex::ErrorCode;

    fn parsed(query: &str) -> String {
        match query.parse::<Q>() {
            Ok(q) => q.to_string(),
            Err(err) => panic!("{query:?} failed: {err}"),
        }
    }

    fn error(query: &str) -> ParseError {
        match query.parse::<Q>() {
            Ok(q) => panic!("{query:?} parsed as {q}"),
            Err(err) => err,
        }
    }

    #[test]
    fn parses_word_as_case_insensitive_substring() {
        assert_eq!(parsed("foo"), r#"substr:"foo""#);
    }

    #[test]
    fn parses_space_separated_words_as_and() {
        assert_eq!(parsed("foo bar"), r#"(and substr:"foo" substr:"bar")"#);
        assert_eq!(parsed("foo\tbar"), r#"(and substr:"foo" substr:"bar")"#);
    }

    #[test]
    fn parses_quoted_phrase_as_substring() {
        assert_eq!(parsed(r#""foo bar""#), r#"substr:"foo bar""#);
    }

    #[test]
    fn parses_escaped_space_as_part_of_substring() {
        assert_eq!(parsed(r"foo\ bar"), r#"substr:"foo bar""#);
    }

    #[test]
    fn parses_or_operator() {
        assert_eq!(parsed("foo or bar"), r#"(or substr:"foo" substr:"bar")"#);
    }

    #[test]
    fn and_binds_tighter_than_or() {
        assert_eq!(
            parsed("a b or c d"),
            r#"(or (and substr:"a" substr:"b") (and substr:"c" substr:"d"))"#
        );
    }

    #[test]
    fn parses_parenthesized_groups() {
        assert_eq!(
            parsed("(foo or bar) baz"),
            r#"(and (or substr:"foo" substr:"bar") substr:"baz")"#
        );
        assert_eq!(parsed("(x)"), r#"substr:"x""#);
        assert_eq!(parsed("(f:x y)"), r#"(and file_substr:"x" substr:"y")"#);
    }

    #[test]
    fn parses_negation() {
        assert_eq!(parsed("-foo"), r#"(not substr:"foo")"#);
        assert_eq!(
            parsed("foo -bar"),
            r#"(and substr:"foo" (not substr:"bar"))"#
        );
        assert_eq!(
            parsed("-(foo bar)"),
            r#"(not (and substr:"foo" substr:"bar"))"#
        );
    }

    #[test]
    fn empty_query_matches_everything() {
        assert_eq!(parsed(""), "TRUE");
        assert_eq!(parsed("  \t "), "TRUE");
    }

    #[test]
    fn uppercase_makes_atom_case_sensitive_by_default() {
        assert_eq!(parsed("Foo"), r#"case_substr:"Foo""#);
        assert_eq!(parsed("sym:Foo"), r#"sym:case_substr:"Foo""#);
    }

    #[test]
    fn case_directive_applies_to_its_list() {
        assert_eq!(parsed("case:yes foo"), r#"case_substr:"foo""#);
        assert_eq!(parsed("case:no Foo"), r#"substr:"Foo""#);
        assert_eq!(parsed("case:auto Foo"), r#"case_substr:"Foo""#);
        assert_eq!(
            parsed("case:yes (Foo or Bar)"),
            r#"(or case_substr:"Foo" case_substr:"Bar")"#
        );
    }

    #[test]
    fn case_directive_inside_group_does_not_leak_out() {
        assert_eq!(
            parsed("(case:yes Foo) bar"),
            r#"(and case_substr:"Foo" substr:"bar")"#
        );
        assert_eq!(parsed("-(case:yes x)"), r#"(not case_substr:"x")"#);
    }

    #[test]
    fn outer_case_directive_does_not_override_inner_one() {
        assert_eq!(
            parsed("case:no Bar (case:yes foo)"),
            r#"(and substr:"Bar" case_substr:"foo")"#
        );
    }

    #[test]
    fn parses_file_and_content_scopes() {
        assert_eq!(parsed("f:foo"), r#"file_substr:"foo""#);
        assert_eq!(parsed("file:foo"), r#"file_substr:"foo""#);
        assert_eq!(parsed("c:bar"), r#"content_substr:"bar""#);
        assert_eq!(parsed("content:bar"), r#"content_substr:"bar""#);
    }

    #[test]
    fn parses_regex_atoms() {
        assert_eq!(parsed("regex:foo"), r#"substr:"foo""#);
        assert_eq!(parsed("(foo)bar"), r#"substr:"foobar""#);
        assert_eq!(parsed("a|b"), r#"regex:"[ab]""#);
        assert_eq!(parsed("x{2,3}"), r#"regex:"x{2,3}""#);
        assert_eq!(parsed("c:a+"), r#"regex:"a+""#);
        assert_eq!(parsed("f:a+"), r#"file_regex:"a+""#);
    }

    #[test]
    fn empty_text_atoms_match_everything() {
        assert_eq!(parsed("regex:"), "TRUE");
        assert_eq!(parsed("f:"), "TRUE");
        assert_eq!(parsed("b:"), "TRUE");
    }

    #[test]
    fn parses_repo_and_branch_filters() {
        assert_eq!(parsed("r:zoekt"), "repo:zoekt");
        assert_eq!(parsed(r"repo:^github\.com/"), r"repo:^github\.com/");
        assert_eq!(parsed("b:main"), r#"branch:"main""#);
        assert_eq!(parsed("branch:main"), r#"branch:"main""#);
        assert_eq!(parsed("repo:a repo:b"), "(and repo:a repo:b)");
    }

    #[test]
    fn rejects_invalid_repo_regex() {
        assert!(
            matches!(error("repo:("), ParseError::Regexp(ref e) if e.code() == ErrorCode::MissingParen)
        );
    }

    #[test]
    fn parses_language_filter() {
        assert_eq!(parsed("lang:go"), "lang:Go");
    }

    #[test]
    fn unknown_language_matches_nothing() {
        assert_eq!(parsed("lang:nosuchlang"), "FALSE");
        assert_eq!(parsed("foo lang:nosuchlang"), "FALSE");
    }

    #[test]
    fn parses_symbol_atom() {
        assert_eq!(parsed("sym:foo"), r#"sym:substr:"foo""#);
    }

    #[test]
    fn rejects_empty_symbol() {
        assert!(matches!(error("sym:"), ParseError::EmptySymbol));
    }

    #[test]
    fn parses_raw_config_flags() {
        assert_eq!(parsed("archived:yes"), "rawConfig:RcOnlyArchived");
        assert_eq!(parsed("archived:no"), "rawConfig:RcNoArchived");
        assert_eq!(parsed("fork:yes"), "rawConfig:RcOnlyForks");
        assert_eq!(parsed("fork:no"), "rawConfig:RcNoForks");
        assert_eq!(parsed("public:yes"), "rawConfig:RcOnlyPublic");
        assert_eq!(parsed("public:no"), "rawConfig:RcOnlyPrivate");
    }

    #[test]
    fn rejects_unknown_raw_config_arguments() {
        assert!(
            matches!(error("archived:maybe"), ParseError::UnknownArchived { ref arg } if arg == "maybe")
        );
        assert!(matches!(error("fork:x"), ParseError::UnknownFork { ref arg } if arg == "x"));
        assert!(
            matches!(error("public:"), ParseError::UnknownPublic { ref arg } if arg.is_empty())
        );
    }

    #[test]
    fn rejects_unknown_case_argument() {
        assert!(matches!(error("case:x foo"), ParseError::UnknownCase { ref arg } if arg == "x"));
    }

    #[test]
    fn type_directive_wraps_its_list() {
        assert_eq!(parsed("type:repo foo"), r#"(type:repo substr:"foo")"#);
        assert_eq!(parsed("type:file foo"), r#"(type:filename substr:"foo")"#);
        assert_eq!(
            parsed("t:filematch foo"),
            r#"(type:filematch substr:"foo")"#
        );
        assert_eq!(
            parsed("(type:repo foo) bar"),
            r#"(and (type:repo substr:"foo") substr:"bar")"#
        );
    }

    #[test]
    fn multiple_type_directives_pick_the_smallest_type() {
        assert_eq!(
            parsed("type:repo type:file foo"),
            r#"(type:filename substr:"foo")"#
        );
    }

    #[test]
    fn type_directive_over_constant_list_folds_to_constant() {
        assert_eq!(parsed("type:repo"), "TRUE");
    }

    #[test]
    fn rejects_unknown_type() {
        assert!(
            matches!(error("type:bogus foo"), ParseError::UnknownType { ref arg } if arg == "bogus")
        );
    }

    #[test]
    fn parses_meta_filter() {
        assert_eq!(parsed("meta.owner:alice"), "meta.owner:alice");
        assert_eq!(parsed("meta.k:a:b"), "meta.k:a:b");
    }

    #[test]
    fn rejects_meta_without_value() {
        assert!(
            matches!(error("meta.owner"), ParseError::InvalidMetaSyntax { ref text } if text == "owner")
        );
    }

    #[test]
    fn rejects_meta_with_invalid_regex() {
        let err = error("meta.x:(");
        assert!(
            matches!(err, ParseError::InvalidMetaRegexp(ref e) if e.code() == ErrorCode::MissingParen)
        );
        assert_eq!(err.to_string(), "invalid regular expression in meta value");
    }

    #[test]
    fn rejects_dangling_or() {
        for query in ["or", "foo or", "or foo", "foo or or bar", "(foo or) bar"] {
            assert!(
                matches!(error(query), ParseError::MissingOrOperand),
                "{query}"
            );
        }
    }

    #[test]
    fn rejects_negation_without_argument() {
        assert!(matches!(error("-"), ParseError::NegationWithoutArgument));
        assert!(matches!(
            error("foo -"),
            ParseError::NegationWithoutArgument
        ));
    }

    #[test]
    fn rejects_negated_directives() {
        assert!(
            matches!(error("-case:yes"), ParseError::NegatedDirective { ref text } if text == "case:yes")
        );
        assert!(
            matches!(error("-type:repo foo"), ParseError::NegatedDirective { ref text } if text == "type:repo")
        );
    }

    #[test]
    fn rejects_unclosed_group() {
        let err = error("(foo bar");
        assert!(matches!(
            err,
            ParseError::MissingCloseParen {
                found: GotToken::EndOfInput
            }
        ));
        assert_eq!(
            err.to_string(),
            "missing closing parenthesis, found end of input"
        );
    }

    #[test]
    fn rejects_trailing_close_paren() {
        let err = error("foo)");
        assert!(matches!(err, ParseError::ExtraTokens { ref rest } if rest == ")"));
        assert_eq!(err.to_string(), r#"unexpected trailing input ")""#);
    }

    #[test]
    fn rejects_empty_quoted_string_as_trailing_input() {
        assert!(matches!(error(r#""""#), ParseError::ExtraTokens { ref rest } if rest == r#""""#));
    }

    #[test]
    fn rejects_invalid_regex_atom() {
        let err = error("foo(");
        assert!(matches!(err, ParseError::Regexp(ref e) if e.code() == ErrorCode::MissingParen));
        assert_eq!(err.to_string(), r#"invalid regular expression "foo(""#);
        assert!(
            matches!(error("*"), ParseError::Regexp(ref e) if e.code() == ErrorCode::MissingRepeatArgument)
        );
    }

    #[test]
    fn unbalanced_paren_inside_word_is_regex_error() {
        assert!(
            matches!(error("x(y z)"), ParseError::Regexp(ref e) if e.code() == ErrorCode::MissingParen)
        );
    }

    #[test]
    fn propagates_tokenizer_errors() {
        assert!(matches!(error("foo \\"), ParseError::LoneBackslash));
        assert!(matches!(error(r#""abc"#), ParseError::UnterminatedString));
        assert!(matches!(error(r#""a\"#), ParseError::MissingEscapedChar));
    }

    #[test]
    fn displays_got_token() {
        assert_eq!(GotToken::Token("x".to_owned()).to_string(), "token x");
        assert_eq!(GotToken::EndOfInput.to_string(), "end of input");
    }

    #[test]
    fn parse_operators_without_or_wraps_single_and() {
        let q = Q::parse_operators(vec![Q::Const(Const::MatchAll)]).unwrap();
        assert_eq!(q.to_string(), "(or (and TRUE))");
    }

    #[test]
    fn parse_list_reports_bytes_consumed_up_to_close_paren() {
        let (list, consumed) = Q::parse_list("a b) c").unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(consumed, 3);
    }

    #[test]
    fn strip_case_scopes_unwraps_nested_scopes() {
        let q = Q::Not(Box::new(Q::CaseScope(Box::new(Q::CaseScope(Box::new(
            Q::Const(Const::MatchAll),
        ))))));
        assert!(
            matches!(q.strip_case_scopes(), Q::Not(child) if matches!(*child, Q::Const(Const::MatchAll)))
        );
    }
}
