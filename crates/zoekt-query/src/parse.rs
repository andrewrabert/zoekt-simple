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
