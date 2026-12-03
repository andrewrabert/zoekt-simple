//! go-enry's content tokenizer (internal/tokenizer, the regexp version used without the "flex"
//! build tag), feeding the Naive Bayes classifier.
//!
//! The Go regexps are byte-level here ((?-u), ASCII classes, Go's \s as [\t\n\f\r ]). Every
//! '.' or negated class sits under an unbounded repetition between ASCII delimiters, so matching
//! bytes instead of runes finds the same spans Go finds, including on invalid UTF-8.

use std::sync::LazyLock;

use regex::bytes::{NoExpand, Regex};

use crate::gostd;

/// go-enry tokenizer.ByteLimit: only this prefix of the content is tokenized.
const BYTE_LIMIT: usize = 100_000;

static LITERAL_STRING_QUOTES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?-u)("(?s:.)*?"|'(?s:.)*?')"#).expect("valid tokenizer pattern")
});
static SINGLE_LINE_COMMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m-u)(//|--|#|%|")[\t\n\f\r ]([^\n]*$)"#).expect("valid tokenizer pattern")
});
static MULTILINE_COMMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?-u)(/\*(?s:.)*?\*/|<!--(?s:.)*?-->|\{-(?s:.)*?-\}|\(\*(?s:.)*?\*\)|"""(?s:.)*?"""|'''(?s:.)*?''')"#,
    )
    .expect("valid tokenizer pattern")
});
static LITERAL_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?-u)(0x[0-9A-Fa-f]([0-9A-Fa-f]|\.)*|[0-9]([0-9]|\.)*)([uU][lL]{0,2}|([eE][\-+][0-9]*)?[fFlL]*)",
    )
    .expect("valid tokenizer pattern")
});
static SHEBANG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m-u)^#!(?:/[0-9A-Za-z_]+)*/(?:([0-9A-Za-z_]+)|[0-9A-Za-z_]+(?:[\t\n\f\r ]*[0-9A-Za-z_]+=[0-9A-Za-z_]+[\t\n\f\r ]*)*[\t\n\f\r ]*([0-9A-Za-z_]+))(?:[\t\n\f\r ]*-[0-9A-Za-z_]+[\t\n\f\r ]*)*$",
    )
    .expect("valid tokenizer pattern")
});
static PUNCTUATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?-u);|\{|\}|\(|\)|\[|\]").expect("valid tokenizer pattern"));
static SGML: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?-u)(</?[^\t\n\f\r <>=0-9"']+)(?:[\t\n\f\r ](?s:.)*?/?>|>)"#)
        .expect("valid tokenizer pattern")
});
static SGML_COMMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?-u)(<!--(?s:.)*?-->)").expect("valid tokenizer pattern"));
static SGML_ATTRIBUTES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u)[\t\n\f\r ]+([0-9A-Za-z_]+=)|[\t\n\f\r ]+([^\t\n\f\r >]+)")
        .expect("valid tokenizer pattern")
});
static SGML_LONE_ATTRIBUTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?-u)([0-9A-Za-z_]+)").expect("valid tokenizer pattern"));
static REGULAR_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?-u)[0-9A-Za-z_.@#/*]+").expect("valid tokenizer pattern"));
static OPERATORS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u)<<?|\+|-|\*|/|%|&&?|\|\|?").expect("valid tokenizer pattern")
});

/// The lexical tokens of a content prefix, as go-enry tokenizer.Tokenize returns them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Tokens(Vec<Vec<u8>>);

impl Tokens {
    pub(crate) fn iter(&self) -> impl Iterator<Item = &[u8]> {
        self.0.iter().map(Vec::as_slice)
    }

    /// go-enry commonExtractAndReplace: collects every match as a token and blanks it out.
    fn extract_and_replace(&mut self, regex: &Regex, content: Vec<u8>) -> Vec<u8> {
        self.0.extend(
            regex
                .find_iter(&content)
                .map(|found| found.as_bytes().to_vec()),
        );
        regex.replace_all(&content, NoExpand(b" ")).into_owned()
    }
}

impl From<&[u8]> for Tokens {
    fn from(content: &[u8]) -> Tokens {
        let content = &content[..content.len().min(BYTE_LIMIT)];
        let mut tokens = Tokens(Vec::with_capacity(50));

        // extractAndReplaceShebang. go-enry discards the result of its ReplaceAll, so the
        // shebang stays in the content.
        for captures in SHEBANG.captures_iter(content) {
            let interpreter = (1..captures.len())
                .filter_map(|group| captures.get(group))
                .map(|found| found.as_bytes())
                .find(|group| !group.is_empty())
                .unwrap_or_default();
            let mut token = b"SHEBANG#!".to_vec();
            token.extend_from_slice(interpreter);
            tokens.0.push(token);
        }

        // extractAndReplaceSGML
        for captures in SGML.captures_iter(content) {
            let tag = captures.get(0).map_or(&b""[..], |found| found.as_bytes());
            if SGML_COMMENT.is_match(tag) {
                continue;
            }
            let mut token = captures
                .get(1)
                .map_or(&b""[..], |found| found.as_bytes())
                .to_vec();
            token.push(b'>');
            tokens.0.push(token);
            // getSGMLAttributes
            for attribute in SGML_ATTRIBUTES.captures_iter(tag) {
                if let Some(name) = attribute.get(1).filter(|name| !name.is_empty()) {
                    tokens.0.push(name.as_bytes().to_vec());
                }
                if let Some(lone) = attribute.get(2).filter(|lone| !lone.is_empty()) {
                    tokens.0.extend(
                        SGML_LONE_ATTRIBUTE
                            .find_iter(lone.as_bytes())
                            .map(|found| found.as_bytes().to_vec()),
                    );
                }
            }
        }
        let mut content = SGML.replace_all(content, NoExpand(b" ")).into_owned();

        // skipCommentsAndLiterals, in go-enry's order.
        for skip in [
            &LITERAL_STRING_QUOTES,
            &MULTILINE_COMMENT,
            &SINGLE_LINE_COMMENT,
            &LITERAL_NUMBER,
        ] {
            content = skip.replace_all(&content, NoExpand(b" ")).into_owned();
        }

        content = tokens.extract_and_replace(&PUNCTUATION, content);
        content = tokens.extract_and_replace(&REGULAR_TOKEN, content);
        content = tokens.extract_and_replace(&OPERATORS, content);

        // extractRemainders
        for remainder in gostd::fields(&content) {
            tokens.0.extend(
                gostd::split_runes(remainder)
                    .into_iter()
                    .map(<[u8]>::to_vec),
            );
        }
        tokens
    }
}
