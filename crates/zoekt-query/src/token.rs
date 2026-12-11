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

#[cfg(test)]
mod tests {
    use super::*;

    fn token(input: &str) -> Token {
        match Token::next(input).unwrap() {
            Lexed::Token(token) => token,
            Lexed::EndOfInput => panic!("no token in {input:?}"),
        }
    }

    fn expect(kind: TokenKind, text: &str, input_len: usize) -> Token {
        Token {
            kind,
            text: text.to_owned(),
            input_len,
        }
    }

    #[test]
    fn empty_input_is_end_of_input() {
        assert_eq!(Token::next("").unwrap(), Lexed::EndOfInput);
    }

    #[test]
    fn leading_space_yields_end_of_input() {
        // The caller trims separators; a token never starts with one.
        assert_eq!(Token::next(" foo").unwrap(), Lexed::EndOfInput);
    }

    #[test]
    fn text_token_ends_at_whitespace() {
        assert_eq!(token("foo bar"), expect(TokenKind::Text, "foo", 3));
        assert_eq!(token("foo\tbar"), expect(TokenKind::Text, "foo", 3));
        assert_eq!(token("foo\nbar"), expect(TokenKind::Text, "foo", 3));
    }

    #[test]
    fn dash_is_negation() {
        assert_eq!(token("-foo"), expect(TokenKind::Negate, "-", 1));
    }

    #[test]
    fn paren_before_query_syntax_is_paren_open() {
        assert_eq!(token("(file:x)"), expect(TokenKind::ParenOpen, "(", 1));
        assert_eq!(token("(-repo:x)"), expect(TokenKind::ParenOpen, "(", 1));
    }

    #[test]
    fn balanced_parens_without_space_stay_in_text() {
        assert_eq!(
            token("(foo)bar baz"),
            expect(TokenKind::Text, "(foo)bar", 8)
        );
    }

    #[test]
    fn paren_group_with_space_opens_a_group() {
        assert_eq!(token("(foo bar)"), expect(TokenKind::ParenOpen, "(", 1));
    }

    #[test]
    fn unbalanced_close_paren_ends_text() {
        assert_eq!(token("foo)"), expect(TokenKind::Text, "foo", 3));
        assert_eq!(token(")foo"), expect(TokenKind::ParenClose, ")", 1));
    }

    #[test]
    fn bare_or_is_operator_but_quoted_or_is_text() {
        assert_eq!(token("or foo"), expect(TokenKind::Or, "or", 2));
        assert_eq!(token("\"or\""), expect(TokenKind::Text, "or", 4));
        assert_eq!(token("order"), expect(TokenKind::Text, "order", 5));
    }

    #[test]
    fn quoted_string_keeps_spaces_and_unescapes() {
        assert_eq!(token(r#""a b" c"#), expect(TokenKind::Text, "a b", 5));
        assert_eq!(token(r#""a\"b""#), expect(TokenKind::Text, "a\"b", 6));
        assert_eq!(token(r#""a\\b""#), expect(TokenKind::Text, "a\\b", 6));
    }

    #[test]
    fn quoted_value_after_prefix_is_unquoted() {
        assert_eq!(token(r#"f:"a b""#), expect(TokenKind::File, "a b", 7));
    }

    #[test]
    fn backslash_escape_keeps_backslash_and_joins_space() {
        assert_eq!(token(r"foo\ bar"), expect(TokenKind::Text, r"foo\ bar", 8));
    }

    #[test]
    fn trailing_backslash_is_error() {
        assert!(matches!(
            Token::next(r"foo\"),
            Err(ParseError::LoneBackslash)
        ));
    }

    #[test]
    fn unterminated_string_is_error() {
        assert!(matches!(
            Token::next(r#""abc"#),
            Err(ParseError::UnterminatedString)
        ));
    }

    #[test]
    fn backslash_at_end_of_string_is_error() {
        assert!(matches!(
            Token::next(r#""abc\"#),
            Err(ParseError::MissingEscapedChar)
        ));
    }

    #[test]
    fn strips_every_field_prefix() {
        let cases = [
            ("archived:yes", TokenKind::Archived, "yes"),
            ("b:main", TokenKind::Branch, "main"),
            ("branch:main", TokenKind::Branch, "main"),
            ("c:x", TokenKind::Content, "x"),
            ("case:no", TokenKind::Case, "no"),
            ("content:x", TokenKind::Content, "x"),
            ("f:x", TokenKind::File, "x"),
            ("file:x", TokenKind::File, "x"),
            ("fork:no", TokenKind::Fork, "no"),
            ("public:yes", TokenKind::Public, "yes"),
            ("r:x", TokenKind::Repo, "x"),
            ("regex:x", TokenKind::Regex, "x"),
            ("repo:x", TokenKind::Repo, "x"),
            ("lang:go", TokenKind::Lang, "go"),
            ("sym:x", TokenKind::Sym, "x"),
            ("t:repo", TokenKind::Type, "repo"),
            ("type:repo", TokenKind::Type, "repo"),
            ("meta.k:v", TokenKind::Meta, "k:v"),
        ];
        for (input, kind, text) in cases {
            assert_eq!(token(input), expect(kind, text, input.len()), "{input}");
        }
    }

    #[test]
    fn unknown_prefix_is_plain_text() {
        assert_eq!(token("foo:bar"), expect(TokenKind::Text, "foo:bar", 7));
    }

    #[test]
    fn multibyte_text_counts_bytes() {
        assert_eq!(token("héllo wörld"), expect(TokenKind::Text, "héllo", 6));
    }

    #[test]
    fn leading_syntax_skips_parens_and_dashes() {
        assert_eq!(Token::leading_syntax("((-f:x"), LeadingSyntax::Query);
        assert_eq!(Token::leading_syntax("foo"), LeadingSyntax::Text);
        assert_eq!(Token::leading_syntax(""), LeadingSyntax::Text);
    }

    #[test]
    fn string_literal_reports_bytes_consumed_with_quotes() {
        assert_eq!(
            Token::string_literal(r#""ab" rest"#).unwrap(),
            ("ab".to_owned(), 4)
        );
        assert_eq!(Token::string_literal(r#""""#).unwrap(), (String::new(), 2));
    }

    #[test]
    fn displays_token_as_kind_and_quoted_text() {
        assert_eq!(
            expect(TokenKind::File, "a\"b", 0).to_string(),
            r#"File:"a\"b""#
        );
        assert_eq!(
            expect(TokenKind::Lang, "go", 0).to_string(),
            r#"Language:"go""#
        );
        assert_eq!(expect(TokenKind::Content, "x", 0).to_string(), r#":"x""#);
    }

    #[test]
    fn displays_every_token_kind_name() {
        let names = [
            (TokenKind::Text, "Text"),
            (TokenKind::File, "File"),
            (TokenKind::Repo, "Repo"),
            (TokenKind::Case, "Case"),
            (TokenKind::Branch, "Branch"),
            (TokenKind::ParenOpen, "ParenOpen"),
            (TokenKind::ParenClose, "ParenClose"),
            (TokenKind::Negate, "Negate"),
            (TokenKind::Regex, "Regex"),
            (TokenKind::Or, "Or"),
            (TokenKind::Content, ""),
            (TokenKind::Lang, "Language"),
            (TokenKind::Sym, "Symbol"),
            (TokenKind::Type, "Type"),
            (TokenKind::Archived, "Archived"),
            (TokenKind::Public, "Public"),
            (TokenKind::Fork, "Fork"),
            (TokenKind::Meta, "Meta"),
        ];
        for (kind, name) in names {
            assert_eq!(kind.to_string(), name);
        }
    }
}
