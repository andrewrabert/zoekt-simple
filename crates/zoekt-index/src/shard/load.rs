//! Loading a shard file (Go NewSearcher / readIndexData).

use std::path::PathBuf;

use crate::corpus::{DocId, RuneOffset};
use crate::doc_section::RuneSection;
use crate::metadata::{FeatureVersion, FormatVersion};
use crate::repo_list::{RepoListEntry, RepoStats};
use crate::repository::{SkippedFiles, SubRepoPath};
use crate::shard::NEXT_INDEX_FORMAT_VERSION;
use crate::shard::branches::{BranchMask, RepoBranches, SubRepoIndex};
use crate::shard::data::{DocSet, RepoIndex, Shard, ShardRepo};
use crate::shard::deltas::{CorruptVarint, SizedDeltas};
use crate::shard::file::{IndexFile, ReadError};
use crate::shard::json::JsonTimeError;
use crate::shard::languages::LanguageTable;
use crate::shard::metadata::{FileLiveness, FileTombstones, ShardMetadata, VersionCheck};
use crate::shard::ngram_index::NgramIndex;
use crate::shard::repo_flags::RepoFlags;
use crate::shard::rune_offsets::RuneOffsetMap;
use crate::shard::section::{CompoundIndex, SimpleSection};
use crate::shard::symbols::SymbolTable;
use crate::shard::toc::{Toc, TocSelection};

/// binary.MaxVarintLen64: the newline count prefix fits in this many bytes.
const MAX_VARINT_LEN: u32 = 10;

