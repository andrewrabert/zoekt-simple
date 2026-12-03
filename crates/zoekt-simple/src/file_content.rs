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
