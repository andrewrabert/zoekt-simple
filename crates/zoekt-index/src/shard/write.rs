//! Serializes a shard (Go ShardBuilder.Write).

use std::io::{self, BufWriter, Write};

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

    /// Writes a value as compact JSON, as its own section.
    fn write_json<W: Write, T: serde::Serialize + ?Sized>(
        &self,
        writer: &mut ShardWriter<W>,
        value: &T,
    ) -> Result<SimpleSection, ShardBuildError> {
        let mut blob = Vec::new();
        serde_json::to_writer(&mut blob, value)?;
        Ok(writer.simple_section(|writer| writer.bytes(&blob))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::document::{Document, DocumentContent, Indexability, ShardDocument};
    use crate::file_match::FileName;
    use crate::go_vec::GoVec;
    use crate::metadata::ShardId;
    use crate::repository::{
        BranchName, CommitId, RepoName, Repository, RepositoryBranch, SubRepoPath,
    };
    use crate::shard::file::IndexFile;
    use crate::shard::toc::TocSelection;
    use crate::time::Timestamp;

    fn written(content: &[u8]) -> Vec<u8> {
        let repository = Repository {
            name: RepoName("repo".to_owned()),
            branches: GoVec(vec![RepositoryBranch {
                name: BranchName("main".to_owned()),
                version: CommitId("c0ffee".to_owned()),
            }]),
            ..Repository::default()
        };
        let mut builder =
            ShardBuilder::new(repository, Timestamp::default(), ShardId("id".to_owned()))
                .expect("valid repository");
        builder
            .add(ShardDocument::classify(
                Document {
                    name: FileName::from(b"a.go".to_vec()),
                    sub_repo_path: SubRepoPath::default(),
                    branches: vec![BranchName("main".to_owned())],
                    content: DocumentContent::Bytes(content.to_vec()),
                },
                Indexability::Indexable,
            ))
            .expect("adds document");
        let mut out = Vec::new();
        builder.write(&mut out).expect("writes");
        out
    }

    fn metadata_sections(bytes: &[u8]) -> (String, String) {
        let mut temp = tempfile::NamedTempFile::new().expect("temp file");
        temp.write_all(bytes).expect("writes");
        let file = IndexFile::open(temp.path()).expect("maps");
        let toc = Toc::read(&file, TocSelection::Metadata).expect("reads toc");
        let text = |section| {
            String::from_utf8(file.read(section).expect("reads").to_vec()).expect("utf8 json")
        };
        (text(toc.metadata), text(toc.repo_metadata))
    }

    #[test]
    fn ends_with_the_table_of_contents_location() {
        let bytes = written(b"package a\n");
        let tail = &bytes[bytes.len() - 8..];
        let off = u32::from_be_bytes([tail[0], tail[1], tail[2], tail[3]]);
        let sz = u32::from_be_bytes([tail[4], tail[5], tail[6], tail[7]]);
        assert_eq!((off + sz) as usize, bytes.len() - 8);
        // The tagged table of contents starts with a zero section count.
        assert_eq!(bytes[off as usize..off as usize + 4], [0, 0, 0, 0]);
    }

    #[test]
    fn starts_with_the_file_contents() {
        assert!(written(b"package a\n").starts_with(b"package a\n"));
    }

    #[test]
    fn writes_index_metadata_as_go_json() {
        let (metadata, _) = metadata_sections(&written(b"package a\n"));
        assert_eq!(
            metadata,
            r#"{"IndexFormatVersion":16,"IndexFeatureVersion":12,"IndexMinReaderVersion":10,"IndexTime":"0001-01-01T00:00:00Z","PlainASCII":true,"LanguageMap":{"Go":0},"ZoektVersion":"","ID":"id"}"#
        );
    }

    #[test]
    fn non_ascii_content_clears_plain_ascii() {
        let (metadata, _) = metadata_sections(&written("caf\u{e9}\n".as_bytes()));
        assert!(metadata.contains(r#""PlainASCII":false"#), "{metadata}");
    }

    #[test]
    fn writes_repository_metadata_as_go_json() {
        let (_, repository) = metadata_sections(&written(b"package a\n"));
        assert_eq!(
            repository,
            r#"{"TenantID":0,"ID":0,"Name":"repo","URL":"","Metadata":null,"Source":"","Branches":[{"Name":"main","Version":"c0ffee"}],"SubRepoMap":{},"CommitURLTemplate":"","FileURLTemplate":"","LineFragmentTemplate":"","RawConfig":{},"Rank":0,"IndexOptions":"","HasSymbols":false,"Tombstone":false,"LatestCommitDate":"0001-01-01T00:00:00Z"}"#
        );
    }

    #[test]
    fn propagates_write_failures() {
        let builder = ShardBuilder::new(
            Repository::default(),
            Timestamp::default(),
            ShardId::default(),
        )
        .expect("valid repository");
        let mut out = [0u8; 16];
        assert!(matches!(
            builder.write(&mut out[..]),
            Err(ShardBuildError::Io(_))
        ));
    }
}
