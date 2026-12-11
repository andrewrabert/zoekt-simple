use std::{collections::VecDeque, str::FromStr};

use zoekt_query::MatchOutcome;

/// A glob compiled with "/" as separator (gobwas/glob v0.2.3 `Compile(p, '/')`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Glob(Vec<GlobToken>);

#[derive(Debug, Clone, PartialEq, Eq)]
enum GlobToken {
    Text(String),
    /// `*`: any run of non-separator characters.
    Any,
    /// `**`: any run of characters.
    Super,
    /// `?`: one non-separator character.
    Single,
    Range {
        lo: char,
        hi: char,
        sense: ClassSense,
    },
    List {
        chars: Vec<char>,
        sense: ClassSense,
    },
    Alternatives(Vec<Vec<GlobToken>>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClassSense {
    Include,
    Exclude,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GlobError {
    #[error("unexpected end of input")]
    UnexpectedEof,
    #[error("expected close range character")]
    ExpectedRangeClose,
    #[error("could not read rune")]
    InvalidRune,
    #[error("could not parse range")]
    InvalidRange,
    #[error("hi character '{hi}' should be greater than lo '{lo}'")]
    RangeOrder { lo: char, hi: char },
}

/// A token of gobwas' lexer.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Lexeme {
    Eof,
    Failed(GlobError),
    Text(String),
    Any,
    Super,
    Single,
    RangeOpen,
    RangeClose,
    Not,
    RangeLo(char),
    RangeBetween,
    RangeHi(char),
    TermsOpen,
    TermsClose,
    Separator,
}

/// gobwas' lexer: it scans lazily, one item at a time, and a rune of 0
/// (the end of input, or a NUL in the pattern) reads as end of input.
#[derive(Debug)]
struct Lexer<'a> {
    data: &'a [u8],
    pos: usize,
    failure: Failure,
    tokens: VecDeque<Lexeme>,
    terms_level: usize,
    last_rune: char,
    last_size: usize,
    pushed_back: PushedBack,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Failure {
    None,
    Failed(GlobError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PushedBack {
    Rune,
    Nothing,
}

const END: char = '\0';
const TEXT_BREAKERS: &[char] = &['?', '*', '[', '{'];
const TERMS_BREAKERS: &[char] = &['?', '*', '[', '{', '}', ','];

impl<'a> Lexer<'a> {
    fn new(data: &'a [u8]) -> Lexer<'a> {
        Lexer {
            data,
            pos: 0,
            failure: Failure::None,
            tokens: VecDeque::new(),
            terms_level: 0,
            last_rune: END,
            last_size: 0,
            pushed_back: PushedBack::Nothing,
        }
    }

    fn next(&mut self) -> Lexeme {
        loop {
            if let Failure::Failed(error) = &self.failure {
                return Lexeme::Failed(error.clone());
            }
            if let Some(token) = self.tokens.pop_front() {
                return token;
            }
            self.fetch_item();
        }
    }

    fn fail(&mut self, error: GlobError) {
        self.failure = Failure::Failed(error);
    }

    fn peek(&mut self) -> (char, usize) {
        if self.pos == self.data.len() {
            return (END, 0);
        }
        match bstr::decode_utf8(&self.data[self.pos..]) {
            (Some(rune), size) if rune != '\u{FFFD}' => (rune, size),
            _ => {
                self.fail(GlobError::InvalidRune);
                (END, 0)
            }
        }
    }

    fn read(&mut self) -> char {
        if self.pushed_back == PushedBack::Rune {
            self.pushed_back = PushedBack::Nothing;
            self.pos += self.last_size;
            return self.last_rune;
        }
        let (rune, size) = self.peek();
        self.pos += size;
        self.last_rune = rune;
        self.last_size = size;
        rune
    }

    fn unread(&mut self) {
        // gobwas fails with "could not unread rune" on a second unread; its
        // lexer never does that.
        if self.pushed_back == PushedBack::Nothing {
            self.pos -= self.last_size;
            self.pushed_back = PushedBack::Rune;
        }
    }

    fn in_terms(&self) -> bool {
        self.terms_level > 0
    }

    fn fetch_item(&mut self) {
        let rune = self.read();
        match rune {
            END => self.tokens.push_back(Lexeme::Eof),
            '{' => {
                self.terms_level += 1;
                self.tokens.push_back(Lexeme::TermsOpen);
            }
            ',' if self.in_terms() => self.tokens.push_back(Lexeme::Separator),
            '}' if self.in_terms() => {
                self.tokens.push_back(Lexeme::TermsClose);
                self.terms_level -= 1;
            }
            '[' => {
                self.tokens.push_back(Lexeme::RangeOpen);
                self.fetch_range();
            }
            '?' => self.tokens.push_back(Lexeme::Single),
            '*' => {
                if self.read() == '*' {
                    self.tokens.push_back(Lexeme::Super);
                } else {
                    self.unread();
                    self.tokens.push_back(Lexeme::Any);
                }
            }
            _ => {
                self.unread();
                let breakers = if self.in_terms() {
                    TERMS_BREAKERS
                } else {
                    TEXT_BREAKERS
                };
                self.fetch_text(breakers);
            }
        }
    }

    fn fetch_range(&mut self) {
        let mut want_hi = false;
        let mut want_close = false;
        let mut seen_not = false;
        loop {
            let rune = self.read();
            if rune == END {
                self.fail(GlobError::UnexpectedEof);
                return;
            }
            if want_close {
                if rune == ']' {
                    self.tokens.push_back(Lexeme::RangeClose);
                } else {
                    self.fail(GlobError::ExpectedRangeClose);
                }
                return;
            }
            if want_hi {
                self.tokens.push_back(Lexeme::RangeHi(rune));
                want_close = true;
                continue;
            }
            if !seen_not && rune == '!' {
                self.tokens.push_back(Lexeme::Not);
                seen_not = true;
                continue;
            }
            let (next, size) = self.peek();
            if next == '-' {
                self.pos += size;
                self.tokens.push_back(Lexeme::RangeLo(rune));
                self.tokens.push_back(Lexeme::RangeBetween);
                want_hi = true;
                continue;
            }
            self.unread();
            self.fetch_text(&[']']);
            want_close = true;
        }
    }

    fn fetch_text(&mut self, breakers: &[char]) {
        let mut text = String::new();
        let mut escaped = false;
        loop {
            let rune = self.read();
            if rune == END {
                break;
            }
            if !escaped {
                if rune == '\\' {
                    escaped = true;
                    continue;
                }
                if breakers.contains(&rune) {
                    self.unread();
                    break;
                }
            }
            escaped = false;
            text.push(rune);
        }
        if !text.is_empty() {
            self.tokens.push_back(Lexeme::Text(text));
        }
    }
}

impl Glob {
    /// Whether the whole path matches. Paths are decoded as Go decodes
    /// strings: each invalid byte is one U+FFFD rune.
    pub(crate) fn matches(&self, path: &[u8]) -> MatchOutcome {
        let mut runes = Vec::with_capacity(path.len());
        let mut rest = path;
        while !rest.is_empty() {
            match bstr::decode_utf8(rest) {
                (Some(rune), size) => {
                    runes.push(rune);
                    rest = &rest[size..];
                }
                (None, _) => {
                    runes.push('\u{FFFD}');
                    rest = &rest[1..];
                }
            }
        }
        if Self::match_sequence(&self.0, &runes, 0, &|end| end == runes.len()) {
            MatchOutcome::Matched
        } else {
            MatchOutcome::Unmatched
        }
    }

    /// Matches `tokens` at `pos`, then hands each possible end position to
    /// `rest`.
    fn match_sequence(
        tokens: &[GlobToken],
        input: &[char],
        pos: usize,
        rest: &dyn Fn(usize) -> bool,
    ) -> bool {
        let Some((first, tail)) = tokens.split_first() else {
            return rest(pos);
        };
        let next = |end: usize| Self::match_sequence(tail, input, end, rest);
        match first {
            GlobToken::Text(text) => {
                let mut end = pos;
                for expected in text.chars() {
                    if input.get(end) != Some(&expected) {
                        return false;
                    }
                    end += 1;
                }
                next(end)
            }
            GlobToken::Any => {
                let mut end = pos;
                loop {
                    if next(end) {
                        return true;
                    }
                    if end == input.len() || input[end] == '/' {
                        return false;
                    }
                    end += 1;
                }
            }
            GlobToken::Super => (pos..=input.len()).any(next),
            GlobToken::Single => pos < input.len() && input[pos] != '/' && next(pos + 1),
            GlobToken::Range { lo, hi, sense } => {
                pos < input.len()
                    && (*lo..=*hi).contains(&input[pos]) == (*sense == ClassSense::Include)
                    && next(pos + 1)
            }
            GlobToken::List { chars, sense } => {
                pos < input.len()
                    && chars.contains(&input[pos]) == (*sense == ClassSense::Include)
                    && next(pos + 1)
            }
            GlobToken::Alternatives(alternatives) => alternatives
                .iter()
                .any(|alternative| Self::match_sequence(alternative, input, pos, &next)),
        }
    }

    /// gobwas' parserRange, after the opening "[".
    fn parse_range(lexer: &mut Lexer<'_>) -> Result<GlobToken, GlobError> {
        let mut sense = ClassSense::Include;
        let mut lo = END;
        let mut hi = END;
        let mut chars = String::new();
        loop {
            match lexer.next() {
                // The lexer fails before a range can run into the end.
                Lexeme::Eof => return Err(GlobError::UnexpectedEof),
                Lexeme::Failed(error) => return Err(error),
                Lexeme::Not => sense = ClassSense::Exclude,
                Lexeme::RangeLo(rune) => lo = rune,
                Lexeme::RangeHi(rune) => {
                    hi = rune;
                    if hi < lo {
                        return Err(GlobError::RangeOrder { lo, hi });
                    }
                }
                Lexeme::Text(text) => chars = text,
                Lexeme::RangeClose => {
                    let is_range = lo != END && hi != END;
                    let is_chars = !chars.is_empty();
                    if is_chars == is_range {
                        return Err(GlobError::InvalidRange);
                    }
                    return Ok(if is_range {
                        GlobToken::Range { lo, hi, sense }
                    } else {
                        GlobToken::List {
                            chars: chars.chars().collect(),
                            sense,
                        }
                    });
                }
                _ => {}
            }
        }
    }
}

impl TryFrom<&[u8]> for Glob {
    type Error = GlobError;

    /// Compiles a pattern given as raw bytes, as Go passes its strings: an
    /// invalid UTF-8 sequence (or U+FFFD) fails once the lexer reaches it.
    fn try_from(pattern: &[u8]) -> Result<Glob, GlobError> {
        let mut lexer = Lexer::new(pattern);
        // The sequence being built, and the enclosing sequences with the
        // alternatives finished so far.
        let mut current: Vec<GlobToken> = Vec::new();
        let mut enclosing: Vec<(Vec<GlobToken>, Vec<Vec<GlobToken>>)> = Vec::new();
        loop {
            match lexer.next() {
                Lexeme::Eof => break,
                Lexeme::Failed(error) => return Err(error),
                Lexeme::Text(text) => current.push(GlobToken::Text(text)),
                Lexeme::Any => current.push(GlobToken::Any),
                Lexeme::Super => current.push(GlobToken::Super),
                Lexeme::Single => current.push(GlobToken::Single),
                Lexeme::RangeOpen => current.push(Self::parse_range(&mut lexer)?),
                Lexeme::TermsOpen => enclosing.push((std::mem::take(&mut current), Vec::new())),
                Lexeme::Separator => {
                    if let Some((_, alternatives)) = enclosing.last_mut() {
                        alternatives.push(std::mem::take(&mut current));
                    }
                }
                Lexeme::TermsClose => {
                    if let Some((outer, mut alternatives)) = enclosing.pop() {
                        alternatives.push(std::mem::replace(&mut current, outer));
                        current.push(GlobToken::Alternatives(alternatives));
                    }
                }
                // Range tokens only follow RangeOpen, which parse_range consumes.
                Lexeme::RangeClose
                | Lexeme::Not
                | Lexeme::RangeLo(_)
                | Lexeme::RangeBetween
                | Lexeme::RangeHi(_) => {}
            }
        }
        // Unclosed alternatives keep what was read, as gobwas' tree does.
        while let Some((outer, mut alternatives)) = enclosing.pop() {
            alternatives.push(std::mem::replace(&mut current, outer));
            current.push(GlobToken::Alternatives(alternatives));
        }
        Ok(Glob(current))
    }
}

impl FromStr for Glob {
    type Err = GlobError;

    fn from_str(pattern: &str) -> Result<Glob, GlobError> {
        Glob::try_from(pattern.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(pattern: &str, path: &str) -> MatchOutcome {
        pattern
            .parse::<Glob>()
            .expect("the pattern compiles")
            .matches(path.as_bytes())
    }

    #[test]
    fn literal_pattern_matches_only_the_whole_path() {
        assert_eq!(outcome("a/b.go", "a/b.go"), MatchOutcome::Matched);
        assert_eq!(outcome("a/b.go", "a/b.gox"), MatchOutcome::Unmatched);
        assert_eq!(outcome("a/b.go", "x/a/b.go"), MatchOutcome::Unmatched);
    }

    #[test]
    fn empty_pattern_matches_only_the_empty_path() {
        assert_eq!(outcome("", ""), MatchOutcome::Matched);
        assert_eq!(outcome("", "a"), MatchOutcome::Unmatched);
    }

    #[test]
    fn star_matches_within_one_path_segment() {
        assert_eq!(outcome("*.go", "main.go"), MatchOutcome::Matched);
        assert_eq!(outcome("*.go", ".go"), MatchOutcome::Matched);
        assert_eq!(outcome("*.go", "cmd/main.go"), MatchOutcome::Unmatched);
    }

    #[test]
    fn double_star_matches_across_separators() {
        assert_eq!(outcome("**.go", "cmd/sub/main.go"), MatchOutcome::Matched);
        assert_eq!(outcome("vendor/**", "vendor/a/b/c"), MatchOutcome::Matched);
        assert_eq!(outcome("vendor/**", "vendor/"), MatchOutcome::Matched);
    }

    #[test]
    fn triple_star_is_double_star_then_star() {
        assert_eq!(outcome("***", "a/b"), MatchOutcome::Matched);
    }

    #[test]
    fn question_mark_matches_one_non_separator_character() {
        assert_eq!(outcome("a?c", "abc"), MatchOutcome::Matched);
        assert_eq!(outcome("a?c", "a/c"), MatchOutcome::Unmatched);
        assert_eq!(outcome("a?c", "ac"), MatchOutcome::Unmatched);
        assert_eq!(outcome("a?c", "a\u{e9}c"), MatchOutcome::Matched);
    }

    #[test]
    fn character_range_matches_inclusive_bounds() {
        assert_eq!(outcome("[a-c]x", "ax"), MatchOutcome::Matched);
        assert_eq!(outcome("[a-c]x", "cx"), MatchOutcome::Matched);
        assert_eq!(outcome("[a-c]x", "dx"), MatchOutcome::Unmatched);
        assert_eq!(outcome("[a-c]", ""), MatchOutcome::Unmatched);
    }

    #[test]
    fn negated_character_range_matches_outside_the_bounds() {
        assert_eq!(outcome("[!a-c]x", "dx"), MatchOutcome::Matched);
        assert_eq!(outcome("[!a-c]x", "bx"), MatchOutcome::Unmatched);
    }

    #[test]
    fn character_list_matches_any_listed_character() {
        assert_eq!(outcome("[xyz].go", "y.go"), MatchOutcome::Matched);
        assert_eq!(outcome("[xyz].go", "w.go"), MatchOutcome::Unmatched);
    }

    #[test]
    fn negated_character_list_matches_unlisted_characters() {
        assert_eq!(outcome("[!xyz].go", "w.go"), MatchOutcome::Matched);
        assert_eq!(outcome("[!xyz].go", "x.go"), MatchOutcome::Unmatched);
    }

    #[test]
    fn negated_character_class_matches_a_separator() {
        assert_eq!(outcome("a[!x]b", "a/b"), MatchOutcome::Matched);
    }

    #[test]
    fn alternatives_match_any_branch() {
        assert_eq!(outcome("{foo,bar}.txt", "foo.txt"), MatchOutcome::Matched);
        assert_eq!(outcome("{foo,bar}.txt", "bar.txt"), MatchOutcome::Matched);
        assert_eq!(outcome("{foo,bar}.txt", "baz.txt"), MatchOutcome::Unmatched);
    }

    #[test]
    fn alternatives_may_be_empty_or_nested() {
        assert_eq!(outcome("a{,b}c", "ac"), MatchOutcome::Matched);
        assert_eq!(outcome("a{,b}c", "abc"), MatchOutcome::Matched);
        assert_eq!(outcome("{a,{b,c}}d", "cd"), MatchOutcome::Matched);
        assert_eq!(outcome("{a,{b,c}}d", "dd"), MatchOutcome::Unmatched);
    }

    #[test]
    fn alternatives_may_contain_wildcards() {
        assert_eq!(outcome("{*.go,**.rs}", "src/lib.rs"), MatchOutcome::Matched);
        assert_eq!(
            outcome("{*.go,**.rs}", "cmd/main.go"),
            MatchOutcome::Unmatched
        );
    }

    #[test]
    fn unclosed_alternatives_keep_what_was_read() {
        assert_eq!(outcome("{foo,bar", "foo"), MatchOutcome::Matched);
        assert_eq!(outcome("{foo,bar", "bar"), MatchOutcome::Matched);
        assert_eq!(outcome("x{foo", "xfoo"), MatchOutcome::Matched);
    }

    #[test]
    fn braces_and_commas_outside_alternatives_are_literal() {
        assert_eq!(outcome("a}b,c", "a}b,c"), MatchOutcome::Matched);
    }

    #[test]
    fn backslash_escapes_a_special_character() {
        assert_eq!(outcome("\\*.go", "*.go"), MatchOutcome::Matched);
        assert_eq!(outcome("\\*.go", "a.go"), MatchOutcome::Unmatched);
    }

    #[test]
    fn trailing_backslash_is_dropped() {
        assert_eq!(outcome("a\\", "a"), MatchOutcome::Matched);
    }

    #[test]
    fn nul_inside_text_is_dropped() {
        assert_eq!(outcome("ab\0cd", "abcd"), MatchOutcome::Matched);
        assert_eq!(outcome("ab\0cd", "ab"), MatchOutcome::Unmatched);
    }

    #[test]
    fn nul_at_the_start_of_a_token_ends_the_pattern() {
        assert_eq!(outcome("*\0cd", "x"), MatchOutcome::Matched);
        assert_eq!(outcome("*\0cd", "xcd"), MatchOutcome::Matched);
        assert_eq!(outcome("\0cd", ""), MatchOutcome::Matched);
        assert_eq!(outcome("\0cd", "cd"), MatchOutcome::Unmatched);
    }

    #[test]
    fn invalid_utf8_in_path_matches_as_one_replacement_rune_per_byte() {
        let glob: Glob = "a?b".parse().expect("the pattern compiles");
        assert_eq!(glob.matches(b"a\xffb"), MatchOutcome::Matched);
        assert_eq!(glob.matches(b"a\xff\xfeb"), MatchOutcome::Unmatched);
    }

    #[test]
    fn unterminated_class_fails_with_unexpected_eof() {
        assert_eq!("[".parse::<Glob>(), Err(GlobError::UnexpectedEof));
        assert_eq!("[ab".parse::<Glob>(), Err(GlobError::UnexpectedEof));
        assert_eq!("[a-".parse::<Glob>(), Err(GlobError::UnexpectedEof));
    }

    #[test]
    fn range_followed_by_more_characters_fails_expecting_close() {
        assert_eq!("[a-cd]".parse::<Glob>(), Err(GlobError::ExpectedRangeClose));
    }

    #[test]
    fn descending_range_fails_with_range_order() {
        assert_eq!(
            "[c-a]".parse::<Glob>(),
            Err(GlobError::RangeOrder { lo: 'c', hi: 'a' })
        );
    }

    #[test]
    fn empty_class_fails_as_invalid_range() {
        assert_eq!("[]".parse::<Glob>(), Err(GlobError::InvalidRange));
        assert_eq!("[!]".parse::<Glob>(), Err(GlobError::InvalidRange));
    }

    #[test]
    fn invalid_utf8_in_pattern_fails_as_invalid_rune() {
        assert_eq!(
            Glob::try_from(b"a\xffb".as_slice()),
            Err(GlobError::InvalidRune)
        );
    }

    #[test]
    fn replacement_character_in_pattern_fails_as_invalid_rune() {
        assert_eq!("a\u{FFFD}".parse::<Glob>(), Err(GlobError::InvalidRune));
    }

    #[test]
    fn error_messages_follow_gobwas() {
        assert_eq!(
            GlobError::RangeOrder { lo: 'c', hi: 'a' }.to_string(),
            "hi character 'a' should be greater than lo 'c'"
        );
        assert_eq!(
            GlobError::UnexpectedEof.to_string(),
            "unexpected end of input"
        );
    }
}
