//! The subset of Go `text/template` used for repository URL templates
//! (Go `index.ParseTemplate` with its `URLJoinPath` function).
//!
//! Supported: literal text, `{{.Field}}`, `{{"literal"}}`, comments, trim
//! markers, and `{{URLJoinPath arg...}}` whose arguments are Go string
//! literals or fields. That covers every template gitindex writes; anything
//! else is rejected as a parse error, after which callers fall back to an
//! empty template as Go does on its own parse errors.

use crate::go_url::GoUrl;
use crate::repository::RepositoryBranch;

/// A parsed URL template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlTemplate {
    nodes: Vec<TemplateNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TemplateNode {
    Text(String),
    Field(FieldRef),
    JoinPath(Vec<JoinPathArg>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum JoinPathArg {
    Literal(String),
    Field(FieldRef),
}

/// A `.Field` reference and where it appears, for exec errors.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FieldRef {
    name: String,
    position: TemplatePosition,
}

/// Go's error context "line:column" (column is the byte offset in the line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TemplatePosition {
    line: usize,
    column: usize,
}

/// The data a template is executed with: a string map (Go
/// `map[string]string`) or a repository branch (Go `zoekt.RepositoryBranch`).
#[derive(Debug, Clone, Copy)]
pub enum TemplateData<'a> {
    Fields(&'a [(&'a str, &'a str)]),
    Branch(&'a RepositoryBranch),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TemplateParseError {
    #[error("unclosed action on line {line}")]
    UnclosedAction { line: usize },
    #[error("unterminated quoted string on line {line}")]
    UnterminatedString { line: usize },
    #[error("undefined function {name:?} on line {line}")]
    UndefinedFunction { line: usize, name: String },
    #[error("unexpected {token} in command on line {line}")]
    Unexpected { line: usize, token: String },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TemplateExecError {
    #[error("unknown branch field {field:?} at column {column}")]
    UnknownBranchField { column: usize, field: String },
    #[error("missing value for field {field:?} at column {column}")]
    MissingField { column: usize, field: String },
}

/// A token inside an action.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Field(String),
    Identifier(String),
    Str(String),
}

/// The tokens of an action with their offsets, the offset just after its
/// "}}" and whether it ended with a right trim marker.
type LexedAction = (Vec<(Token, usize)>, usize, Trim);

impl UrlTemplate {
    const JOIN_PATH: &'static str = "URLJoinPath";
    const NO_VALUE: &'static str = "<no value>";

    /// Executes the template (Go `Template.Execute`).
    pub fn render(&self, data: &TemplateData<'_>) -> Result<String, TemplateExecError> {
        let mut out = String::new();
        for node in &self.nodes {
            match node {
                TemplateNode::Text(text) => out.push_str(text),
                TemplateNode::Field(field) => match data.lookup(field)? {
                    // A missing map key prints Go's invalid value.
                    FieldValue::Found(value) => out.push_str(value),
                    FieldValue::Missing => out.push_str(Self::NO_VALUE),
                },
                TemplateNode::JoinPath(args) => {
                    let mut values = Vec::with_capacity(args.len());
                    for arg in args {
                        match arg {
                            JoinPathArg::Literal(text) => values.push(text.as_str()),
                            JoinPathArg::Field(field) => match data.lookup(field)? {
                                FieldValue::Found(value) => values.push(value),
                                // Go: "invalid value; expected string".
                                FieldValue::Missing => {
                                    return Err(TemplateExecError::MissingField {
                                        column: field.position.column,
                                        field: field.name.clone(),
                                    });
                                }
                            },
                        }
                    }
                    out.push_str(&UrlTemplate::url_join_path(&values));
                }
            }
        }
        Ok(out)
    }

    /// Go `urlJoinPath`: `url.JoinPath(base, elem...)` with "+" in the
    /// elements escaped as "%2B"; an error becomes "#!error: <message>".
    fn url_join_path(args: &[&str]) -> String {
        let Some((base, elems)) = args.split_first() else {
            return String::new();
        };
        let elems: Vec<String> = elems.iter().map(|elem| elem.replace('+', "%2B")).collect();
        let elems: Vec<&str> = elems.iter().map(String::as_str).collect();
        match base.parse::<GoUrl>() {
            Err(err) => format!("#!error: parse {:?}: {}", err.url(), err.kind().go_text()),
            Ok(url) => match url.join_path(&elems) {
                Ok(joined) => joined.to_string(),
                // url.JoinPath returns setPath's error unwrapped.
                Err(err) => format!("#!error: {}", err.kind().go_text()),
            },
        }
    }

    /// The 1-based line and in-line byte column of `offset` (Go ErrorContext).
    fn position(source: &str, offset: usize) -> TemplatePosition {
        let before = &source[..offset];
        let line = 1 + before.matches('\n').count();
        let column = before
            .rfind('\n')
            .map_or(offset, |newline| offset - (newline + 1));
        TemplatePosition { line, column }
    }

    /// Lexes the tokens of the action starting at `start` (just after "{{"
    /// and any trim marker). Returns the tokens, the offset just after "}}"
    /// and whether the action ended with a right trim marker.
    fn lex_action(source: &str, start: usize) -> Result<LexedAction, TemplateParseError> {
        let bytes = source.as_bytes();
        let line_at = |offset: usize| UrlTemplate::position(source, offset).line;
        let mut tokens = Vec::new();
        let mut i = start;
        loop {
            if let Some((end, trim)) = UrlTemplate::right_delimiter(source, i) {
                return Ok((tokens, end, trim));
            }
            let Some(&c) = bytes.get(i) else {
                return Err(TemplateParseError::UnclosedAction {
                    line: line_at(start),
                });
            };
            match c {
                b' ' | b'\t' | b'\r' | b'\n' => i += 1,
                b'"' => {
                    let (text, end) = UrlTemplate::lex_quoted(source, i)?;
                    tokens.push((Token::Str(text), i));
                    i = end;
                }
                b'`' => {
                    let Some(len) = source[i + 1..].find('`') else {
                        return Err(TemplateParseError::UnterminatedString { line: line_at(i) });
                    };
                    tokens.push((Token::Str(source[i + 1..i + 1 + len].to_owned()), i));
                    i += len + 2;
                }
                b'.' => {
                    let name_len = UrlTemplate::identifier_len(&source[i + 1..]);
                    if name_len == 0 || source[i + 1 + name_len..].starts_with('.') {
                        let end = i + 1 + name_len;
                        return Err(TemplateParseError::Unexpected {
                            line: line_at(i),
                            token: format!("<{}>", &source[i..end.max(i + 1)]),
                        });
                    }
                    tokens.push((Token::Field(source[i + 1..i + 1 + name_len].to_owned()), i));
                    i += 1 + name_len;
                }
                _ => {
                    let len = UrlTemplate::identifier_len(&source[i..]);
                    if len == 0 || c.is_ascii_digit() {
                        let token = source[i..]
                            .chars()
                            .next()
                            .map_or_else(String::new, String::from);
                        return Err(TemplateParseError::Unexpected {
                            line: line_at(i),
                            token: format!("{token:?}"),
                        });
                    }
                    tokens.push((Token::Identifier(source[i..i + len].to_owned()), i));
                    i += len;
                }
            }
        }
    }

    /// A closing delimiter at `offset`: "}}", or a space followed by "-}}"
    /// (which trims the whitespace after it). Returns the offset after it.
    fn right_delimiter(source: &str, offset: usize) -> Option<(usize, Trim)> {
        let rest = &source[offset..];
        if rest.starts_with("}}") {
            return Some((offset + 2, Trim::None));
        }
        let mut chars = rest.chars();
        let space = chars
            .next()
            .filter(|c| matches!(c, ' ' | '\t' | '\r' | '\n'))?;
        chars
            .as_str()
            .starts_with("-}}")
            .then_some((offset + space.len_utf8() + 3, Trim::Right))
    }

    /// The length of the Go identifier (letters, digits, '_') at the start.
    fn identifier_len(text: &str) -> usize {
        text.char_indices()
            .find(|(_, c)| !(c.is_alphanumeric() || *c == '_'))
            .map_or(text.len(), |(i, _)| i)
    }

    /// Lexes and unquotes a Go double-quoted string literal at `start`
    /// (Go `strconv.Unquote`); returns the text and the offset after it.
    fn lex_quoted(source: &str, start: usize) -> Result<(String, usize), TemplateParseError> {
        let bytes = source.as_bytes();
        let line = UrlTemplate::position(source, start).line;
        let unterminated = || TemplateParseError::UnterminatedString { line };
        let invalid = |end: usize| TemplateParseError::Unexpected {
            line,
            token: format!("<{}>", &source[start..end.min(source.len())]),
        };

        let mut out: Vec<u8> = Vec::new();
        let mut i = start + 1;
        loop {
            let Some(&c) = bytes.get(i) else {
                return Err(unterminated());
            };
            match c {
                b'"' => return Ok((String::from_utf8_lossy(&out).into_owned(), i + 1)),
                b'\n' => return Err(unterminated()),
                b'\\' => {
                    let Some(&escape) = bytes.get(i + 1) else {
                        return Err(unterminated());
                    };
                    i += 2;
                    let simple = match escape {
                        b'a' => Some(0x07),
                        b'b' => Some(0x08),
                        b'f' => Some(0x0C),
                        b'n' => Some(b'\n'),
                        b'r' => Some(b'\r'),
                        b't' => Some(b'\t'),
                        b'v' => Some(0x0B),
                        b'\\' => Some(b'\\'),
                        b'"' => Some(b'"'),
                        _ => None,
                    };
                    if let Some(byte) = simple {
                        out.push(byte);
                        continue;
                    }
                    match escape {
                        b'x' => {
                            let byte = source
                                .get(i..i + 2)
                                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                                .ok_or_else(|| invalid(i + 2))?;
                            out.push(byte);
                            i += 2;
                        }
                        b'0'..=b'7' => {
                            let value = source
                                .get(i - 1..i + 2)
                                .filter(|digits| digits.bytes().all(|d| (b'0'..=b'7').contains(&d)))
                                .and_then(|digits| u16::from_str_radix(digits, 8).ok())
                                .and_then(|value| u8::try_from(value).ok())
                                .ok_or_else(|| invalid(i + 2))?;
                            out.push(value);
                            i += 2;
                        }
                        b'u' | b'U' => {
                            let width = if escape == b'u' { 4 } else { 8 };
                            let rune = source
                                .get(i..i + width)
                                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                                .and_then(char::from_u32)
                                .ok_or_else(|| invalid(i + width))?;
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(rune.encode_utf8(&mut buf).as_bytes());
                            i += width;
                        }
                        _ => return Err(invalid(i)),
                    }
                }
                _ => {
                    out.push(c);
                    i += 1;
                }
            }
        }
    }

    /// Turns the tokens of one action into a node.
    fn command(
        source: &str,
        tokens: Vec<(Token, usize)>,
        end: usize,
    ) -> Result<TemplateNode, TemplateParseError> {
        let field_ref = |name: String, offset: usize| FieldRef {
            name,
            position: UrlTemplate::position(source, offset),
        };
        let mut tokens = tokens.into_iter();
        let Some((first, first_offset)) = tokens.next() else {
            return Err(TemplateParseError::Unexpected {
                line: UrlTemplate::position(source, end).line,
                token: "end of action".to_owned(),
            });
        };
        match first {
            Token::Identifier(name) if name == Self::JOIN_PATH => {
                let mut args = Vec::new();
                for (token, offset) in tokens {
                    match token {
                        Token::Str(text) => args.push(JoinPathArg::Literal(text)),
                        Token::Field(name) => {
                            args.push(JoinPathArg::Field(field_ref(name, offset)))
                        }
                        Token::Identifier(name) => {
                            return Err(TemplateParseError::Unexpected {
                                line: UrlTemplate::position(source, offset).line,
                                token: format!("<{name}>"),
                            });
                        }
                    }
                }
                if args.is_empty() {
                    return Err(TemplateParseError::Unexpected {
                        line: UrlTemplate::position(source, first_offset).line,
                        token: format!("<{}> without arguments", Self::JOIN_PATH),
                    });
                }
                Ok(TemplateNode::JoinPath(args))
            }
            Token::Identifier(name) => Err(TemplateParseError::UndefinedFunction {
                line: UrlTemplate::position(source, first_offset).line,
                name,
            }),
            // A field or literal takes no arguments.
            Token::Field(_) | Token::Str(_) if tokens.len() > 0 => {
                let (extra, offset) = tokens.next().unwrap_or((Token::Str(String::new()), end));
                let token = match extra {
                    Token::Field(name) => format!("<.{name}>"),
                    Token::Identifier(name) => format!("<{name}>"),
                    Token::Str(text) => format!("{text:?}"),
                };
                Err(TemplateParseError::Unexpected {
                    line: UrlTemplate::position(source, offset).line,
                    token,
                })
            }
            Token::Field(name) => Ok(TemplateNode::Field(field_ref(name, first_offset))),
            Token::Str(text) => Ok(TemplateNode::Text(text)),
        }
    }
}

/// Whether an action trims the whitespace after it (" -}}").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trim {
    None,
    Right,
}

