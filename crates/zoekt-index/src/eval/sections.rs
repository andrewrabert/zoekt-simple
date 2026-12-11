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

#[cfg(test)]
mod tests {
    use super::*;

    fn sections(bounds: &[(u32, u32)]) -> DocSections {
        DocSections::from(
            bounds
                .iter()
                .map(|&(start, end)| ByteSection {
                    start: ByteOffset(start),
                    end: ByteOffset(end),
                })
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn match_inside_one_section_picks_it() {
        let secs = sections(&[(0, 10), (10, 20), (30, 34)]);
        assert_eq!(
            secs.max_overlapping(ByteOffset(5), ByteLen(2)),
            SectionOverlap::Section(SectionIndex(0))
        );
        assert_eq!(
            secs.max_overlapping(ByteOffset(31), ByteLen(1)),
            SectionOverlap::Section(SectionIndex(2))
        );
    }

    #[test]
    fn match_covering_a_whole_section_picks_it() {
        let secs = sections(&[(0, 10), (10, 20), (30, 34)]);
        assert_eq!(
            secs.max_overlapping(ByteOffset(28), ByteLen(10)),
            SectionOverlap::Section(SectionIndex(2))
        );
    }

    #[test]
    fn match_between_or_after_sections_is_outside() {
        let secs = sections(&[(0, 10), (10, 20), (30, 34)]);
        assert_eq!(
            secs.max_overlapping(ByteOffset(20), ByteLen(5)),
            SectionOverlap::Outside
        );
        assert_eq!(
            secs.max_overlapping(ByteOffset(40), ByteLen(1)),
            SectionOverlap::Outside
        );
    }

    #[test]
    fn document_without_sections_is_outside() {
        assert_eq!(
            DocSections::default().max_overlapping(ByteOffset(0), ByteLen(3)),
            SectionOverlap::Outside
        );
    }

    #[test]
    fn match_straddling_two_sections_picks_the_larger_relative_overlap() {
        let secs = sections(&[(0, 10), (10, 20)]);
        assert_eq!(
            secs.max_overlapping(ByteOffset(8), ByteLen(8)),
            SectionOverlap::Section(SectionIndex(1))
        );
    }

    #[test]
    fn equal_relative_overlap_picks_the_first_section() {
        let secs = sections(&[(0, 10), (10, 20)]);
        assert_eq!(
            secs.max_overlapping(ByteOffset(8), ByteLen(4)),
            SectionOverlap::Section(SectionIndex(0))
        );
    }

    #[test]
    fn overlap_is_relative_to_section_size() {
        // 2 of 10 bytes of the first section, 2 of 2 bytes of the second.
        let secs = sections(&[(0, 10), (10, 12), (12, 100)]);
        assert_eq!(
            secs.max_overlapping(ByteOffset(8), ByteLen(10)),
            SectionOverlap::Section(SectionIndex(1))
        );
    }

    #[test]
    fn empty_match_or_empty_section_does_not_overlap() {
        assert_eq!(
            sections(&[(0, 10)]).max_overlapping(ByteOffset(5), ByteLen(0)),
            SectionOverlap::Outside
        );
        assert_eq!(
            sections(&[(5, 5)]).max_overlapping(ByteOffset(4), ByteLen(2)),
            SectionOverlap::Outside
        );
    }

    #[test]
    fn get_and_as_slice_expose_the_sections_in_order() {
        let secs = sections(&[(1, 3), (4, 9)]);
        assert_eq!(
            secs.get(SectionIndex(1)),
            ByteSection {
                start: ByteOffset(4),
                end: ByteOffset(9)
            }
        );
        assert_eq!(secs.as_slice().len(), 2);
        assert_eq!(secs.as_slice()[0].end, ByteOffset(3));
    }

    #[test]
    fn clip_slices_the_section_from_the_data() {
        let section = ByteSection {
            start: ByteOffset(2),
            end: ByteOffset(5),
        };
        assert_eq!(section.clip(b"abcdef"), b"cde");
    }

    #[test]
    fn clip_cuts_a_section_running_past_the_data() {
        let section = ByteSection {
            start: ByteOffset(4),
            end: ByteOffset(10),
        };
        assert_eq!(section.clip(b"abcdef"), b"ef");
    }

    #[test]
    fn clip_of_a_section_starting_at_or_past_the_end_is_empty() {
        for start in [6, 10] {
            let section = ByteSection {
                start: ByteOffset(start),
                end: ByteOffset(start + 2),
            };
            assert_eq!(section.clip(b"abcdef"), b"");
        }
    }
}
