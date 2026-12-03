//! Serializes a shard (Go ShardBuilder.Write).

use std::io::{self, BufWriter, Write};

use crate::go_json::GoJsonFormatter;
use crate::metadata::{ContentCharset, IndexMetadata, ZoektVersion};
use crate::shard::deltas::SizedDeltas;
use crate::shard::json::{IndexMetadataJson, RepositoryJson};
use crate::shard::section::SimpleSection;
use crate::shard::shard_builder::{ShardBuildError, ShardBuilder};
use crate::shard::toc::Toc;
use crate::shard::writer::ShardWriter;
use crate::shard::{FEATURE_VERSION, INDEX_FORMAT_VERSION, WRITE_MIN_FEATURE_VERSION};

/// Go bufio.NewWriterSize(out, 1<<20).
const WRITE_BUFFER_SIZE: usize = 1 << 20;

impl ShardBuilder {
    /// Writes the shard in Go's section order, then the table of contents
    /// and its location.
    pub(crate) fn write<W: Write>(&self, out: W) -> Result<(), ShardBuildError> {
        let mut writer = ShardWriter::new(BufWriter::with_capacity(WRITE_BUFFER_SIZE, out));
        let mut toc = Toc {
            file_contents: writer.compound_section(&self.contents)?,
            ..Toc::default()
        };
        toc.newlines = writer.compound_section(self.contents.iter().map(|content| {
            let newlines: Vec<u32> = memchr::memchr_iter(b'\n', content)
                .map(|index| index as u32)
                .collect();
            SizedDeltas::from(newlines.as_slice())
        }))?;
        toc.file_end_symbol = writer.simple_section(|writer| {
            self.file_end_symbol
                .iter()
                .try_for_each(|&end| writer.u32(end))
        })?;

        toc.symbol_map.0 = writer.compound_section(
            self.symbol_names
                .in_id_order()
                .into_iter()
                .map(str::as_bytes),
        )?;
        toc.symbol_kind_map = writer.compound_section(
            self.symbol_kinds
                .in_id_order()
                .into_iter()
                .map(str::as_bytes),
        )?;
        toc.symbol_metadata = writer.simple_section(|writer| {
            self.symbol_metadata
                .iter()
                .try_for_each(|&value| writer.u32(value))
        })?;

        toc.branch_masks = writer.simple_section(|writer| {
            self.branch_masks
                .iter()
                .try_for_each(|mask| writer.u64(mask.0))
        })?;

        toc.file_sections = writer.compound_section(
            self.doc_sections
                .iter()
                .map(|sections| SizedDeltas::from(sections.as_slice())),
        )?;

        toc.content = self.content_postings.write(&mut writer)?;

        toc.file_names = writer.compound_section(self.names.iter().map(|name| name.as_bytes()))?;

        toc.names = self.name_postings.write(&mut writer)?;

        let sub_repos: Vec<u32> = self.sub_repos.iter().map(|index| index.0).collect();
        toc.sub_repos = writer.simple_section(|writer| {
            writer.bytes(SizedDeltas::from(sub_repos.as_slice()).as_ref())
        })?;

        toc.content_checksums = writer.simple_section(|writer| {
            self.checksums
                .iter()
                .try_for_each(|checksum| writer.bytes(&checksum.0))
        })?;

        toc.languages = writer.simple_section(|writer| {
            self.languages
                .iter()
                .try_for_each(|code| writer.bytes(&code.0.to_le_bytes()))
        })?;

        let categories: Vec<u8> = self
            .categories
            .iter()
            .map(|&category| u8::from(category))
            .collect();
        toc.categories = writer.simple_section(|writer| writer.bytes(&categories))?;

        toc.rune_doc_sections = writer.simple_section(|writer| {
            writer.bytes(SizedDeltas::from(self.rune_doc_sections.as_slice()).as_ref())
        })?;

        let plain_ascii = match (
            self.content_postings.encoding(),
            self.name_postings.encoding(),
        ) {
            (ContentCharset::PlainAscii, ContentCharset::PlainAscii) => ContentCharset::PlainAscii,
            _ => ContentCharset::Unicode,
        };
        let metadata = IndexMetadata {
            index_format_version: INDEX_FORMAT_VERSION,
            index_feature_version: FEATURE_VERSION,
            index_min_reader_version: WRITE_MIN_FEATURE_VERSION,
            index_time: self.index_time,
            plain_ascii,
            language_map: self.language_map.clone(),
            zoekt_version: ZoektVersion(String::new()),
            id: self.id.clone(),
        };
        toc.metadata = self.write_json(&mut writer, &IndexMetadataJson::from(&metadata))?;
        toc.repo_metadata =
            self.write_json(&mut writer, &RepositoryJson::from(&self.repository))?;

        let toc_section = writer.simple_section(|writer| toc.write(writer))?;
        toc_section.write(&mut writer)?;

        writer
            .into_inner()
            .into_inner()
            .map_err(io::IntoInnerError::into_error)?;
        Ok(())
    }

    /// Writes a value as Go's json.Marshal does, as its own section.
    fn write_json<W: Write, T: serde::Serialize + ?Sized>(
        &self,
        writer: &mut ShardWriter<W>,
        value: &T,
    ) -> Result<SimpleSection, ShardBuildError> {
        let mut blob = Vec::new();
        let mut serializer = serde_json::Serializer::with_formatter(&mut blob, GoJsonFormatter);
        value.serialize(&mut serializer)?;
        Ok(writer.simple_section(|writer| writer.bytes(&blob))?)
    }
}
