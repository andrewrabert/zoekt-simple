//! A loaded shard (Go indexData) and its per-document accessors.

use std::fmt;
use std::path::Path;

use crate::category::{FileCategory, StoredCategory};
use crate::corpus::{CorpusOffset, DocId, RuneOffset};
use crate::doc_section::{ByteSection, RuneSection};
use crate::eval::error::CorruptIndex;
use crate::file_match::{Checksum, MatchSite, SymbolInfo};
use crate::go_utf8::GoRunes;
use crate::metadata::{ContentCharset, IndexMetadata};
use crate::ngram::Ngram;
use crate::position::{ByteLen, ByteOffset};
use crate::repo_list::RepoListEntry;
use crate::repository::{RepoName, Repository, SubRepoPath};
use crate::shard::branches::{BranchMask, RepoBranches, SubRepoIndex};
use crate::shard::deltas::{CorruptVarint, SizedDeltas};
use crate::shard::file::{IndexFile, ReadError};
use crate::shard::languages::LanguageTable;
use crate::shard::ngram_index::{NgramIndex, PostingLookup};
use crate::shard::repo_flags::RepoFlags;
use crate::shard::rune_offsets::RuneOffsetMap;
use crate::shard::section::{CompoundIndex, SimpleSection};
use crate::shard::symbols::SymbolTable;

/// Bytes read from a sampled rune offset to walk to the wanted rune: the
/// sampling interval of 100 runes, at up to 3 bytes each.
const RUNE_WALK_BYTES: u32 = 300;

/// Bytes per content checksum.
const CHECKSUM_SIZE: usize = 8;

/// A shard file loaded for searching.
///
/// The fields are visible to the sibling module that loads the shard.
#[derive(Debug)]
pub(crate) struct Shard {
    pub(super) file: IndexFile,
    pub(super) index_metadata: IndexMetadata,
    /// The repositories of the shard; one unless the shard is compound.
    pub(super) repos: Vec<ShardRepo>,
    /// The repository of each document (Go indexData.repos).
    pub(super) doc_repos: Vec<RepoIndex>,
    /// Documents removed by their repository's file tombstones.
    pub(super) tombstoned_docs: DocSet,
    pub(super) contents: CompoundIndex,
    pub(super) newlines: CompoundIndex,
    pub(super) doc_sections: CompoundIndex,
    pub(super) file_names: CompoundIndex,
    pub(super) content_ngrams: NgramIndex,
    pub(super) name_ngrams: NgramIndex,
    pub(super) content_rune_offsets: RuneOffsetMap,
    pub(super) name_rune_offsets: RuneOffsetMap,
    pub(super) content_end_runes: Vec<RuneOffset>,
    pub(super) name_end_runes: Vec<RuneOffset>,
    pub(super) rune_doc_sections: Vec<RuneSection>,
    pub(super) file_end_symbol: Vec<u32>,
    pub(super) symbols: SymbolTable,
    pub(super) languages: LanguageTable,
    pub(super) branch_masks: Vec<BranchMask>,
    pub(super) sub_repos: Vec<SubRepoIndex>,
    pub(super) checksums: SimpleSection,
    pub(super) categories: SimpleSection,
}

/// The index of a repository in a shard's repository list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(crate) struct RepoIndex(pub(crate) u16);

/// One repository of a loaded shard, with what Go derives from it at load
/// time (branchIDs, rawConfigMasks, subRepoPaths) and its list entry.
#[derive(Debug)]
pub(crate) struct ShardRepo {
    pub(super) entry: RepoListEntry,
    pub(super) branches: RepoBranches,
    pub(super) flags: RepoFlags,
    pub(super) sub_repo_paths: Vec<SubRepoPath>,
}

impl ShardRepo {
    pub(crate) fn repository(&self) -> &Repository {
        &self.entry.repository
    }

    pub(crate) fn list_entry(&self) -> &RepoListEntry {
        &self.entry
    }

    pub(crate) fn branches(&self) -> &RepoBranches {
        &self.branches
    }

