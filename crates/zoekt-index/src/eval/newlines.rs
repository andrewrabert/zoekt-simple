//! Go's newlines helper (index/contentprovider.go): line lookups over the
//! sorted newline offsets of one document.

use crate::position::{ByteLen, ByteOffset, LineNumber};

/// A 1-based line number with Go's signed int arithmetic: subtracting the
/// number of context lines can go below 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct LineIndex(pub(crate) i64);

/// Go getLines: nil when the range is empty, otherwise a (possibly empty)
/// slice of the data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lines<'d> {
    Bytes(&'d [u8]),
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Newlines {
    locs: Vec<ByteOffset>,
    file_size: ByteLen,
}

impl Newlines {
    pub(crate) fn new(locs: Vec<ByteOffset>, file_size: ByteLen) -> Newlines {
        Newlines { locs, file_size }
    }

    /// The line containing the offset. An offset on the newline ending line
    /// M belongs to line M.
    pub(crate) fn at_offset(&self, offset: ByteOffset) -> LineNumber {
        let idx = self.locs.partition_point(|&loc| loc < offset);
        LineNumber(idx as u32 + 1)
    }

    /// The byte offset where the 1-based line starts, clamped to
    /// [0, file size].
    pub(crate) fn line_start(&self, line: LineIndex) -> ByteOffset {
        let start_idx = line.0 - 2;
        if start_idx < 0 {
            ByteOffset(0)
        } else if start_idx >= self.locs.len() as i64 {
            ByteOffset(self.file_size.0)
        } else {
            ByteOffset(self.locs[start_idx as usize].0 + 1)
        }
    }

    /// The inclusive line range that fully contains the byte range
    /// [start, end) (Go lineNumberCursor.offsetRangeToLineRange).
    pub(crate) fn line_range(
        &self,
        start: ByteOffset,
        end: ByteOffset,
    ) -> (LineNumber, LineNumber) {
        let first = self.at_offset(start);
        let clamped_end = ByteOffset(end.0.max(1) - 1);
        let last = self.at_offset(start.max(clamped_end));
        (first, last)
    }

    /// The lines [low, high) of data.
    pub(crate) fn lines<'d>(&self, data: &'d [u8], low: LineIndex, high: LineIndex) -> Lines<'d> {
        if low >= high {
            return Lines::Empty;
        }
        let start = self.line_start(low).0 as usize;
        let end = self.line_start(high).0 as usize;
        Lines::Bytes(&data[start..end])
    }
}

impl From<LineNumber> for LineIndex {
    fn from(line: LineNumber) -> LineIndex {
        LineIndex(i64::from(line.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "ab\ncd\n\nef": newlines at 2, 5 and 6; lines "ab", "cd", "", "ef".
    fn four_lines() -> Newlines {
        Newlines::new(
            vec![ByteOffset(2), ByteOffset(5), ByteOffset(6)],
            ByteLen(9),
        )
    }

    const DATA: &[u8] = b"ab\ncd\n\nef";

    #[test]
    fn offset_on_a_newline_belongs_to_the_line_it_ends() {
        let newlines = four_lines();
        assert_eq!(newlines.at_offset(ByteOffset(0)), LineNumber(1));
        assert_eq!(newlines.at_offset(ByteOffset(2)), LineNumber(1));
        assert_eq!(newlines.at_offset(ByteOffset(3)), LineNumber(2));
        assert_eq!(newlines.at_offset(ByteOffset(5)), LineNumber(2));
        assert_eq!(newlines.at_offset(ByteOffset(6)), LineNumber(3));
        assert_eq!(newlines.at_offset(ByteOffset(7)), LineNumber(4));
        assert_eq!(newlines.at_offset(ByteOffset(9)), LineNumber(4));
    }

    #[test]
    fn document_without_newlines_is_one_line() {
        let newlines = Newlines::new(Vec::new(), ByteLen(5));
        assert_eq!(newlines.at_offset(ByteOffset(0)), LineNumber(1));
        assert_eq!(newlines.at_offset(ByteOffset(5)), LineNumber(1));
        assert_eq!(newlines.line_start(LineIndex(1)), ByteOffset(0));
        assert_eq!(newlines.line_start(LineIndex(2)), ByteOffset(5));
    }

    #[test]
    fn line_start_follows_the_previous_newline() {
        let newlines = four_lines();
        assert_eq!(newlines.line_start(LineIndex(1)), ByteOffset(0));
        assert_eq!(newlines.line_start(LineIndex(2)), ByteOffset(3));
        assert_eq!(newlines.line_start(LineIndex(3)), ByteOffset(6));
        assert_eq!(newlines.line_start(LineIndex(4)), ByteOffset(7));
    }

    #[test]
    fn line_start_clamps_below_the_first_and_past_the_last_line() {
        let newlines = four_lines();
        assert_eq!(newlines.line_start(LineIndex(0)), ByteOffset(0));
        assert_eq!(newlines.line_start(LineIndex(-5)), ByteOffset(0));
        assert_eq!(newlines.line_start(LineIndex(5)), ByteOffset(9));
        assert_eq!(newlines.line_start(LineIndex(100)), ByteOffset(9));
    }

    #[test]
    fn line_range_of_a_match_within_one_line() {
        assert_eq!(
            four_lines().line_range(ByteOffset(3), ByteOffset(5)),
            (LineNumber(2), LineNumber(2))
        );
    }

    #[test]
    fn line_range_excludes_the_line_after_a_trailing_newline() {
        assert_eq!(
            four_lines().line_range(ByteOffset(0), ByteOffset(3)),
            (LineNumber(1), LineNumber(1))
        );
    }

    #[test]
    fn line_range_spans_every_line_the_match_crosses() {
        assert_eq!(
            four_lines().line_range(ByteOffset(1), ByteOffset(8)),
            (LineNumber(1), LineNumber(4))
        );
    }

    #[test]
    fn line_range_of_an_empty_match_is_its_own_line() {
        let newlines = four_lines();
        assert_eq!(
            newlines.line_range(ByteOffset(0), ByteOffset(0)),
            (LineNumber(1), LineNumber(1))
        );
        assert_eq!(
            newlines.line_range(ByteOffset(7), ByteOffset(7)),
            (LineNumber(4), LineNumber(4))
        );
    }

    #[test]
    fn lines_slice_whole_lines_with_their_newlines() {
        let newlines = four_lines();
        assert_eq!(
            newlines.lines(DATA, LineIndex(2), LineIndex(4)),
            Lines::Bytes(b"cd\n\n")
        );
        assert_eq!(
            newlines.lines(DATA, LineIndex(1), LineIndex(5)),
            Lines::Bytes(DATA)
        );
    }

    #[test]
    fn empty_or_inverted_line_ranges_are_empty() {
        let newlines = four_lines();
        assert_eq!(
            newlines.lines(DATA, LineIndex(2), LineIndex(2)),
            Lines::Empty
        );
        assert_eq!(
            newlines.lines(DATA, LineIndex(3), LineIndex(2)),
            Lines::Empty
        );
    }

    #[test]
    fn line_ranges_outside_the_document_are_present_but_empty() {
        let newlines = four_lines();
        assert_eq!(
            newlines.lines(DATA, LineIndex(-2), LineIndex(1)),
            Lines::Bytes(b"")
        );
        assert_eq!(
            newlines.lines(DATA, LineIndex(5), LineIndex(7)),
            Lines::Bytes(b"")
        );
    }

    #[test]
    fn line_index_from_line_number_keeps_the_number() {
        assert_eq!(LineIndex::from(LineNumber(42)), LineIndex(42));
    }
}
