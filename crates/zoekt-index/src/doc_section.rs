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