    pub(crate) fn flags(&self) -> RepoFlags {
        self.flags
    }
}

/// A set of documents as a bitset (Go tombstonedDocs).
#[derive(Debug, Clone, Default)]
pub(crate) struct DocSet(pub(super) Vec<u64>);

/// Whether a document is removed from search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocLiveness {
    Tombstoned,
    Live,
}

impl DocSet {
    pub(super) fn insert(&mut self, doc: DocId, num_docs: u32) {
        if self.0.is_empty() {
            self.0 = vec![0; num_docs.div_ceil(64) as usize];
        }
        self.0[(doc.0 >> 6) as usize] |= 1 << (doc.0 & 63);
    }

    fn liveness(&self, doc: DocId) -> DocLiveness {
        match self.0.get((doc.0 >> 6) as usize) {
            Some(word) if word & (1 << (doc.0 & 63)) != 0 => DocLiveness::Tombstoned,
            _ => DocLiveness::Live,
        }
    }
}

/// The sub-repository a document belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocSubRepo<'a> {
    Main,
    Sub(&'a SubRepoPath),
    OutOfRange,
}

/// Per-document data that could not be read or decoded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum DocDataError {
    #[error(transparent)]
    Read(#[from] ReadError),
    #[error(transparent)]
    Decode(#[from] CorruptVarint),
}

impl Shard {
    pub(crate) fn name(&self) -> &Path {
        self.file.name()
    }

    pub(crate) fn metadata(&self) -> &IndexMetadata {
        &self.index_metadata
    }

    pub(crate) fn repos(&self) -> &[ShardRepo] {
        &self.repos
    }

    /// The index of the repository of a document; Go indexes d.repos
    /// unchecked.
    pub(crate) fn doc_repo_index(&self, doc: DocId) -> RepoIndex {
        self.doc_repos[doc.0 as usize]
    }

    /// The repository of a document; Go indexes d.repoMetaData unchecked.
    pub(crate) fn doc_repo(&self, doc: DocId) -> &ShardRepo {
        &self.repos[usize::from(self.doc_repo_index(doc).0)]
    }

    /// The name of a document's repository for crash reports, "unknown"
    /// when the index does not say (Go panicCorrupt).
    pub(crate) fn doc_repo_name(&self, doc: DocId) -> RepoName {
        self.doc_repos
            .get(doc.0 as usize)
            .and_then(|index| self.repos.get(usize::from(index.0)))
            .map_or_else(
                || RepoName("unknown".to_owned()),
                |repo| repo.repository().name.clone(),
            )
    }

    /// Go isDocTombstoned.
    pub(crate) fn doc_liveness(&self, doc: DocId) -> DocLiveness {
        self.tombstoned_docs.liveness(doc)
    }

    pub(crate) fn num_docs(&self) -> u32 {
        self.branch_masks.len() as u32
    }

    pub(crate) fn file_name(&self, doc: DocId) -> &[u8] {
        self.file
            .read(self.file_names.item(doc.0))
            .unwrap_or_default()
    }

    pub(crate) fn content(&self, doc: DocId) -> Result<&[u8], ReadError> {
        self.file.read(self.contents.item(doc.0))
    }

    /// `len` bytes from `start`, relative to the start of the content data.
    pub(crate) fn content_slice(&self, start: CorpusOffset, len: u32) -> Result<&[u8], ReadError> {
        self.file.read(SimpleSection {
            off: self.contents.data_start.wrapping_add(start.0),
            sz: len,
        })
    }

    pub(crate) fn content_start(&self, doc: DocId) -> CorpusOffset {
        self.contents.relative_start(doc.0)
    }

    pub(crate) fn content_len(&self, doc: DocId) -> u32 {
        self.contents.span(doc.0, doc.0 + 1)
    }

    /// The byte offsets of the newlines of a document, and the size of their
    /// encoding.
    pub(crate) fn newlines(&self, doc: DocId) -> Result<(Vec<ByteOffset>, ByteLen), DocDataError> {
        let section = self.newlines.item(doc.0);
        let offsets = SizedDeltas::decode(self.file.read(section)?)?;
        Ok((
            offsets.into_iter().map(ByteOffset).collect(),
            ByteLen(section.sz),
        ))
    }

    /// The symbol sections of a document, and the size of their encoding.
    pub(crate) fn doc_sections(
        &self,
        doc: DocId,
    ) -> Result<(Vec<ByteSection>, ByteLen), DocDataError> {
        let section = self.doc_sections.item(doc.0);
        let sections = ByteSection::decode_all(self.file.read(section)?)?;
        Ok((sections, ByteLen(section.sz)))
    }

    pub(crate) fn rune_doc_sections(&self) -> &[RuneSection] {
        &self.rune_doc_sections
    }

    pub(crate) fn file_end_symbol(&self) -> &[u32] {
        &self.file_end_symbol
    }

    pub(crate) fn symbol(&self, index: u32) -> SymbolInfo {
        self.symbols.get(&self.file, index)
    }

    pub(crate) fn checksum(&self, doc: DocId) -> Checksum {
        let start = doc.0 as usize * CHECKSUM_SIZE;
        self.file
            .read(self.checksums)
            .ok()
            .and_then(|checksums| checksums.get(start..start + CHECKSUM_SIZE))
            .map(|bytes| {
                let mut checksum = [0; CHECKSUM_SIZE];
                checksum.copy_from_slice(bytes);
                Checksum(checksum)
            })
            .unwrap_or_default()
    }

    pub(crate) fn language(&self, doc: DocId) -> &str {
        self.languages.name(&self.file, doc)
    }

    /// Older shards have no categories.
    pub(crate) fn category(&self, doc: DocId) -> StoredCategory {
        self.file
            .read(self.categories)
            .ok()
            .and_then(|categories| categories.get(doc.0 as usize).copied())
            .map_or(StoredCategory::Missing, FileCategory::decode)
    }

    pub(crate) fn branch_mask(&self, doc: DocId) -> BranchMask {
        self.branch_masks[doc.0 as usize]
    }

    pub(crate) fn sub_repo_path(&self, doc: DocId) -> DocSubRepo<'_> {
        let Some(&index) = self.sub_repos.get(doc.0 as usize) else {
            return DocSubRepo::OutOfRange;
        };
        match self.doc_repo(doc).sub_repo_paths.get(index.0 as usize) {
            Some(path) if path.0.is_empty() => DocSubRepo::Main,
            Some(path) => DocSubRepo::Sub(path),
            None => DocSubRepo::OutOfRange,
        }
    }

    pub(crate) fn end_runes(&self, corpus: MatchSite) -> &[RuneOffset] {
        match corpus {
            MatchSite::Content => &self.content_end_runes,
            MatchSite::FileName => &self.name_end_runes,
        }
    }

    pub(crate) fn posting_section(&self, corpus: MatchSite, ngram: Ngram) -> PostingLookup {
        match corpus {
            MatchSite::Content => self.content_ngrams.get(&self.file, ngram),
            MatchSite::FileName => self.name_ngrams.get(&self.file, ngram),
        }
    }

    pub(crate) fn read(&self, section: SimpleSection) -> Result<&[u8], ReadError> {
        self.file.read(section)
    }

    /// Go contentProvider.findOffset: the byte offset in a document of its
    /// rune `rune`, from the nearest sampled rune offset.
    pub(crate) fn byte_offset(
        &self,
        corpus: MatchSite,
        doc: DocId,
        rune: RuneOffset,
    ) -> Result<ByteOffset, CorruptIndex> {
        let (sample, rune_ends, index) = match corpus {
            MatchSite::Content => (
                &self.content_rune_offsets,
                &self.content_end_runes,
                &self.contents,
            ),
            MatchSite::FileName => (
                &self.name_rune_offsets,
                &self.name_end_runes,
                &self.file_names,
            ),
        };
        let file_start = index.relative_start(doc.0).0;
        let file_end = index.relative_start(doc.0 + 1).0;

        if self.index_metadata.plain_ascii == ContentCharset::PlainAscii {
            let size = file_end.wrapping_sub(file_start);
            if rune.0 > size {
                return Err(CorruptIndex::RuneAfterFile {
                    corpus,
                    rune,
                    size: ByteLen(size),
                });
            }
            return Ok(ByteOffset(rune.0));
        }

        let mut absolute = u64::from(rune.0);
        if doc.0 > 0 {
            absolute += u64::from(rune_ends[doc.0 as usize - 1].0);
        }
        let Ok(absolute) = u32::try_from(absolute) else {
            return Err(CorruptIndex::RuneOverflow { corpus, rune });
        };
        let absolute = RuneOffset(absolute);

        let (mut byte, mut left) = sample.lookup(absolute);
        let data_end = index.bounds.last().copied().unwrap_or(0);
        if byte > u64::from(data_end) {
            return Err(CorruptIndex::BytePastData {
                corpus,
                rune: absolute,
                byte,
                size: u64::from(data_end),
            });
        }
        let mut data = match corpus {
            MatchSite::FileName => self
                .file
                .read(SimpleSection {
                    off: index.data_start,
                    sz: data_end,
                })
                .map(|names| &names[byte as usize..])
                .unwrap_or_default(),
            MatchSite::Content => self
                .content_slice(CorpusOffset(byte as u32), RUNE_WALK_BYTES)
                .map_err(|source| CorruptIndex::ContentUnreadable {
                    rune: absolute,
                    byte,
                    source,
                })?,
        };

        while left > 0 {
            let Some((_, width)) = GoRunes::from(data).next_with_width() else {
                return Err(CorruptIndex::NoDecodeBytes {
                    corpus,
                    rune: absolute,
                    byte,
                });
            };
            byte += width as u64;
            data = &data[width..];
            left -= 1;
        }

        if byte < u64::from(file_start) {
            return Err(CorruptIndex::BeforeFileStart {
                corpus,
                rune: absolute,
                byte,
                start: CorpusOffset(file_start),
            });
        }
        if byte > u64::from(file_end) {
            return Err(CorruptIndex::AfterFileEnd {
                corpus,
                rune: absolute,
                byte,
                end: CorpusOffset(file_end),
            });
        }
        Ok(ByteOffset((byte - u64::from(file_start)) as u32))
    }

    /// Go indexData.memoryUse: an estimate of the memory the loaded tables
    /// take.
    pub(super) fn memory_use(&self) -> usize {
        let index_entries = self.newlines.len()
            + self.doc_sections.len()
            + self.contents.len()
            + self.file_names.len()
            + self.content_end_runes.len()
            + self.name_end_runes.len()
            + self.file_end_symbol.len()
            + self.sub_repos.len();
        4 * index_entries
            + self.symbols.size_bytes()
            + self.content_rune_offsets.size_bytes()
            + self.name_rune_offsets.size_bytes()
            + self.languages.size_bytes()
            + self.checksums.sz as usize
            + 2 * self.doc_repos.len()
            + 8 * self.rune_doc_sections.len()
            + 8 * self.branch_masks.len()
            + 8 * self.tombstoned_docs.0.len()
            + self.content_ngrams.size_bytes()
            + self.name_ngrams.size_bytes()
    }
}

impl fmt::Display for Shard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "shard({})", self.file.name().display())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_set_marks_inserted_docs() {
        let mut set = DocSet::default();
        assert_eq!(set.liveness(DocId(3)), DocLiveness::Live);
        set.insert(DocId(3), 130);
        set.insert(DocId(129), 130);
        assert_eq!(set.0.len(), 3);
        assert_eq!(set.liveness(DocId(3)), DocLiveness::Tombstoned);
        assert_eq!(set.liveness(DocId(129)), DocLiveness::Tombstoned);
        assert_eq!(set.liveness(DocId(4)), DocLiveness::Live);
        assert_eq!(set.liveness(DocId(64 + 3)), DocLiveness::Live);
        assert_eq!(set.liveness(DocId(1000)), DocLiveness::Live);
    }
}
