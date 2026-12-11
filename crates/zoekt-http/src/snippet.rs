use std::borrow::Cow;

/// Raw content bytes shown on a page: a line, a fragment of one, or context lines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Snippet(Vec<u8>);

/// Which side of the matched line a context snippet is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContextSide {
    Before,
    After,
}

/// One context line with its line number (Go lineMatch).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NumberedLine<'a> {
    pub(crate) line_num: i64,
    pub(crate) content: &'a [u8],
}

impl Snippet {
    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Go Funcmap LimitPre: keeps the last limit bytes of a long prefix.
    pub(crate) fn limit_pre(&self, limit: usize) -> Cow<'_, [u8]> {
        let pre = self.as_bytes();
        if pre.len() < limit {
            return Cow::Borrowed(pre);
        }
        let skipped = pre.len() - limit;
        let mut out = format!("...({skipped} bytes skipped)...").into_bytes();
        out.extend_from_slice(&pre[skipped..]);
        Cow::Owned(out)
    }

    /// Go Funcmap LimitPost applied to TrimTrailingNewline: drops one trailing
    /// newline, then keeps the first limit bytes of a long suffix.
    pub(crate) fn trimmed_limit_post(&self, limit: usize) -> Cow<'_, [u8]> {
        let post = self
            .as_bytes()
            .strip_suffix(b"\n")
            .unwrap_or(self.as_bytes());
        if post.len() < limit {
            return Cow::Borrowed(post);
        }
        let mut out = post[..limit].to_vec();
        out.extend_from_slice(format!("...({} bytes skipped)...", post.len() - limit).as_bytes());
        Cow::Owned(out)
    }

    /// Go AddLineNumbers: splits the context into lines (ignoring one trailing
    /// newline) and numbers them relative to the matched line.
    pub(crate) fn numbered_lines(
        &self,
        line: zoekt_index::LineNumber,
        side: ContextSide,
    ) -> Vec<NumberedLine<'_>> {
        if self.0.is_empty() {
            return Vec::new();
        }
        let content = self
            .as_bytes()
            .strip_suffix(b"\n")
            .unwrap_or(self.as_bytes());
        let lines: Vec<&[u8]> = content.split(|&b| b == b'\n').collect();
        let count = i64::try_from(lines.len()).unwrap_or(i64::MAX);
        let line = i64::from(line.0);
        lines
            .into_iter()
            .zip(0_i64..)
            .map(|(content, i)| NumberedLine {
                line_num: match side {
                    ContextSide::Before => line - count + i,
                    ContextSide::After => line + i + 1,
                },
                content,
            })
            .collect()
    }
}

impl From<&[u8]> for Snippet {
    fn from(bytes: &[u8]) -> Snippet {
        Snippet(bytes.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zoekt_index::LineNumber;

    fn snippet(text: &str) -> Snippet {
        Snippet::from(text.as_bytes())
    }

    fn numbered(lines: &[NumberedLine<'_>]) -> Vec<(i64, String)> {
        lines
            .iter()
            .map(|line| {
                (
                    line.line_num,
                    String::from_utf8(line.content.to_vec()).unwrap(),
                )
            })
            .collect()
    }

    #[test]
    fn short_prefix_is_kept_whole() {
        assert_eq!(snippet("abc").limit_pre(4).as_ref(), b"abc");
    }

    #[test]
    fn long_prefix_keeps_its_last_bytes() {
        assert_eq!(
            snippet("abcdefgh").limit_pre(3).as_ref(),
            b"...(5 bytes skipped)...fgh"
        );
    }

    #[test]
    fn prefix_of_exactly_the_limit_reports_zero_skipped() {
        assert_eq!(
            snippet("abc").limit_pre(3).as_ref(),
            b"...(0 bytes skipped)...abc"
        );
    }

    #[test]
    fn short_suffix_loses_one_trailing_newline() {
        assert_eq!(snippet("abc\n").trimmed_limit_post(10).as_ref(), b"abc");
        assert_eq!(snippet("abc\n\n").trimmed_limit_post(10).as_ref(), b"abc\n");
    }

    #[test]
    fn long_suffix_keeps_its_first_bytes() {
        assert_eq!(
            snippet("abcdefgh\n").trimmed_limit_post(3).as_ref(),
            b"abc...(5 bytes skipped)..."
        );
    }

    #[test]
    fn empty_context_has_no_lines() {
        assert!(
            Snippet::default()
                .numbered_lines(LineNumber(5), ContextSide::Before)
                .is_empty()
        );
    }

    #[test]
    fn before_context_counts_up_to_the_matched_line() {
        let context = snippet("one\ntwo\n");
        assert_eq!(
            numbered(&context.numbered_lines(LineNumber(10), ContextSide::Before)),
            [(8, "one".to_owned()), (9, "two".to_owned())]
        );
    }

    #[test]
    fn after_context_counts_from_the_matched_line() {
        let context = snippet("one\ntwo");
        assert_eq!(
            numbered(&context.numbered_lines(LineNumber(10), ContextSide::After)),
            [(11, "one".to_owned()), (12, "two".to_owned())]
        );
    }

    #[test]
    fn lone_newline_is_one_empty_line() {
        let context = snippet("\n");
        assert_eq!(
            numbered(&context.numbered_lines(LineNumber(3), ContextSide::After)),
            [(4, String::new())]
        );
    }

    #[test]
    fn exposes_its_bytes() {
        assert_eq!(snippet("x\u{0}y").as_bytes(), b"x\0y");
    }
}
