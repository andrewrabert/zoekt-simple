//! Symbol sections of a document (Go `DocumentSection`).

use crate::corpus::RuneOffset;
use crate::position::ByteOffset;
use crate::shard::deltas::{CorruptVarint, SizedDeltas};

/// A section of a document in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(crate) struct ByteSection {
    pub(crate) start: ByteOffset,
    pub(crate) end: ByteOffset,
}

/// A section of a corpus in runes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(crate) struct RuneSection {
    pub(crate) start: RuneOffset,
    pub(crate) end: RuneOffset,
}

impl ByteSection {
    /// Go `unmarshalDocSections`: sized deltas holding start/end pairs.
    pub(crate) fn decode_all(encoded: &[u8]) -> Result<Vec<ByteSection>, CorruptVarint> {
        Ok(Self::pairs(encoded)?
            .into_iter()
            .map(|[start, end]| ByteSection {
                start: ByteOffset(start),
                end: ByteOffset(end),
            })
            .collect())
    }

    /// The start/end pairs of a sized-delta list. A missing end is a
    /// truncated varint, as in Go's inlined decoder.
    fn pairs(encoded: &[u8]) -> Result<Vec<[u32; 2]>, CorruptVarint> {
        let offsets = SizedDeltas::decode(encoded)?;
        if offsets.len() % 2 != 0 {
            return Err(CorruptVarint);
        }
        Ok(offsets
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| [pair[0], pair[1]])
            .collect())
    }
}

impl RuneSection {
    /// Go `unmarshalDocSections` on the rune document sections.
    pub(crate) fn decode_all(encoded: &[u8]) -> Result<Vec<RuneSection>, CorruptVarint> {
        Ok(ByteSection::pairs(encoded)?
            .into_iter()
            .map(|[start, end]| RuneSection {
                start: RuneOffset(start),
                end: RuneOffset(end),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_byte_sections_from_start_end_pairs() {
        let sections = [
            ByteSection {
                start: ByteOffset(3),
                end: ByteOffset(7),
            },
            ByteSection {
                start: ByteOffset(10),
                end: ByteOffset(300),
            },
        ];
        let encoded = SizedDeltas::from(&sections[..]);
        assert_eq!(
            ByteSection::decode_all(encoded.as_ref()),
            Ok(sections.to_vec())
        );
    }

    #[test]
    fn decodes_rune_sections_from_start_end_pairs() {
        let sections = [RuneSection {
            start: RuneOffset(0),
            end: RuneOffset(5),
        }];
        let encoded = SizedDeltas::from(&sections[..]);
        assert_eq!(
            RuneSection::decode_all(encoded.as_ref()),
            Ok(sections.to_vec())
        );
    }

    #[test]
    fn decodes_empty_list_to_no_sections() {
        assert_eq!(ByteSection::decode_all(&[0]), Ok(Vec::new()));
        assert_eq!(ByteSection::decode_all(&[]), Ok(Vec::new()));
    }

    #[test]
    fn rejects_a_start_without_an_end() {
        let encoded = SizedDeltas::from(&[1_u32, 2, 3][..]);
        assert_eq!(
            ByteSection::decode_all(encoded.as_ref()),
            Err(CorruptVarint)
        );
        assert_eq!(
            RuneSection::decode_all(encoded.as_ref()),
            Err(CorruptVarint)
        );
    }

    #[test]
    fn rejects_truncated_varint() {
        assert_eq!(ByteSection::decode_all(&[2, 0x80]), Err(CorruptVarint));
    }
}
