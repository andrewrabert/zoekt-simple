//! Per-document symbol sections (Go findMaxOverlappingSection and
//! sectionSlice in index/contentprovider.go).

use crate::doc_section::ByteSection;
use crate::eval::candidate::SectionIndex;
use crate::position::{ByteLen, ByteOffset};

/// The section a match overlaps most, relative to the section's size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SectionOverlap {
    Section(SectionIndex),
    Outside,
}

/// The symbol sections of one document, sorted by start and non-overlapping.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct DocSections(Vec<ByteSection>);

impl DocSections {
    pub(crate) fn as_slice(&self) -> &[ByteSection] {
        &self.0
    }

    pub(crate) fn get(&self, index: SectionIndex) -> ByteSection {
        self.0[index.0 as usize]
    }

    /// The section that overlaps [offset, offset+len) the most, relative to
    /// the section's size. The first one wins a tie.
    pub(crate) fn max_overlapping(&self, offset: ByteOffset, len: ByteLen) -> SectionOverlap {
        let secs = &self.0;
        let start = offset.0;
        let end = offset.0.wrapping_add(len.0);

        let j = secs.partition_point(|sec| sec.end.0 <= start);
        if j == secs.len() || secs[j].start.0 >= end {
            return SectionOverlap::Outside;
        }

        let rel_overlap = |j: usize| -> f64 {
            let sec = secs[j];
            let size = sec.end.0.wrapping_sub(sec.start.0);
            if size == 0 {
                return 0.0;
            }
            let overlap = sec.end.0.min(end).wrapping_sub(sec.start.0.max(start));
            f64::from(overlap) / f64::from(size)
        };
        let overlap_found = |j: usize, overlap: f64| {
            if overlap > 0.0 {
                SectionOverlap::Section(SectionIndex(j as u32))
            } else {
                SectionOverlap::Outside
            }
        };

        let ol1 = rel_overlap(j);
        let whole = ol1 == 1.0 || (ol1 - 1.0).abs() < 1e-9;
        if whole || j == secs.len() - 1 || secs[j + 1].start.0 >= end {
            return overlap_found(j, ol1);
        }

        // [offset, end) overlaps at least two sections. A third can only
        // overlap if the second is covered completely, so only the second
        // has to be compared with the first.
        let ol2 = rel_overlap(j + 1);
        if ol2 > ol1 {
            return overlap_found(j + 1, ol2);
        }
        overlap_found(j, ol1)
    }
}

impl From<Vec<ByteSection>> for DocSections {
    fn from(sections: Vec<ByteSection>) -> DocSections {
        DocSections(sections)
    }
}

impl ByteSection {
    /// data[start:end] with start and end clipped to the data (Go
    /// sectionSlice).
    pub(crate) fn clip(self, data: &[u8]) -> &[u8] {
        let len = data.len() as u32;
        if self.start.0 >= len {
            return &[];
        }
        let end = self.end.0.min(len);
        &data[self.start.0 as usize..end as usize]
    }
}
