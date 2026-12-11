pub(crate) mod glob;

use bstr::ByteSlice;
use zoekt_query::MatchOutcome;

use self::glob::{Glob, GlobError};
use crate::tree_path::TreePath;

/// The ignore file at the root of a tree (Go `ignore.IgnoreFile`).
pub(crate) const IGNORE_FILE: &str = ".sourcegraph/ignore";

/// The longest line bufio.Scanner accepts (bufio.MaxScanTokenSize), counting
/// its newline.
const MAX_LINE: usize = 64 * 1024;

/// The patterns of a .sourcegraph/ignore file (Go `ignore.Matcher`).
#[derive(Debug, Clone, Default)]
pub(crate) struct IgnoreMatcher {
    patterns: Vec<Glob>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IgnoreVerdict {
    Ignored,
    Kept,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IgnoreParseError {
    #[error("ignore file line too long")]
    TokenTooLong,
    #[error(transparent)]
    Glob(#[from] GlobError),
}

impl IgnoreMatcher {
    /// Parses an ignore file (Go `ignore.ParseIgnoreFile`): each line is a glob
    /// relative to the repository root, compiled with "/" as separator; blank
    /// lines and lines starting with "#" are skipped, a leading "/" is
    /// dropped, and a pattern without any of ".][*?" gets an implicit "**".
    pub(crate) fn parse(content: &[u8]) -> Result<IgnoreMatcher, IgnoreParseError> {
        let mut patterns = Vec::new();
        let mut rest = content;
        while !rest.is_empty() {
            let (line, next) = match rest.find_byte(b'\n') {
                Some(end) => (&rest[..end], &rest[end + 1..]),
                None => (rest, &rest[rest.len()..]),
            };
            if line.len() >= MAX_LINE {
                return Err(IgnoreParseError::TokenTooLong);
            }
            rest = next;

            let line = line.strip_suffix(b"\r").unwrap_or(line).trim();
            if line.is_empty() || line.starts_with(b"#") {
                continue;
            }
            let line = line.strip_prefix(b"/").unwrap_or(line);
            let mut pattern = line.to_vec();
            if !pattern.iter().any(|b| b".][*?".contains(b)) {
                pattern.extend_from_slice(b"**");
            }
            patterns.push(Glob::try_from(pattern.as_slice())?);
        }
        Ok(IgnoreMatcher { patterns })
    }

    pub(crate) fn matches(&self, path: &TreePath) -> IgnoreVerdict {
        if self
            .patterns
            .iter()
            .any(|pattern| pattern.matches(path.as_bytes()) == MatchOutcome::Matched)
        {
            IgnoreVerdict::Ignored
        } else {
            IgnoreVerdict::Kept
        }
    }
}

#[cfg(test)]
mod tests {
    use bstr::BString;

    use super::*;

    fn verdict(matcher: &IgnoreMatcher, path: &str) -> IgnoreVerdict {
        matcher.matches(&TreePath::from(BString::from(path)))
    }

    #[test]
    fn empty_file_keeps_everything() {
        let matcher = IgnoreMatcher::parse(b"").expect("an empty file parses");
        assert_eq!(verdict(&matcher, "a.go"), IgnoreVerdict::Kept);
    }

    #[test]
    fn default_matcher_keeps_everything() {
        assert_eq!(
            verdict(&IgnoreMatcher::default(), "a.go"),
            IgnoreVerdict::Kept
        );
    }

    #[test]
    fn skips_blank_lines_and_comments() {
        let matcher = IgnoreMatcher::parse(b"# vendor\n\n   \n").expect("comments parse");
        assert_eq!(verdict(&matcher, "vendor/a.go"), IgnoreVerdict::Kept);
        assert_eq!(verdict(&matcher, "# vendor"), IgnoreVerdict::Kept);
    }

    #[test]
    fn plain_directory_pattern_ignores_everything_below_it() {
        let matcher = IgnoreMatcher::parse(b"vendor/\n").expect("the pattern parses");
        assert_eq!(verdict(&matcher, "vendor/a.go"), IgnoreVerdict::Ignored);
        assert_eq!(
            verdict(&matcher, "vendor/deep/b.go"),
            IgnoreVerdict::Ignored
        );
        assert_eq!(verdict(&matcher, "src/vendor/a.go"), IgnoreVerdict::Kept);
    }

    #[test]
    fn plain_pattern_without_slash_ignores_paths_with_that_prefix() {
        let matcher = IgnoreMatcher::parse(b"node_modules").expect("the pattern parses");
        assert_eq!(
            verdict(&matcher, "node_modules/x.js"),
            IgnoreVerdict::Ignored
        );
        assert_eq!(
            verdict(&matcher, "node_modules_extra"),
            IgnoreVerdict::Ignored
        );
        assert_eq!(
            verdict(&matcher, "web/node_modules/x.js"),
            IgnoreVerdict::Kept
        );
    }

    #[test]
    fn leading_slash_is_dropped() {
        let matcher = IgnoreMatcher::parse(b"/build/").expect("the pattern parses");
        assert_eq!(verdict(&matcher, "build/out.o"), IgnoreVerdict::Ignored);
    }

    #[test]
    fn wildcard_pattern_gets_no_implicit_suffix() {
        let matcher = IgnoreMatcher::parse(b"*.min.js").expect("the pattern parses");
        assert_eq!(verdict(&matcher, "app.min.js"), IgnoreVerdict::Ignored);
        assert_eq!(verdict(&matcher, "app.min.js.map"), IgnoreVerdict::Kept);
        assert_eq!(verdict(&matcher, "dist/app.min.js"), IgnoreVerdict::Kept);
    }

    #[test]
    fn pattern_with_a_dot_matches_exactly() {
        let matcher = IgnoreMatcher::parse(b"docs/README.md").expect("the pattern parses");
        assert_eq!(verdict(&matcher, "docs/README.md"), IgnoreVerdict::Ignored);
        assert_eq!(verdict(&matcher, "docs/README.md/x"), IgnoreVerdict::Kept);
    }

    #[test]
    fn trims_carriage_returns_and_surrounding_whitespace() {
        let matcher = IgnoreMatcher::parse(b"  third_party \r\nbuild\r\n").expect("lines parse");
        assert_eq!(verdict(&matcher, "third_party/x"), IgnoreVerdict::Ignored);
        assert_eq!(verdict(&matcher, "build/x"), IgnoreVerdict::Ignored);
    }

    #[test]
    fn any_matching_pattern_ignores_the_path() {
        let matcher = IgnoreMatcher::parse(b"a/\nb/\n").expect("lines parse");
        assert_eq!(verdict(&matcher, "a/x"), IgnoreVerdict::Ignored);
        assert_eq!(verdict(&matcher, "b/x"), IgnoreVerdict::Ignored);
        assert_eq!(verdict(&matcher, "c/x"), IgnoreVerdict::Kept);
    }

    #[test]
    fn invalid_glob_fails_the_parse() {
        assert_eq!(
            IgnoreMatcher::parse(b"ok/\n[\n").map(|_| ()),
            Err(IgnoreParseError::Glob(GlobError::UnexpectedEof))
        );
    }

    #[test]
    fn line_of_the_scanner_limit_fails_as_too_long() {
        let content = vec![b'a'; MAX_LINE];
        assert_eq!(
            IgnoreMatcher::parse(&content).map(|_| ()),
            Err(IgnoreParseError::TokenTooLong)
        );
    }

    #[test]
    fn line_just_below_the_scanner_limit_parses() {
        let mut content = vec![b'a'; MAX_LINE - 1];
        content.push(b'\n');
        let matcher = IgnoreMatcher::parse(&content).expect("the line fits");
        let mut path = "a".repeat(MAX_LINE - 1);
        path.push_str("/x");
        assert_eq!(verdict(&matcher, &path), IgnoreVerdict::Ignored);
    }

    #[test]
    fn too_long_comment_line_still_fails() {
        let mut content = b"#".to_vec();
        content.extend(vec![b'a'; MAX_LINE]);
        assert_eq!(
            IgnoreMatcher::parse(&content).map(|_| ()),
            Err(IgnoreParseError::TokenTooLong)
        );
    }
}