/// The value of a field in the template data.
enum FieldValue<'a> {
    Found(&'a str),
    Missing,
}

impl<'a> TemplateData<'a> {
    fn lookup(&self, field: &FieldRef) -> Result<FieldValue<'a>, TemplateExecError> {
        match *self {
            TemplateData::Fields(fields) => Ok(fields
                .iter()
                .find(|(key, _)| *key == field.name)
                .map_or(FieldValue::Missing, |&(_, value)| FieldValue::Found(value))),
            TemplateData::Branch(branch) => match field.name.as_str() {
                "Name" => Ok(FieldValue::Found(&branch.name.0)),
                "Version" => Ok(FieldValue::Found(&branch.version.0)),
                _ => Err(TemplateExecError::UnknownBranchField {
                    column: field.position.column,
                    field: field.name.clone(),
                }),
            },
        }
    }
}

impl std::str::FromStr for UrlTemplate {
    type Err = TemplateParseError;

    /// Go `index.ParseTemplate`.
    fn from_str(source: &str) -> Result<UrlTemplate, TemplateParseError> {
        const SPACE: &[char] = &[' ', '\t', '\r', '\n'];
        let mut nodes = Vec::new();
        let mut text = String::new();
        let mut rest_start = 0;
        let mut trim_next = Trim::None;

        while let Some(open) = source[rest_start..].find("{{").map(|i| rest_start + i) {
            let mut literal = &source[rest_start..open];
            if trim_next == Trim::Right {
                literal = literal.trim_start_matches(SPACE);
            }
            let mut action_start = open + 2;
            // "{{- " trims the whitespace before the action.
            let after = &source[action_start..];
            if after.starts_with('-') && after[1..].starts_with(SPACE) {
                literal = literal.trim_end_matches(SPACE);
                action_start += 1;
            }
            text.push_str(literal);

            // Comments: "/*" right after "{{" or "{{- ", "*/" right before
            // "}}" or " -}}".
            let comment_start = if action_start > open + 2 {
                action_start + 1
            } else {
                action_start
            };
            if source[comment_start..].starts_with("/*") {
                let Some(close) = source[comment_start + 2..].find("*/") else {
                    return Err(TemplateParseError::UnclosedAction {
                        line: UrlTemplate::position(source, open).line,
                    });
                };
                let after = comment_start + 2 + close + 2;
                (rest_start, trim_next) = match UrlTemplate::right_delimiter(source, after) {
                    Some(delimiter) => delimiter,
                    None => {
                        return Err(TemplateParseError::Unexpected {
                            line: UrlTemplate::position(source, after).line,
                            token: "end of comment before the closing delimiter".to_owned(),
                        });
                    }
                };
                continue;
            }

            let (tokens, end, trim) = UrlTemplate::lex_action(source, action_start)?;
            let node = UrlTemplate::command(source, tokens, end)?;
            match node {
                TemplateNode::Text(literal) => text.push_str(&literal),
                node => {
                    if !text.is_empty() {
                        nodes.push(TemplateNode::Text(std::mem::take(&mut text)));
                    }
                    nodes.push(node);
                }
            }
            rest_start = end;
            trim_next = trim;
        }

        let mut literal = &source[rest_start..];
        if trim_next == Trim::Right {
            literal = literal.trim_start_matches(SPACE);
        }
        text.push_str(literal);
        if !text.is_empty() {
            nodes.push(TemplateNode::Text(text));
        }
        Ok(UrlTemplate { nodes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::{BranchName, CommitId};

    const FIELDS: TemplateData<'static> =
        TemplateData::Fields(&[("Version", "v1"), ("Name", "main")]);

    fn branch() -> RepositoryBranch {
        RepositoryBranch {
            name: BranchName("main".to_owned()),
            version: CommitId("v1".to_owned()),
        }
    }

    fn render(source: &str, data: &TemplateData<'_>) -> Result<String, TemplateExecError> {
        source
            .parse::<UrlTemplate>()
            .unwrap_or_else(|err| panic!("{source:?}: {err}"))
            .render(data)
    }

    fn parse_error(source: &str) -> TemplateParseError {
        source.parse::<UrlTemplate>().unwrap_err()
    }

    #[test]
    fn renders_literal_text_unchanged() {
        assert_eq!(
            render("https://example.com/x", &FIELDS),
            Ok("https://example.com/x".to_owned())
        );
        assert_eq!(render("", &FIELDS), Ok(String::new()));
    }

    #[test]
    fn substitutes_fields_from_map_and_branch() {
        let branch = branch();
        assert_eq!(
            render("p{{.Name}}q{{.Version}}", &FIELDS),
            Ok("pmainqv1".to_owned())
        );
        assert_eq!(
            render("p{{.Name}}q{{.Version}}", &TemplateData::Branch(&branch)),
            Ok("pmainqv1".to_owned())
        );
    }

    #[test]
    fn missing_map_field_prints_no_value() {
        assert_eq!(render("{{.Missing}}", &FIELDS), Ok("<no value>".to_owned()));
    }

    #[test]
    fn unknown_branch_field_is_an_exec_error_with_column() {
        let branch = branch();
        assert_eq!(
            render("line1\n{{.Missing}}", &TemplateData::Branch(&branch)),
            Err(TemplateExecError::UnknownBranchField {
                column: 2,
                field: "Missing".to_owned()
            })
        );
    }

    #[test]
    fn url_join_path_joins_and_escapes_plus_in_elements() {
        assert_eq!(
            render(r#"{{URLJoinPath "https://h/a" .Version "x+y"}}"#, &FIELDS),
            Ok("https://h/a/v1/x%2By".to_owned())
        );
        assert_eq!(
            render(r#"{{URLJoinPath "https://h/" .Name}}"#, &FIELDS),
            Ok("https://h/main".to_owned())
        );
    }

    #[test]
    fn url_join_path_with_missing_field_is_an_exec_error() {
        assert_eq!(
            render("{{URLJoinPath .Missing}}", &FIELDS),
            Err(TemplateExecError::MissingField {
                column: 14,
                field: "Missing".to_owned()
            })
        );
    }

    #[test]
    fn url_join_path_reports_url_errors_inline() {
        assert_eq!(
            render(r#"{{URLJoinPath "://x" "a"}}"#, &FIELDS),
            Ok(r#"#!error: parse "://x": missing protocol scheme"#.to_owned())
        );
        assert_eq!(
            render(r#"{{URLJoinPath "https://h" "%zz"}}"#, &FIELDS),
            Ok(r#"#!error: invalid URL escape "%zz""#.to_owned())
        );
    }

    #[test]
    fn trim_markers_remove_surrounding_whitespace() {
        assert_eq!(
            render(r#"a  {{- "b" -}}  c"#, &FIELDS),
            Ok("abc".to_owned())
        );
        assert_eq!(
            render("a \n{{- .Name}} b", &FIELDS),
            Ok("amain b".to_owned())
        );
    }

    #[test]
    fn comments_render_nothing() {
        assert_eq!(render("x{{/* c */}}y", &FIELDS), Ok("xy".to_owned()));
        assert_eq!(render("x {{- /* c */ -}} y", &FIELDS), Ok("xy".to_owned()));
    }

    #[test]
    fn string_literals_are_unquoted_like_go() {
        assert_eq!(
            render(r#"{{"a\tb\x41é\101\U0001F600"}}"#, &FIELDS),
            Ok("a\tbAéA😀".to_owned())
        );
        assert_eq!(render("{{`raw\\n`}}", &FIELDS), Ok("raw\\n".to_owned()));
    }

    #[test]
    fn rejects_unclosed_actions_and_comments() {
        assert_eq!(
            parse_error("{{.A"),
            TemplateParseError::UnclosedAction { line: 1 }
        );
        assert_eq!(
            parse_error("{{/* open"),
            TemplateParseError::UnclosedAction { line: 1 }
        );
    }

    #[test]
    fn rejects_unterminated_strings() {
        assert_eq!(
            parse_error(r#"{{"abc}}"#),
            TemplateParseError::UnterminatedString { line: 1 }
        );
        assert_eq!(
            parse_error("{{`abc}}"),
            TemplateParseError::UnterminatedString { line: 1 }
        );
        assert_eq!(
            parse_error("{{\"ab\ncd\"}}"),
            TemplateParseError::UnterminatedString { line: 1 }
        );
    }

    #[test]
    fn rejects_undefined_functions_with_their_line() {
        assert_eq!(
            parse_error("a\n{{foo}}"),
            TemplateParseError::UndefinedFunction {
                line: 2,
                name: "foo".to_owned()
            }
        );
    }

    #[test]
    fn rejects_commands_outside_the_supported_subset() {
        let unexpected = |token: &str| TemplateParseError::Unexpected {
            line: 1,
            token: token.to_owned(),
        };
        assert_eq!(parse_error("{{}}"), unexpected("end of action"));
        assert_eq!(
            parse_error("{{URLJoinPath}}"),
            unexpected("<URLJoinPath> without arguments")
        );
        assert_eq!(parse_error("{{.A .B}}"), unexpected("<.B>"));
        assert_eq!(parse_error(r#"{{"a" "b"}}"#), unexpected(r#""b""#));
        assert_eq!(parse_error("{{1}}"), unexpected(r#""1""#));
        assert_eq!(parse_error("{{.A.B}}"), unexpected("<.A>"));
        assert_eq!(
            parse_error(r#"{{URLJoinPath "https://h" foo}}"#),
            unexpected("<foo>")
        );
        assert_eq!(parse_error(r#"{{"\q"}}"#), unexpected(r#"<"\q>"#));
        assert_eq!(parse_error(r#"{{"\xzz"}}"#), unexpected(r#"<"\xzz>"#));
        assert_eq!(
            parse_error("{{/* x */ y}}"),
            unexpected("end of comment before the closing delimiter")
        );
    }

    #[test]
    fn parse_error_messages_name_the_line() {
        assert_eq!(parse_error("{{.A").to_string(), "unclosed action on line 1");
        assert_eq!(
            parse_error("x\n{{bar}}").to_string(),
            "undefined function \"bar\" on line 2"
        );
    }
}
