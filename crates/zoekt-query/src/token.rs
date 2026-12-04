//! The query tokenizer (Go `nextToken`).

use std::fmt::{self, Display, Formatter};

use crate::parse::ParseError;
use crate::quote::GoQuoted;

/// Go's token types (`tokText` ...).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TokenKind {
    Text,
    File,
    Repo,
    Case,
    Branch,
    ParenOpen,
    ParenClose,
    Negate,
    Regex,
    Or,
    Content,
    Lang,
    Sym,
    Type,
    Archived,
    Public,
    Fork,
    Meta,
}

/// One token: its kind, its text (with the field prefix, quotes and string escapes removed), and
/// the length of the input it consumed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Token {
    pub(crate) kind: TokenKind,
    pub(crate) text: String,
    pub(crate) input_len: usize,
}

/// Whether input starts with query syntax (Go `startsQuerySyntax`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeadingSyntax {
    Query,
    Text,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Lexed {
    Token(Token),
    EndOfInput,
}

/// Go `prefixes`: field prefixes and the token kind they introduce.
const PREFIXES: &[(&str, TokenKind)] = &[
    ("archived:", TokenKind::Archived),
    ("b:", TokenKind::Branch),
    ("branch:", TokenKind::Branch),
    ("c:", TokenKind::Content),
    ("case:", TokenKind::Case),
    ("content:", TokenKind::Content),
    ("f:", TokenKind::File),
    ("file:", TokenKind::File),
    ("fork:", TokenKind::Fork),
    ("public:", TokenKind::Public),
    ("r:", TokenKind::Repo),
    ("regex:", TokenKind::Regex),
    ("repo:", TokenKind::Repo),
    ("lang:", TokenKind::Lang),
    ("sym:", TokenKind::Sym),
    ("t:", TokenKind::Type),
    ("type:", TokenKind::Type),
    ("meta.", TokenKind::Meta),
];

impl Token {
    /// Go `nextToken`: the next token at the start of `input`.
    pub(crate) fn next(input: &str) -> Result<Lexed, ParseError> {
        if input.is_empty() {
            return Ok(Lexed::EndOfInput);
        }
        if input.starts_with('-') {
            return Ok(Lexed::Token(Token {
                kind: TokenKind::Negate,
                text: "-".to_owned(),
                input_len: 1,
            }));
        }
        if input.starts_with('(') && Token::leading_syntax(&input[1..]) == LeadingSyntax::Query {
            return Ok(Lexed::Token(Token {
                kind: TokenKind::ParenOpen,
                text: "(".to_owned(),
                input_len: 1,
            }));
        }

        let mut left = input;
        let mut paren_count = 0usize;
        let mut text = String::new();
        let mut found_space = false;
        while let Some(c) = left.chars().next() {
            match c {
                '(' => {
                    paren_count += 1;
                    text.push(c);
                    left = &left[1..];
                }
                ')' => {
                    if paren_count == 0 {
                        if text.is_empty() {
                            text.push(')');
                            left = &left[1..];
                        }
                        break;
                    }
                    text.push(c);
                    left = &left[1..];
                    paren_count -= 1;
                }
                '"' => {
                    let (literal, consumed) = Token::string_literal(left)?;
                    text.push_str(&literal);
                    left = &left[consumed..];
                }
                '\\' => {
                    left = &left[1..];
                    let Some(escaped) = left.chars().next() else {
                        return Err(ParseError::LoneBackslash);
                    };
                    text.push('\\');
                    text.push(escaped);
                    left = &left[escaped.len_utf8()..];
                }
                ' ' | '\n' | '\t' | '\r' => {
                    if paren_count > 0 {
                        found_space = true;
                    }
                    break;
                }
                _ => {
                    text.push(c);
                    left = &left[c.len_utf8()..];
                }
            }
        }

        if text.is_empty() {
            return Ok(Lexed::EndOfInput);
        }

        let mut token = if found_space && text.starts_with('(') {
            Token {
                kind: TokenKind::Text,
                text: "(".to_owned(),
                input_len: 1,
            }
        } else {
            Token {
                kind: TokenKind::Text,
                text,
                input_len: input.len() - left.len(),
            }
        };
        token.classify(&input[..token.input_len]);
        Ok(Lexed::Token(token))
    }

    /// Go `setType`: interprets the consumed `input`, e.g. to tell `)` the text from `)` the
    /// closing parenthesis, and strips a field prefix from the text.
    fn classify(&mut self, input: &str) {
        if self.text == "(" {
            self.kind = TokenKind::ParenOpen;
        }
        if self.text == ")" {
            self.kind = TokenKind::ParenClose;
        }
        if self.text == "or" && input == "or" {
            self.kind = TokenKind::Or;
        }
        if let Some(&(prefix, kind)) = PREFIXES
            .iter()
            .find(|(prefix, _)| input.starts_with(*prefix))
        {
            self.text.replace_range(..prefix.len(), "");
            self.kind = kind;
        }
    }

    /// Go `startsQuerySyntax`: after leading `(` and `-`, does the input start with a field prefix?
    fn leading_syntax(input: &str) -> LeadingSyntax {
        let input = input.trim_start_matches(['(', '-']);
        if PREFIXES
            .iter()
            .any(|(prefix, _)| input.starts_with(*prefix))
        {
            LeadingSyntax::Query
        } else {
            LeadingSyntax::Text
        }
    }

    /// Go `parseStringLiteral`: the contents of the quoted string starting `input` (after
    /// `\\` escapes) and the number of bytes consumed, both quotes included.
    fn string_literal(input: &str) -> Result<(String, usize), ParseError> {
        let mut left = &input[1..];
        let mut literal = String::new();
        while let Some(c) = left.chars().next() {
            left = &left[c.len_utf8()..];
            match c {
                '"' => return Ok((literal, input.len() - left.len())),
                '\\' => {
                    let Some(escaped) = left.chars().next() else {
                        return Err(ParseError::MissingEscapedChar);
                    };
                    left = &left[escaped.len_utf8()..];
                    literal.push(escaped);
                }
                c => literal.push(c),
            }
        }
        Err(ParseError::UnterminatedString)
    }
}

impl Display for TokenKind {
    /// Go `tokNames`; Content has no name there.
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            TokenKind::Text => "Text",
            TokenKind::File => "File",
            TokenKind::Repo => "Repo",
            TokenKind::Case => "Case",
            TokenKind::Branch => "Branch",
            TokenKind::ParenOpen => "ParenOpen",
            TokenKind::ParenClose => "ParenClose",
            TokenKind::Negate => "Negate",
            TokenKind::Regex => "Regex",
            TokenKind::Or => "Or",
            TokenKind::Content => "",
            TokenKind::Lang => "Language",
            TokenKind::Sym => "Symbol",
            TokenKind::Type => "Type",
            TokenKind::Archived => "Archived",
            TokenKind::Public => "Public",
            TokenKind::Fork => "Fork",
            TokenKind::Meta => "Meta",
        })
    }
}

impl Display for Token {
    /// Go `token.String()`: `Kind:"text"`.
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.kind, GoQuoted(&self.text))
    }
}
