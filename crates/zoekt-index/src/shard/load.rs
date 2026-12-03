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
