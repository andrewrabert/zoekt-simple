use std::num::NonZeroUsize;

/// Raw file bytes read from a repository or a server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FileContent(Vec<u8>);

/// Go sliceLines' window: skip the first lines, then keep at most a limit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LineWindow {
    skip: usize,
    take: LineLimit,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum LineLimit {
    #[default]
    Unlimited,
    AtMost(NonZeroUsize),
}

impl FileContent {
    /// Go sliceLines: lines are `strings.SplitAfter(content, "\n")`, so the
    /// text after the last newline (possibly empty) counts as a line.
    pub(crate) fn window(self, window: LineWindow) -> FileContent {
        if window == LineWindow::default() {
            return self;
        }
        let mut lines: Vec<&[u8]> = Vec::new();
        let mut start = 0;
        for (index, &byte) in self.0.iter().enumerate() {
            if byte == b'\n' {
                lines.push(&self.0[start..=index]);
                start = index + 1;
            }
        }
        lines.push(&self.0[start..]);

        if window.skip > 0 {
            if window.skip >= lines.len() {
                return FileContent::default();
            }
            lines.drain(..window.skip);
        }
        if let LineLimit::AtMost(limit) = window.take
            && limit.get() < lines.len()
        {
            lines.truncate(limit.get());
        }
        FileContent(lines.concat())
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// The bytes as text, with each invalid UTF-8 byte replaced by U+FFFD,
    /// which is how Go writes a string holding invalid UTF-8 to JSON.
    pub(crate) fn to_text(&self) -> String {
        let mut text = String::with_capacity(self.0.len());
        let mut rest = self.0.as_slice();
        loop {
            match std::str::from_utf8(rest) {
                Ok(valid) => {
                    text.push_str(valid);
                    return text;
                }
                Err(err) => {
                    let (valid, after) = rest.split_at(err.valid_up_to());
                    text.push_str(std::str::from_utf8(valid).unwrap_or_default());
                    let invalid = err.error_len().unwrap_or(after.len());
                    text.extend(std::iter::repeat_n('\u{FFFD}', invalid));
                    rest = &after[invalid..];
                }
            }
        }
    }
}

impl LineWindow {
    /// Non-positive offsets and limits mean "none", as in Go.
    pub(crate) fn new(offset: i64, limit: i64) -> LineWindow {
        let skip = usize::try_from(offset).unwrap_or(0);
        let take = usize::try_from(limit)
            .ok()
            .and_then(NonZeroUsize::new)
            .map_or(LineLimit::Unlimited, LineLimit::AtMost);
        LineWindow { skip, take }
    }
}

impl From<Vec<u8>> for FileContent {
    fn from(bytes: Vec<u8>) -> FileContent {
        FileContent(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn windowed(content: &[u8], offset: i64, limit: i64) -> Vec<u8> {
        FileContent::from(content.to_vec())
            .window(LineWindow::new(offset, limit))
            .as_bytes()
            .to_vec()
    }

    #[test]
    fn default_window_keeps_the_whole_content() {
        assert_eq!(windowed(b"a\nb\nc", 0, 0), b"a\nb\nc");
        assert_eq!(windowed(b"", 0, 0), b"");
    }

    #[test]
    fn non_positive_offset_and_limit_mean_none() {
        assert_eq!(LineWindow::new(-3, -1), LineWindow::default());
        assert_eq!(LineWindow::new(0, 0), LineWindow::default());
        assert_eq!(windowed(b"a\nb\n", -2, -5), b"a\nb\n");
    }

    #[test]
    fn limit_keeps_the_first_lines_with_their_newlines() {
        assert_eq!(windowed(b"a\nb\nc\n", 0, 2), b"a\nb\n");
        assert_eq!(windowed(b"a\nb\nc", 0, 10), b"a\nb\nc");
    }

    #[test]
    fn offset_skips_leading_lines() {
        assert_eq!(windowed(b"a\nb\nc", 1, 0), b"b\nc");
        assert_eq!(windowed(b"a\nb\nc\nd\n", 1, 2), b"b\nc\n");
    }

    #[test]
    fn text_after_the_last_newline_counts_as_a_line() {
        // "a\nb\n" splits into "a\n", "b\n" and "".
        assert_eq!(windowed(b"a\nb\n", 2, 0), b"");
        assert_eq!(windowed(b"a\nb\n", 1, 0), b"b\n");
        assert_eq!(windowed(b"a\nb\n", 2, 1), b"");
    }

    #[test]
    fn offset_at_or_past_the_line_count_is_empty() {
        assert_eq!(windowed(b"a\nb", 2, 0), b"");
        assert_eq!(windowed(b"a\nb", 100, 5), b"");
        assert_eq!(windowed(b"", 1, 0), b"");
    }

    #[test]
    fn crlf_lines_keep_their_carriage_returns() {
        assert_eq!(windowed(b"a\r\nb\r\n", 1, 1), b"b\r\n");
    }

    #[test]
    fn valid_utf8_text_is_unchanged() {
        let content = FileContent::from("héllo wörld ✓\n".as_bytes().to_vec());
        assert_eq!(content.to_text(), "héllo wörld ✓\n");
    }

    #[test]
    fn each_invalid_utf8_byte_becomes_a_replacement_character() {
        let content = FileContent::from(b"a\xffb\xfe\xfdc".to_vec());
        assert_eq!(content.to_text(), "a\u{FFFD}b\u{FFFD}\u{FFFD}c");
    }

    #[test]
    fn truncated_multibyte_sequences_are_replaced() {
        // A three-byte sequence cut short in the middle and at the end.
        assert_eq!(
            FileContent::from(b"\xe2\x82x".to_vec()).to_text(),
            "\u{FFFD}\u{FFFD}x"
        );
        assert_eq!(
            FileContent::from(b"x\xe2\x82".to_vec()).to_text(),
            "x\u{FFFD}\u{FFFD}"
        );
    }
}
