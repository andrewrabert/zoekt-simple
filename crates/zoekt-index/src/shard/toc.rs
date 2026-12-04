//! The table of contents of a shard (Go indexTOC, writeTOC, readTOCSections).

use std::io;

use crate::shard::file::IndexFile;
use crate::shard::load::LoadError;
use crate::shard::reader::ShardReader;
use crate::shard::section::{CompoundSection, LazyCompoundSection, SectionKind, SimpleSection};
use crate::shard::writer::ShardWriter;

/// The sections of one corpus (content or file names) used for ngram search.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct PostingSections {
    pub(crate) ngram_text: SimpleSection,
    pub(crate) postings: CompoundSection,
    pub(crate) rune_offsets: SimpleSection,
    pub(crate) end_runes: SimpleSection,
}

/// Where every section of a shard is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Toc {
    pub(crate) metadata: SimpleSection,
    pub(crate) repo_metadata: SimpleSection,
    pub(crate) file_contents: CompoundSection,
    pub(crate) file_names: CompoundSection,
    pub(crate) file_sections: CompoundSection,
    pub(crate) file_end_symbol: SimpleSection,
    pub(crate) symbol_map: LazyCompoundSection,
    pub(crate) symbol_kind_map: CompoundSection,
    pub(crate) symbol_metadata: SimpleSection,
    pub(crate) newlines: CompoundSection,
    pub(crate) content: PostingSections,
    pub(crate) names: PostingSections,
    pub(crate) branch_masks: SimpleSection,
    pub(crate) sub_repos: SimpleSection,
    pub(crate) content_checksums: SimpleSection,
    pub(crate) languages: SimpleSection,
    pub(crate) categories: SimpleSection,
    pub(crate) rune_doc_sections: SimpleSection,
    pub(crate) repos: SimpleSection,
    pub(crate) repo_ids_bitmap: SimpleSection,
}

/// Which sections to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TocSelection {
    All,
    Metadata,
}