/// Why a shard or its metadata could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("file {} is too large ({size} bytes)", .name.display())]
    FileTooLarge { name: PathBuf, size: u64 },
    #[error(transparent)]
    Read(#[from] ReadError),
    #[error("varint overflows a 64-bit integer")]
    VarintOverflow,
    #[error(transparent)]
    CorruptVarint(#[from] CorruptVarint),
    #[error("decode rune document sections")]
    RuneDocSections(#[source] CorruptVarint),
    #[error("unknown section kind {0}")]
    UnknownSectionKind(u64),
    #[error("section count mismatch: got {got}, expected {want}")]
    SectionCount { got: u32, want: usize },
    #[error("section size {size} is not a multiple of {width}")]
    Misaligned { width: u32, size: u32 },
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Time(#[from] JsonTimeError),
    #[error("read meta file")]
    MetaFile(#[source] std::io::Error),
    #[error("shard lists no repositories, so it has no ID to backfill")]
    EmptyShard,
    #[error("decode document repositories")]
    DocRepos(#[source] CorruptVarint),
    #[error("unsupported index format version {}, expected 16 or 17", .found.0)]
    UnreadableVersion { found: FormatVersion },
    #[error("unsupported index feature version {}, expected at least 8", .found.0)]
    FeatureTooOld { found: FeatureVersion },
    #[error("index requires reader feature version {} or newer, have 12", .required.0)]
    ReaderTooOld { required: FeatureVersion },
    #[error("inconsistent {what}: got {got}, expected {want}")]
    Inconsistent {
        what: &'static str,
        got: i64,
        want: i64,
    },
}

impl Shard {
    /// Reads the table of contents and every section a search needs, checks
    /// that the per-document tables agree, and computes the repository
    /// statistics.
    pub(crate) fn load(file: IndexFile) -> Result<Shard, LoadError> {
        let toc = Toc::read(&file, TocSelection::All)?;
        let metadata = ShardMetadata::from_toc(&file, &toc, VersionCheck::Readable)?;

        let contents = CompoundIndex::from(&toc.file_contents);
        let newlines = CompoundIndex::from(&toc.newlines);
        let doc_sections = CompoundIndex::from(&toc.file_sections);

        let file_end_symbol = file.read_u32s(toc.file_end_symbol)?;
        let symbols = SymbolTable::load(&file, &toc)?;
        file.read(toc.content_checksums)?;
        let languages = LanguageTable::load(&file, toc.languages, &metadata.index)?;
        file.read(toc.categories)?;
        let content_ngrams =
            NgramIndex::load(&file, toc.content.ngram_text, &toc.content.postings)?;
        let branch_masks: Vec<BranchMask> = file
            .read_u64s(toc.branch_masks)?
            .into_iter()
            .map(BranchMask)
            .collect();
        file.read(toc.file_names.data)?;
        let file_names = CompoundIndex::from(&toc.file_names);
        let name_ngrams = NgramIndex::load(&file, toc.names.ngram_text, &toc.names.postings)?;

        let rune_doc_sections = RuneSection::decode_all(file.read(toc.rune_doc_sections)?)
            .map_err(LoadError::RuneDocSections)?;

        let decode = |section: SimpleSection| -> Result<Vec<u32>, LoadError> {
            Ok(SizedDeltas::decode(file.read(section)?)?)
        };
        let sub_repos: Vec<SubRepoIndex> = decode(toc.sub_repos)?
            .into_iter()
            .map(SubRepoIndex)
            .collect();
        let content_rune_offsets =
            RuneOffsetMap::from(decode(toc.content.rune_offsets)?.as_slice());
        let name_rune_offsets = RuneOffsetMap::from(decode(toc.names.rune_offsets)?.as_slice());
        let name_end_runes: Vec<RuneOffset> = decode(toc.names.end_runes)?
            .into_iter()
            .map(RuneOffset)
            .collect();
        let content_end_runes: Vec<RuneOffset> = decode(toc.content.end_runes)?
            .into_iter()
            .map(RuneOffset)
            .collect();

        Shard::verify(
            &file_names,
            &contents,
            &branch_masks,
            &doc_sections,
            &newlines,
        )?;

        // Before format 17 every document belongs to repository 0.
        let doc_repos: Vec<RepoIndex> =
            if metadata.index.index_format_version.0 >= NEXT_INDEX_FORMAT_VERSION.0 {
                SizedDeltas::decode_u16(file.read(toc.repos)?)
                    .map_err(LoadError::DocRepos)?
                    .into_iter()
                    .map(RepoIndex)
                    .collect()
            } else {
                vec![RepoIndex::default(); branch_masks.len()]
            };

        let index_metadata = metadata.index;
        let mut file_tombstones = Vec::with_capacity(metadata.repositories.len());
        let repos: Vec<ShardRepo> = metadata
            .repositories
            .into_iter()
            .map(|stored| {
                file_tombstones.push(stored.file_tombstones);
                let mut repository = stored.repository;
                let branches = RepoBranches::from(repository.branches.0.as_slice());
                let flags = RepoFlags::from(&repository.raw_config);
                let sub_repo_paths: Vec<SubRepoPath> = std::iter::once(SubRepoPath(String::new()))
                    .chain(
                        repository
                            .sub_repo_map
                            .keys()
                            .filter(|path| !path.0.is_empty())
                            .cloned(),
                    )
                    .collect();
                // List callers must not see per-shard skipped file counts.
                repository.skipped_files = SkippedFiles::default();
                ShardRepo {
                    entry: RepoListEntry {
                        repository,
                        index_metadata: index_metadata.clone(),
                        stats: RepoStats::default(),
                    },
                    branches,
                    flags,
                    sub_repo_paths,
                }
            })
            .collect();

        let mut shard = Shard {
            file,
            index_metadata,
            repos,
            doc_repos,
            tombstoned_docs: DocSet::default(),
            contents,
            newlines,
            doc_sections,
            file_names,
            content_ngrams,
            name_ngrams,
            content_rune_offsets,
            name_rune_offsets,
            content_end_runes,
            name_end_runes,
            rune_doc_sections,
            file_end_symbol,
            symbols,
            languages,
            branch_masks,
            sub_repos,
            checksums: toc.content_checksums,
            categories: toc.categories,
        };
        shard.tombstone_docs(&file_tombstones);
        shard.calculate_stats();
        Ok(shard)
    }

    /// Go initTombstonedDocs: mark the documents whose names their
    /// repository tombstones.
    fn tombstone_docs(&mut self, file_tombstones: &[FileTombstones]) {
        if file_tombstones.iter().all(FileTombstones::is_empty) {
            return;
        }
        let num_docs = self.num_docs();
        let mut tombstoned = DocSet::default();
        for doc in (0..num_docs).map(DocId) {
            let Some(tombstones) = file_tombstones.get(usize::from(self.doc_repo_index(doc).0))
            else {
                continue;
            };
            if tombstones.check(self.file_name(doc)) == FileLiveness::Tombstoned {
                tombstoned.insert(doc, num_docs);
            }
        }
        self.tombstoned_docs = tombstoned;
    }

    /// Go calculateStats: each repository's statistics over its run of
    /// documents, with the shard's memory use divided among them.
    fn calculate_stats(&mut self) {
        let mut start: u32 = 0;
        let mut end: u32 = 0;
        let doc_count = self.doc_repos.len() as u32;
        let mut stats = Vec::with_capacity(self.repos.len());
        for repo_id in 0..self.repos.len() {
            // Go compares the uint16 index, so repositories past 65535 wrap.
            let repo_index = RepoIndex(repo_id as u16);
            while end < doc_count && self.doc_repos[end as usize] == repo_index {
                end += 1;
            }
            stats.push(self.file_range_stats(start, end));
            start = end;
        }

        if !stats.is_empty() {
            let mut index_bytes = self.memory_use();
            let chunk = index_bytes / stats.len();
            for repo_stats in &mut stats {
                repo_stats.index_bytes = chunk as u64;
                index_bytes -= chunk;
            }
            stats[0].index_bytes += index_bytes as u64;
        }
        for (repo, repo_stats) in self.repos.iter_mut().zip(stats) {
            repo.entry.stats = repo_stats;
        }
    }

    /// Go indexData.verify: every per-document table has one entry per file
    /// name.
    fn verify(
        file_names: &CompoundIndex,
        contents: &CompoundIndex,
        branch_masks: &[BranchMask],
        doc_sections: &CompoundIndex,
        newlines: &CompoundIndex,
    ) -> Result<(), LoadError> {
        if file_names.len() == 0 {
            // Go skips the check here and then indexes past the end of the
            // tables while computing statistics; report it instead.
            if branch_masks.is_empty() {
                return Ok(());
            }
            return Err(LoadError::Inconsistent {
                what: "file names",
                got: 0,
                want: branch_masks.len() as i64,
            });
        }
        let want = file_names.len() as i64 - 1;
        for (what, got) in [
            ("boundaries", contents.len() as i64 - 1),
            ("branch masks", branch_masks.len() as i64),
            ("doc section index", doc_sections.len() as i64 - 1),
            ("newlines index", newlines.len() as i64 - 1),
        ] {
            if got != want {
                return Err(LoadError::Inconsistent { what, got, want });
            }
        }
        Ok(())
    }

    /// Go calculateStatsForFileRange over the documents [start, end).
    fn file_range_stats(&self, start: u32, end: u32) -> RepoStats {
        if start >= end {
            // An empty shard for an empty repository.
            return RepoStats {
                shards: 1,
                ..RepoStats::default()
            };
        }
        let content_bytes = self.contents.span(start, end);
        let name_bytes = self.file_names.span(start, end);

        let (mut count, mut default_count, mut other_count) = (0u64, 0u64, 0u64);
        for doc in start..end {
            let mask = self.branch_masks[doc as usize].0;
            let others = u64::from((mask >> 1).count_ones());
            let mut section = self.newlines.item(doc);
            section.sz = section.sz.min(MAX_VARINT_LEN);
            let blob = match self.file.read(section) {
                Ok(blob) => blob,
                Err(error) => {
                    tracing::warn!(
                        document = doc,
                        shard = %self.file.name().display(),
                        error = %error,
                        "error reading newline index for document"
                    );
                    continue;
                }
            };
            let newlines = SizedDeltas::count(blob);
            count = count.wrapping_add(newlines);
            if mask & 1 == 1 {
                default_count = default_count.wrapping_add(newlines);
            }
            other_count = other_count.wrapping_add(others.wrapping_mul(newlines));
        }

        RepoStats {
            content_bytes: u64::from(content_bytes) + u64::from(name_bytes),
            file_content_bytes: u64::from(content_bytes),
            documents: (end - start) as usize,
            shards: 1,
            new_lines_count: count,
            default_branch_new_lines_count: default_count,
            other_branches_new_lines_count: other_count,
            ..RepoStats::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::Path;

    use crate::document::{Document, DocumentContent, Indexability, ShardDocument, SkipReason};
    use crate::file_match::FileName;
    use crate::go_vec::GoVec;
    use crate::metadata::ShardId;
    use crate::repository::{BranchName, CommitId, RepoName, Repository, RepositoryBranch};
    use crate::shard::data::DocLiveness;
    use crate::shard::json::RepositoryJson;
    use crate::shard::shard_builder::ShardBuilder;
    use crate::time::Timestamp;

    fn repository() -> Repository {
        Repository {
            name: RepoName("repo".to_owned()),
            branches: ["main", "dev"]
                .into_iter()
                .map(|name| RepositoryBranch {
                    name: BranchName(name.to_owned()),
                    version: CommitId("c0ffee".to_owned()),
                })
                .collect::<GoVec<_>>(),
            ..Repository::default()
        }
    }

    /// Writes a shard of (name, content, branches, indexability) documents.
    fn write_shard(dir: &Path, documents: &[(&str, &[u8], &[&str], Indexability)]) -> PathBuf {
        let mut builder =
            ShardBuilder::new(repository(), Timestamp::default(), ShardId("id".to_owned()))
                .expect("valid repository");
        for (name, content, branches, indexability) in documents {
            let document = Document {
                name: FileName::from(name.as_bytes().to_vec()),
                sub_repo_path: SubRepoPath::default(),
                branches: branches
                    .iter()
                    .map(|branch| BranchName((*branch).to_owned()))
                    .collect(),
                content: DocumentContent::Bytes(content.to_vec()),
            };
            builder
                .add(ShardDocument::classify(document, indexability.clone()))
                .expect("adds document");
        }
        let path = dir.join("repo_v16.00000.zoekt");
        builder
            .write(std::fs::File::create(&path).expect("creates shard"))
            .expect("writes shard");
        path
    }

    fn load(path: &Path) -> Result<Shard, LoadError> {
        Shard::load(IndexFile::open(path)?)
    }

    fn write_meta(shard: &Path, repository: serde_json::Value) {
        let mut meta = shard.as_os_str().to_owned();
        meta.push(".meta");
        std::fs::write(PathBuf::from(meta), repository.to_string()).expect("writes meta");
    }

    #[test]
    fn computes_repository_statistics() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_shard(
            dir.path(),
            &[
                ("a.go", b"x\ny\n", &["main", "dev"], Indexability::Indexable),
                ("b.go", b"z\n", &["main"], Indexability::Indexable),
                ("c.go", b"w\n", &["dev"], Indexability::Indexable),
            ],
        );
        let shard = load(&path).expect("loads");
        let stats = &shard.repos()[0].list_entry().stats;
        assert_eq!(stats.documents, 3);
        assert_eq!(stats.shards, 1);
        assert_eq!(stats.file_content_bytes, 8);
        assert_eq!(stats.content_bytes, 8 + 12);
        assert_eq!(stats.new_lines_count, 4);
        assert_eq!(stats.default_branch_new_lines_count, 3);
        assert_eq!(stats.other_branches_new_lines_count, 3);
        assert_eq!(stats.index_bytes, shard.memory_use() as u64);
    }

    #[test]
    fn empty_shard_counts_as_one_shard_without_documents() {
        let dir = tempfile::tempdir().expect("temp dir");
        let shard = load(&write_shard(dir.path(), &[])).expect("loads");
        assert_eq!(shard.num_docs(), 0);
        let stats = &shard.repos()[0].list_entry().stats;
        assert_eq!(stats.shards, 1);
        assert_eq!(stats.documents, 0);
        assert_eq!(stats.content_bytes, 0);
    }

    #[test]
    fn hides_skipped_file_counts_from_list_entries() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_shard(
            dir.path(),
            &[(
                "x.bin",
                b"\0\0\0",
                &["main"],
                Indexability::Skipped(SkipReason::Binary),
            )],
        );
        let stored = crate::shard::metadata::ShardMetadata::read(&path).expect("reads metadata");
        assert_eq!(
            stored
                .repositories()
                .next()
                .expect("one repository")
                .skipped_files
                .binary
                .total,
            1
        );
        let shard = load(&path).expect("loads");
        assert_eq!(
            shard.repos()[0].repository().skipped_files,
            SkippedFiles::default()
        );
    }

    #[test]
    fn meta_sidecar_replaces_the_stored_repository() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_shard(
            dir.path(),
            &[("a.go", b"abc\n", &["main"], Indexability::Indexable)],
        );
        let mut renamed = repository();
        renamed.name = RepoName("renamed".to_owned());
        write_meta(
            &path,
            serde_json::to_value(RepositoryJson::from(&renamed)).expect("encodes"),
        );
        let shard = load(&path).expect("loads");
        assert_eq!(
            shard.repos()[0].repository().name,
            RepoName("renamed".to_owned())
        );
    }

    #[test]
    fn file_tombstones_remove_documents_by_name() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_shard(
            dir.path(),
            &[
                ("a.go", b"abc\n", &["main"], Indexability::Indexable),
                ("b.go", b"def\n", &["main"], Indexability::Indexable),
            ],
        );
        let mut json = serde_json::to_value(RepositoryJson::from(&repository())).expect("encodes");
        json["FileTombstones"] = serde_json::json!({ "b.go": {} });
        write_meta(&path, json);
        let shard = load(&path).expect("loads");
        assert_eq!(shard.doc_liveness(DocId(0)), DocLiveness::Live);
        assert_eq!(shard.doc_liveness(DocId(1)), DocLiveness::Tombstoned);
    }

    #[test]
    fn malformed_meta_sidecar_fails_to_load() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_shard(
            dir.path(),
            &[("a.go", b"abc\n", &["main"], Indexability::Indexable)],
        );
        write_meta(&path, serde_json::json!("not a repository"));
        assert!(matches!(load(&path), Err(LoadError::Json(_))));
    }

    #[test]
    fn rejects_a_file_without_a_table_of_contents() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("garbage.zoekt");
        std::fs::write(&path, b"not a shard at all").expect("writes");
        assert!(matches!(load(&path), Err(LoadError::Read(_))));
    }

    #[test]
    fn rejects_a_truncated_shard() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_shard(
            dir.path(),
            &[("a.go", b"abc\n", &["main"], Indexability::Indexable)],
        );
        let bytes = std::fs::read(&path).expect("reads");
        std::fs::write(&path, &bytes[..bytes.len() - 1]).expect("truncates");
        assert!(load(&path).is_err());
    }

    #[test]
    fn verify_requires_one_entry_per_file_name() {
        let index = |bounds: &[u32]| CompoundIndex {
            data_start: 0,
            bounds: bounds.to_vec(),
        };
        let two_docs = index(&[0, 1, 2]);
        let masks = [BranchMask(1), BranchMask(1)];
        assert!(Shard::verify(&two_docs, &two_docs, &masks, &two_docs, &two_docs).is_ok());
        assert!(Shard::verify(&index(&[]), &index(&[]), &[], &index(&[]), &index(&[])).is_ok());

        let error = Shard::verify(&two_docs, &index(&[0, 1]), &masks, &two_docs, &two_docs)
            .expect_err("content boundaries disagree");
        assert_eq!(
            error.to_string(),
            "inconsistent boundaries: got 1, expected 2"
        );
        let error = Shard::verify(&two_docs, &two_docs, &masks[..1], &two_docs, &two_docs)
            .expect_err("branch masks disagree");
        assert_eq!(
            error.to_string(),
            "inconsistent branch masks: got 1, expected 2"
        );
        let error = Shard::verify(&index(&[]), &two_docs, &masks, &two_docs, &two_docs)
            .expect_err("file names missing");
        assert_eq!(
            error.to_string(),
            "inconsistent file names: got 0, expected 2"
        );
    }

    #[test]
    fn displays_version_errors() {
        use crate::metadata::{FeatureVersion, FormatVersion};
        assert_eq!(
            LoadError::UnreadableVersion {
                found: FormatVersion(15)
            }
            .to_string(),
            "unsupported index format version 15, expected 16 or 17"
        );
        assert_eq!(
            LoadError::FeatureTooOld {
                found: FeatureVersion(7)
            }
            .to_string(),
            "unsupported index feature version 7, expected at least 8"
        );
        assert_eq!(
            LoadError::ReaderTooOld {
                required: FeatureVersion(13)
            }
            .to_string(),
            "index requires reader feature version 13 or newer, have 12"
        );
        assert_eq!(
            LoadError::SectionCount { got: 5, want: 24 }.to_string(),
            "section count mismatch: got 5, expected 24"
        );
    }
}
