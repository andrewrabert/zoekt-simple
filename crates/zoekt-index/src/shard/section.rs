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

#[cfg(test)]
mod tests {
    use super::*;

    use std::io::Write as _;

    use crate::shard::file::IndexFile;

    fn mapped(bytes: &[u8]) -> (tempfile::NamedTempFile, IndexFile) {
        let mut temp = tempfile::NamedTempFile::new().expect("temp file");
        temp.write_all(bytes).expect("writes");
        let file = IndexFile::open(temp.path()).expect("maps");
        (temp, file)
    }

    /// Three items "ab", "", "cde" after one byte, then their descriptor.
    fn compound_file() -> (tempfile::NamedTempFile, IndexFile, CompoundSection, u32) {
        let mut writer = ShardWriter::new(Vec::new());
        writer.bytes(b"x").expect("writes");
        let section = writer
            .compound_section([&b"ab"[..], b"", b"cde"])
            .expect("writes");
        let descriptor = writer.simple_section(|w| section.write(w)).expect("writes");
        let (temp, file) = mapped(&writer.into_inner());
        (temp, file, section, descriptor.off)
    }

    #[test]
    fn simple_section_round_trips() {
        let mut writer = ShardWriter::new(Vec::new());
        SimpleSection { off: 7, sz: 300 }
            .write(&mut writer)
            .expect("writes");
        let bytes = writer.into_inner();
        assert_eq!(bytes, [0, 0, 0, 7, 0, 0, 1, 44]);
        let (_temp, file) = mapped(&bytes);
        assert_eq!(
            SimpleSection::read(&mut ShardReader::new(&file)).expect("reads"),
            SimpleSection { off: 7, sz: 300 }
        );
    }

    #[test]
    fn compound_section_round_trips_with_its_offsets() {
        let (_temp, file, section, at) = compound_file();
        let mut reader = ShardReader::new(&file);
        reader.seek(at);
        assert_eq!(CompoundSection::read(&mut reader).expect("reads"), section);
    }

    #[test]
    fn lazy_compound_section_skips_its_offsets() {
        let (_temp, file, section, at) = compound_file();
        let mut reader = ShardReader::new(&file);
        reader.seek(at);
        assert_eq!(
            LazyCompoundSection::read(&mut reader).expect("reads"),
            LazyCompoundSection(CompoundSection {
                offsets: Vec::new(),
                ..section
            })
        );
    }

    #[test]
    fn relative_index_ends_with_the_data_size() {
        let (_temp, _file, section, _) = compound_file();
        assert_eq!(section.relative_index(), [0, 2, 2, 5]);
        assert!(CompoundSection::default().relative_index().is_empty());
    }

    #[test]
    fn compound_index_addresses_items() {
        let (_temp, file, section, _) = compound_file();
        let index = CompoundIndex::from(&section);
        assert_eq!(index.len(), 4);
        assert_eq!(index.item(0), SimpleSection { off: 1, sz: 2 });
        assert_eq!(index.item(1), SimpleSection { off: 3, sz: 0 });
        assert_eq!(file.read(index.item(2)), Ok(&b"cde"[..]));
        assert_eq!(index.relative_start(2), CorpusOffset(2));
        assert_eq!(index.span(0, 3), 5);
        assert_eq!(index.span(1, 2), 0);
    }

    #[test]
    fn section_kinds_round_trip_through_their_codes() {
        for kind in [
            SectionKind::Simple,
            SectionKind::Compound,
            SectionKind::CompoundLazy,
        ] {
            assert_eq!(
                SectionKind::try_from(u64::from(u32::from(kind))).ok(),
                Some(kind)
            );
        }
        assert_eq!(u32::from(SectionKind::CompoundLazy), 2);
    }

    #[test]
    fn rejects_unknown_section_kinds() {
        assert!(matches!(
            SectionKind::try_from(3),
            Err(LoadError::UnknownSectionKind(3))
        ));
    }

    #[test]
    fn skips_simple_and_compound_sections() {
        let (_temp, file, _section, at) = compound_file();
        let mut reader = ShardReader::new(&file);
        reader.seek(at);
        SectionKind::Simple.skip(&mut reader).expect("skips");
        assert_eq!(reader.offset(), at + 8);
        reader.seek(at);
        SectionKind::Compound.skip(&mut reader).expect("skips");
        assert_eq!(reader.offset(), at + 16);
    }

    #[test]
    fn skipping_a_compound_section_checks_its_index() {
        let mut writer = ShardWriter::new(Vec::new());
        SimpleSection { off: 0, sz: 0 }
            .write(&mut writer)
            .expect("writes");
        SimpleSection { off: 0, sz: 99 }
            .write(&mut writer)
            .expect("writes");
        let (_temp, file) = mapped(&writer.into_inner());
        let mut reader = ShardReader::new(&file);
        assert!(matches!(
            SectionKind::CompoundLazy.skip(&mut reader),
            Err(LoadError::Read(_))
        ));
    }
}
