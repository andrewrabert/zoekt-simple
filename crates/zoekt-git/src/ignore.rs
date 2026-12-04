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