/// The tag of a section in the tagged table of contents, in Go's
/// sectionsTaggedList order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum SectionTag {
    MetaData,
    RepoMetaData,
    FileContents,
    FileNames,
    FileSections,
    FileEndSymbol,
    SymbolMap,
    SymbolKindMap,
    SymbolMetaData,
    Newlines,
    NgramText,
    Postings,
    NameNgramText,
    NamePostings,
    BranchMasks,
    SubRepos,
    RuneOffsets,
    NameRuneOffsets,
    FileEndRunes,
    NameEndRunes,
    ContentChecksums,
    Languages,
    Categories,
    RuneDocSections,
    Repos,
    ReposIdsBitmap,
    NameBloom,
    ContentBloom,
    Ranks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TagLookup {
    Known(SectionTag),
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SectionUse {
    Read,
    Skip,
}

/// Where a section read from the table of contents goes.
#[derive(Debug)]
enum SectionSlot<'a> {
    Simple(&'a mut SimpleSection),
    Compound(&'a mut CompoundSection),
    Lazy(&'a mut LazyCompoundSection),
    /// Sections that are no longer written with content (the bloom filters
    /// and ranks): written empty, read and dropped.
    Discard,
}

impl Toc {
    /// Reads the table of contents at the end of the file: the tagged format
    /// (section count 0), or the legacy fixed list.
    pub(crate) fn read(file: &IndexFile, selection: TocSelection) -> Result<Toc, LoadError> {
        let mut toc = Toc::default();
        let mut reader = ShardReader::new(file);
        reader.seek(file.size().wrapping_sub(8));
        let toc_section = SimpleSection::read(&mut reader)?;
        reader.seek(toc_section.off);
        let section_count = reader.u32()?;

        if section_count == 0 {
            let end = toc_section.off.wrapping_add(toc_section.sz);
            while reader.offset() < end {
                let tag = reader.str()?;
                let kind = reader.varint()?;
                match SectionTag::from_tag(tag) {
                    TagLookup::Known(section) if u64::from(u32::from(section.kind())) == kind => {
                        match section.usage(selection) {
                            SectionUse::Read => toc.slot(section).read(&mut reader)?,
                            SectionUse::Skip => section.kind().skip(&mut reader)?,
                        }
                    }
                    TagLookup::Known(_) | TagLookup::Unknown => {
                        // Probably a newer index: skip what we don't recognize.
                        tracing::info!(
                            section = %String::from_utf8_lossy(tag),
                            "encountered unrecognized index section, skipping over it"
                        );
                        SectionKind::try_from(kind)?.skip(&mut reader)?;
                    }
                }
            }
        } else {
            let tags: &[SectionTag] = if section_count as usize == SectionTag::LEGACY.len() {
                &SectionTag::LEGACY
            } else {
                &SectionTag::LEGACY_NEXT
            };
            if tags.len() != section_count as usize {
                return Err(LoadError::SectionCount {
                    got: section_count,
                    want: tags.len(),
                });
            }
            for &tag in tags {
                toc.slot(tag).read(&mut reader)?;
            }
        }
        Ok(toc)
    }

    /// Writes the tagged table of contents: a 0 section count, then each
    /// section's tag, kind and ranges.
    pub(crate) fn write<W: io::Write>(&self, writer: &mut ShardWriter<W>) -> io::Result<()> {
        writer.u32(0)?;
        let mut toc = self.clone();
        for tag in SectionTag::ALL {
            writer.string(tag.as_str())?;
            let slot = toc.slot(tag);
            writer.varint(u32::from(slot.kind()))?;
            slot.write(writer)?;
        }
        Ok(())
    }

    fn slot(&mut self, tag: SectionTag) -> SectionSlot<'_> {
        match tag {
            SectionTag::MetaData => SectionSlot::Simple(&mut self.metadata),
            SectionTag::RepoMetaData => SectionSlot::Simple(&mut self.repo_metadata),
            SectionTag::FileContents => SectionSlot::Compound(&mut self.file_contents),
            SectionTag::FileNames => SectionSlot::Compound(&mut self.file_names),
            SectionTag::FileSections => SectionSlot::Compound(&mut self.file_sections),
            SectionTag::FileEndSymbol => SectionSlot::Simple(&mut self.file_end_symbol),
            SectionTag::SymbolMap => SectionSlot::Lazy(&mut self.symbol_map),
            SectionTag::SymbolKindMap => SectionSlot::Compound(&mut self.symbol_kind_map),
            SectionTag::SymbolMetaData => SectionSlot::Simple(&mut self.symbol_metadata),
            SectionTag::Newlines => SectionSlot::Compound(&mut self.newlines),
            SectionTag::NgramText => SectionSlot::Simple(&mut self.content.ngram_text),
            SectionTag::Postings => SectionSlot::Compound(&mut self.content.postings),
            SectionTag::NameNgramText => SectionSlot::Simple(&mut self.names.ngram_text),
            SectionTag::NamePostings => SectionSlot::Compound(&mut self.names.postings),
            SectionTag::BranchMasks => SectionSlot::Simple(&mut self.branch_masks),
            SectionTag::SubRepos => SectionSlot::Simple(&mut self.sub_repos),
            SectionTag::RuneOffsets => SectionSlot::Simple(&mut self.content.rune_offsets),
            SectionTag::NameRuneOffsets => SectionSlot::Simple(&mut self.names.rune_offsets),
            SectionTag::FileEndRunes => SectionSlot::Simple(&mut self.content.end_runes),
            SectionTag::NameEndRunes => SectionSlot::Simple(&mut self.names.end_runes),
            SectionTag::ContentChecksums => SectionSlot::Simple(&mut self.content_checksums),
            SectionTag::Languages => SectionSlot::Simple(&mut self.languages),
            SectionTag::Categories => SectionSlot::Simple(&mut self.categories),
            SectionTag::RuneDocSections => SectionSlot::Simple(&mut self.rune_doc_sections),
            SectionTag::Repos => SectionSlot::Simple(&mut self.repos),
            SectionTag::ReposIdsBitmap => SectionSlot::Simple(&mut self.repo_ids_bitmap),
            SectionTag::NameBloom | SectionTag::ContentBloom | SectionTag::Ranks => {
                SectionSlot::Discard
            }
        }
    }
}

impl SectionTag {
    /// Every tag, in the order they are written.
    const ALL: [SectionTag; 29] = [
        SectionTag::MetaData,
        SectionTag::RepoMetaData,
        SectionTag::FileContents,
        SectionTag::FileNames,
        SectionTag::FileSections,
        SectionTag::FileEndSymbol,
        SectionTag::SymbolMap,
        SectionTag::SymbolKindMap,
        SectionTag::SymbolMetaData,
        SectionTag::Newlines,
        SectionTag::NgramText,
        SectionTag::Postings,
        SectionTag::NameNgramText,
        SectionTag::NamePostings,
        SectionTag::BranchMasks,
        SectionTag::SubRepos,
        SectionTag::RuneOffsets,
        SectionTag::NameRuneOffsets,
        SectionTag::FileEndRunes,
        SectionTag::NameEndRunes,
        SectionTag::ContentChecksums,
        SectionTag::Languages,
        SectionTag::Categories,
        SectionTag::RuneDocSections,
        SectionTag::Repos,
        SectionTag::ReposIdsBitmap,
        SectionTag::NameBloom,
        SectionTag::ContentBloom,
        SectionTag::Ranks,
    ];

    /// The untagged table of contents of format 16 (Go indexTOC.sections).
    const LEGACY: [SectionTag; 23] = [
        SectionTag::MetaData,
        SectionTag::RepoMetaData,
        SectionTag::FileContents,
        SectionTag::FileNames,
        SectionTag::FileSections,
        SectionTag::FileEndSymbol,
        SectionTag::SymbolMap,
        SectionTag::SymbolKindMap,
        SectionTag::SymbolMetaData,
        SectionTag::Newlines,
        SectionTag::NgramText,
        SectionTag::Postings,
        SectionTag::NameNgramText,
        SectionTag::NamePostings,
        SectionTag::BranchMasks,
        SectionTag::SubRepos,
        SectionTag::RuneOffsets,
        SectionTag::NameRuneOffsets,
        SectionTag::FileEndRunes,
        SectionTag::NameEndRunes,
        SectionTag::ContentChecksums,
        SectionTag::Languages,
        SectionTag::RuneDocSections,
    ];

    /// The untagged table of contents of format 17 (Go sectionsNext).
    const LEGACY_NEXT: [SectionTag; 24] = [
        SectionTag::MetaData,
        SectionTag::RepoMetaData,
        SectionTag::FileContents,
        SectionTag::FileNames,
        SectionTag::FileSections,
        SectionTag::FileEndSymbol,
        SectionTag::SymbolMap,
        SectionTag::SymbolKindMap,
        SectionTag::SymbolMetaData,
        SectionTag::Newlines,
        SectionTag::NgramText,
        SectionTag::Postings,
        SectionTag::NameNgramText,
        SectionTag::NamePostings,
        SectionTag::BranchMasks,
        SectionTag::SubRepos,
        SectionTag::RuneOffsets,
        SectionTag::NameRuneOffsets,
        SectionTag::FileEndRunes,
        SectionTag::NameEndRunes,
        SectionTag::ContentChecksums,
        SectionTag::Languages,
        SectionTag::RuneDocSections,
        SectionTag::Repos,
    ];

    pub(crate) fn from_tag(tag: &[u8]) -> TagLookup {
        SectionTag::ALL
            .into_iter()
            .find(|section| section.as_str().as_bytes() == tag)
            .map_or(TagLookup::Unknown, TagLookup::Known)
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            SectionTag::MetaData => "metaData",
            SectionTag::RepoMetaData => "repoMetaData",
            SectionTag::FileContents => "fileContents",
            SectionTag::FileNames => "fileNames",
            SectionTag::FileSections => "fileSections",
            SectionTag::FileEndSymbol => "fileEndSymbol",
            SectionTag::SymbolMap => "symbolMap",
            SectionTag::SymbolKindMap => "symbolKindMap",
            SectionTag::SymbolMetaData => "symbolMetaData",
            SectionTag::Newlines => "newlines",
            SectionTag::NgramText => "ngramText",
            SectionTag::Postings => "postings",
            SectionTag::NameNgramText => "nameNgramText",
            SectionTag::NamePostings => "namePostings",
            SectionTag::BranchMasks => "branchMasks",
            SectionTag::SubRepos => "subRepos",
            SectionTag::RuneOffsets => "runeOffsets",
            SectionTag::NameRuneOffsets => "nameRuneOffsets",
            SectionTag::FileEndRunes => "fileEndRunes",
            SectionTag::NameEndRunes => "nameEndRunes",
            SectionTag::ContentChecksums => "contentChecksums",
            SectionTag::Languages => "languages",
            SectionTag::Categories => "categories",
            SectionTag::RuneDocSections => "runeDocSections",
            SectionTag::Repos => "repos",
            SectionTag::ReposIdsBitmap => "reposIDsBitmap",
            SectionTag::NameBloom => "nameBloom",
            SectionTag::ContentBloom => "contentBloom",
            SectionTag::Ranks => "ranks",
        }
    }

    pub(crate) fn kind(self) -> SectionKind {
        match self {
            SectionTag::SymbolMap => SectionKind::CompoundLazy,
            SectionTag::FileContents
            | SectionTag::FileNames
            | SectionTag::FileSections
            | SectionTag::SymbolKindMap
            | SectionTag::Newlines
            | SectionTag::Postings
            | SectionTag::NamePostings => SectionKind::Compound,
            _ => SectionKind::Simple,
        }
    }

    /// Metadata reads only need the two metadata sections.
    pub(crate) fn usage(self, selection: TocSelection) -> SectionUse {
        match (selection, self) {
            (TocSelection::All, _)
            | (TocSelection::Metadata, SectionTag::MetaData | SectionTag::RepoMetaData) => {
                SectionUse::Read
            }
            (TocSelection::Metadata, _) => SectionUse::Skip,
        }
    }
}

impl SectionSlot<'_> {
    fn kind(&self) -> SectionKind {
        match self {
            SectionSlot::Simple(_) | SectionSlot::Discard => SectionKind::Simple,
            SectionSlot::Compound(_) => SectionKind::Compound,
            SectionSlot::Lazy(_) => SectionKind::CompoundLazy,
        }
    }

    fn read(self, reader: &mut ShardReader<'_>) -> Result<(), LoadError> {
        match self {
            SectionSlot::Simple(section) => *section = SimpleSection::read(reader)?,
            SectionSlot::Compound(section) => *section = CompoundSection::read(reader)?,
            SectionSlot::Lazy(section) => *section = LazyCompoundSection::read(reader)?,
            SectionSlot::Discard => {
                SimpleSection::read(reader)?;
            }
        }
        Ok(())
    }

    fn write<W: io::Write>(self, writer: &mut ShardWriter<W>) -> io::Result<()> {
        match self {
            SectionSlot::Simple(section) => section.write(writer),
            SectionSlot::Compound(section) => section.write(writer),
            SectionSlot::Lazy(section) => section.0.write(writer),
            SectionSlot::Discard => SimpleSection::default().write(writer),
        }
    }
}
