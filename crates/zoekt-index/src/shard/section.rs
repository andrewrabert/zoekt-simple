//! Byte ranges of a shard file (Go simpleSection, compoundSection,
//! lazyCompoundSection).

use std::io;

use crate::corpus::CorpusOffset;
use crate::shard::load::LoadError;
use crate::shard::reader::ShardReader;
use crate::shard::writer::ShardWriter;

/// A range of bytes in the shard file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct SimpleSection {
    pub(crate) off: u32,
    pub(crate) sz: u32,
}

/// A range of bytes holding a list of variable-sized items, and the index of
/// their absolute start offsets.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct CompoundSection {
    pub(crate) data: SimpleSection,
    pub(crate) offsets: Vec<u32>,
    pub(crate) index: SimpleSection,
}

/// A compound section whose item offsets are not loaded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct LazyCompoundSection(pub(crate) CompoundSection);

/// How a section is encoded in the tagged table of contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SectionKind {
    Simple,
    Compound,
    CompoundLazy,
}

/// The items of a compound section as offsets relative to its data start,
/// plus the end of the last item.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct CompoundIndex {
    pub(super) data_start: u32,
    pub(super) bounds: Vec<u32>,
}

impl SimpleSection {
    pub(crate) fn read(reader: &mut ShardReader<'_>) -> Result<SimpleSection, LoadError> {
        let off = reader.u32()?;
        let sz = reader.u32()?;
        Ok(SimpleSection { off, sz })
    }

    pub(crate) fn write<W: io::Write>(&self, writer: &mut ShardWriter<W>) -> io::Result<()> {
        writer.u32(self.off)?;
        writer.u32(self.sz)
    }
}

impl CompoundSection {
    pub(crate) fn read(reader: &mut ShardReader<'_>) -> Result<CompoundSection, LoadError> {
        let data = SimpleSection::read(reader)?;
        let index = SimpleSection::read(reader)?;
        let offsets = reader.file().read_u32s(index)?;
        Ok(CompoundSection {
            data,
            offsets,
            index,
        })
    }

    pub(crate) fn write<W: io::Write>(&self, writer: &mut ShardWriter<W>) -> io::Result<()> {
        self.data.write(writer)?;
        self.index.write(writer)
    }

    /// The item offsets relative to the first one, plus a final entry for the
    /// end of the last item.
    pub(crate) fn relative_index(&self) -> Vec<u32> {
        let mut relative = Vec::with_capacity(self.offsets.len() + 1);
        if let Some(&first) = self.offsets.first() {
            relative.extend(self.offsets.iter().map(|offset| offset.wrapping_sub(first)));
            relative.push(self.data.sz);
        }
        relative
    }
}

impl LazyCompoundSection {
    /// Reads the data and index ranges, but not the offsets.
    pub(crate) fn read(reader: &mut ShardReader<'_>) -> Result<LazyCompoundSection, LoadError> {
        let data = SimpleSection::read(reader)?;
        let index = SimpleSection::read(reader)?;
        Ok(LazyCompoundSection(CompoundSection {
            data,
            offsets: Vec::new(),
            index,
        }))
    }
}

impl SectionKind {
    /// Moves past a section without keeping it. A compound section's index
    /// must still be inside the file.
    pub(crate) fn skip(self, reader: &mut ShardReader<'_>) -> Result<(), LoadError> {
        match self {
            SectionKind::Simple => {
                reader.u32()?;
                reader.u32()?;
            }
            SectionKind::Compound | SectionKind::CompoundLazy => {
                reader.u32()?;
                reader.u32()?;
                let index = SimpleSection::read(reader)?;
                reader.file().read(index)?;
            }
        }
        Ok(())
    }
}

impl TryFrom<u64> for SectionKind {
    type Error = LoadError;

    fn try_from(kind: u64) -> Result<SectionKind, LoadError> {
        match kind {
            0 => Ok(SectionKind::Simple),
            1 => Ok(SectionKind::Compound),
            2 => Ok(SectionKind::CompoundLazy),
            _ => Err(LoadError::UnknownSectionKind(kind)),
        }
    }
}

impl From<SectionKind> for u32 {
    fn from(kind: SectionKind) -> u32 {
        match kind {
            SectionKind::Simple => 0,
            SectionKind::Compound => 1,
            SectionKind::CompoundLazy => 2,
        }
    }
}

impl CompoundIndex {
    /// The range of item `index`.
    pub(crate) fn item(&self, index: u32) -> SimpleSection {
        let index = index as usize;
        let start = self.bounds[index];
        SimpleSection {
            off: self.data_start.wrapping_add(start),
            sz: self.bounds[index + 1].wrapping_sub(start),
        }
    }

    /// Where item `index` starts, relative to the data start.
    pub(crate) fn relative_start(&self, index: u32) -> CorpusOffset {
        CorpusOffset(self.bounds[index as usize])
    }

    /// The bytes from the start of item `start` to the start of item `end`.
    pub(crate) fn span(&self, start: u32, end: u32) -> u32 {
        self.bounds[end as usize].wrapping_sub(self.bounds[start as usize])
    }

    /// The number of bounds: one more than the number of items, or zero.
    pub(crate) fn len(&self) -> usize {
        self.bounds.len()
    }
}

impl From<&CompoundSection> for CompoundIndex {
    fn from(section: &CompoundSection) -> CompoundIndex {
        CompoundIndex {
            data_start: section.data.off,
            bounds: section.relative_index(),
        }
    }
}
