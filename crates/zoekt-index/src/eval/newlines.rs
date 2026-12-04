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
