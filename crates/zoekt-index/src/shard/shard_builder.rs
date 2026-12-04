//! Collects the documents of one shard (Go ShardBuilder).

use std::collections::{BTreeMap, HashMap};

use crate::category::FileCategory;
use crate::doc_section::{ByteSection, RuneSection};
use crate::document::{DocumentContent, Indexability, ShardDocument};
use crate::file_match::{Checksum, FileName};
use crate::go_sort::GoSort;
use crate::metadata::{LanguageCode, ShardId};
use crate::repository::{BranchName, Repository, SkippedFiles, SubRepoPath};
use crate::shard::branches::{BranchMask, SubRepoIndex};
use crate::shard::intern::InternTable;
use crate::shard::postings::PostingsBuilder;
use crate::time::Timestamp;
use crate::url_template::{TemplateParseError, UrlTemplate};

/// Replaces the content of documents that are not indexed.
const NOT_INDEXED_MARKER: &str = "NOT-INDEXED: ";

/// A shard records at most this many branches, one bit each.
const MAX_BRANCHES: usize = 64;

/// Go crc64.MakeTable(crc64.ISO), for content checksums.
const CRC_ISO: crc::Crc<u64> = crc::Crc::<u64>::new(&crc::CRC_64_GO_ISO);

/// Language codes are 16 bits.
const MAX_LANGUAGES: usize = 65535;

/// The documents, postings and metadata of a shard being built.
///
/// The fields are visible to the sibling module that writes the shard.
#[derive(Debug)]
pub(crate) struct ShardBuilder {
    pub(super) repository: Repository,
    pub(super) sub_repo_indices: HashMap<SubRepoPath, SubRepoIndex>,
    pub(super) index_time: Timestamp,
    pub(super) id: ShardId,
    pub(super) contents: Vec<Vec<u8>>,
    pub(super) names: Vec<FileName>,
    pub(super) doc_sections: Vec<Vec<ByteSection>>,
    pub(super) rune_doc_sections: Vec<RuneSection>,
    pub(super) symbol_names: InternTable,
    pub(super) symbol_kinds: InternTable,
    pub(super) symbol_metadata: Vec<u32>,
    pub(super) file_end_symbol: Vec<u32>,
    pub(super) checksums: Vec<Checksum>,
    pub(super) branch_masks: Vec<BranchMask>,
    pub(super) sub_repos: Vec<SubRepoIndex>,
    pub(super) content_postings: PostingsBuilder,
    pub(super) name_postings: PostingsBuilder,
    pub(super) language_map: BTreeMap<String, LanguageCode>,
    pub(super) languages: Vec<LanguageCode>,
    pub(super) categories: Vec<FileCategory>,
}

/// Why a shard could not be built or written.
#[derive(Debug, thiserror::Error)]
pub enum ShardBuildError {
    #[error(transparent)]
    Template(#[from] TemplateParseError),
    #[error("too many branches")]
    TooManyBranches,
    #[error("sections overlap")]
    SectionsOverlap,
    #[error("section goes past end of content")]
    SectionPastEnd,
    #[error("path {path} is not under subrepo path {:?}", .sub_repo.0)]
    NotInSubRepo {
        path: FileName,
        sub_repo: SubRepoPath,
    },
    #[error("section boundary at byte {0} is not on a character boundary")]
    NoRuneForSection(u32),
    #[error("unknown subrepo path {:?}", .0.0)]
    UnknownSubRepo(SubRepoPath),
    #[error("unknown branch {:?}", .0.0)]
    UnknownBranch(BranchName),
    #[error("too many languages")]
    TooManyLanguages,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

/// The result of Go filepath.Rel.
#[derive(Debug, Clone, PartialEq, Eq)]
enum RelativePath {
    Relative(Vec<u8>),
    Unrelated,
}

impl ShardBuilder {
    /// Go NewShardBuilder: checks the URL templates and branch count, drops
    /// the root entry of the sub-repository map and resets the skipped file
    /// counts.
    pub(crate) fn new(
        repository: Repository,
        index_time: Timestamp,
        id: ShardId,
    ) -> Result<ShardBuilder, ShardBuildError> {
        repository.file_url_template.0.parse::<UrlTemplate>()?;
        repository.line_fragment_template.0.parse::<UrlTemplate>()?;
        repository.commit_url_template.0.parse::<UrlTemplate>()?;
        if repository.branches.0.len() > MAX_BRANCHES {
            return Err(ShardBuildError::TooManyBranches);
        }

        let mut repository = repository;
        repository.sub_repo_map.remove(&SubRepoPath(String::new()));
        repository.skipped_files = SkippedFiles::default();

        // The root path "" sorts first, then the sub-repository paths in
        // byte order.
        let sub_repo_indices = std::iter::once(SubRepoPath(String::new()))
            .chain(repository.sub_repo_map.keys().cloned())
            .enumerate()
            .map(|(index, path)| (path, SubRepoIndex(index as u32)))
            .collect();

        Ok(ShardBuilder {
            repository,
            sub_repo_indices,
            index_time,
            id,
            contents: Vec::new(),
            names: Vec::new(),
            doc_sections: Vec::new(),
            rune_doc_sections: Vec::new(),
            symbol_names: InternTable::default(),
            symbol_kinds: InternTable::default(),
            symbol_metadata: Vec::new(),
            file_end_symbol: vec![0],
            checksums: Vec::new(),
            branch_masks: Vec::new(),
            sub_repos: Vec::new(),
            content_postings: PostingsBuilder::new(),
            name_postings: PostingsBuilder::new(),
            language_map: BTreeMap::new(),
            languages: Vec::new(),
            categories: Vec::new(),
        })
    }

    /// Go ShardBuilder.Add for a classified document.
    pub(crate) fn add(&mut self, document: ShardDocument) -> Result<(), ShardBuildError> {
        let ShardDocument {
            document,
            language,
            category,
            symbols,
            ..
        } = document;
        let (content, mut symbols, indexability) = match document.content {
            DocumentContent::Bytes(bytes) => (bytes, symbols, Indexability::Indexable),
            DocumentContent::Skipped(reason) => {
                let marker = format!("{NOT_INDEXED_MARKER}{}", reason.explanation()).into_bytes();
                (marker, Vec::new(), Indexability::Skipped(reason))
            }
        };

        symbols.go_sort_by(|a, b| a.section.start.cmp(&b.section.start));
        let mut last = ByteSection::default();
        for (index, symbol) in symbols.iter().enumerate() {
            if index > 0 && last.end > symbol.section.start {
                return Err(ShardBuildError::SectionsOverlap);
            }
            last = symbol.section;
        }
        if last.end.0 as usize > content.len() {
            return Err(ShardBuildError::SectionPastEnd);
        }

        let sub_repo = document.sub_repo_path;
        if !sub_repo.0.is_empty() {
            match ShardBuilder::relative(sub_repo.0.as_bytes(), document.name.as_bytes()) {
                RelativePath::Relative(rel) if rel != document.name.as_bytes() => {}
                RelativePath::Relative(_) | RelativePath::Unrelated => {
                    return Err(ShardBuildError::NotInSubRepo {
                        path: document.name,
                        sub_repo,
                    });
                }
            }
        }

        let sections: Vec<ByteSection> = symbols.iter().map(|symbol| symbol.section).collect();
        let rune_sections = self.content_postings.add(&content, &sections)?;
        self.name_postings.add(document.name.as_bytes(), &[])?;

        for symbol in &symbols {
            // The first field is no longer used and always 0.
            let kind = self.symbol_kinds.intern(&symbol.symbol.kind);
            let parent = self.symbol_names.intern(&symbol.symbol.parent);
            let parent_kind = self.symbol_kinds.intern(&symbol.symbol.parent_kind);
            self.symbol_metadata.extend([0, kind, parent, parent_kind]);
        }

        let sub_repo_index = match self.sub_repo_indices.get(&sub_repo) {
            Some(&index) => index,
            None => return Err(ShardBuildError::UnknownSubRepo(sub_repo)),
        };

        let mut mask = BranchMask(0);
        for branch in &document.branches {
            mask.0 |= self.branch_mask(branch)?.0;
        }

        self.sub_repos.push(sub_repo_index);
        let checksum = CRC_ISO.checksum(&content);

        self.contents.push(content);
        self.rune_doc_sections.extend(rune_sections);
        self.names.push(document.name);
        self.doc_sections.push(sections);
        self.file_end_symbol
            .push(self.rune_doc_sections.len() as u32);
        self.branch_masks.push(mask);
        self.checksums.push(Checksum(checksum.to_be_bytes()));

        let language = match &language {
            zoekt_lang::PrimaryLanguage::Detected(language) => language.as_str().to_owned(),
            zoekt_lang::PrimaryLanguage::Undetected => String::new(),
        };
        let code = match self.language_map.get(&language) {
            Some(&code) => code,
            None => {
                if self.language_map.len() >= MAX_LANGUAGES {
                    return Err(ShardBuildError::TooManyLanguages);
                }
                let code = LanguageCode(self.language_map.len() as u16);
                self.language_map.insert(language, code);
                code
            }
        };
        self.languages.push(code);
        self.categories.push(category);

        if let Indexability::Skipped(reason) = indexability {
            self.repository.skipped_files.count(reason, mask);
        }
        Ok(())
    }

    /// Content and name bytes so far, so that many empty files still fill a
    /// shard.
    pub(crate) fn content_size(&self) -> u32 {
        self.content_postings
            .end_byte()
            .0
            .wrapping_add(self.name_postings.end_byte().0)
    }

    pub(crate) fn num_files(&self) -> usize {
        self.contents.len()
    }

    fn branch_mask(&self, branch: &BranchName) -> Result<BranchMask, ShardBuildError> {
        self.repository
            .branches
            .0
            .iter()
            .position(|candidate| candidate.name == *branch)
            .map(|index| BranchMask(1 << index))
            .ok_or_else(|| ShardBuildError::UnknownBranch(branch.clone()))
    }

    /// Go filepath.Rel on Unix.
    fn relative(base_path: &[u8], target_path: &[u8]) -> RelativePath {
        let base = ShardBuilder::clean(base_path);
        let target = ShardBuilder::clean(target_path);
        if base == target {
            return RelativePath::Relative(b".".to_vec());
        }
        let base: &[u8] = if base == b"." { &[] } else { &base };
        let target: &[u8] = &target;
        if (base.first() == Some(&b'/')) != (target.first() == Some(&b'/')) {
            return RelativePath::Unrelated;
        }

        let (base_len, target_len) = (base.len(), target.len());
        let (mut b0, mut bi, mut t0, mut ti) = (0, 0, 0, 0);
        loop {
            while bi < base_len && base[bi] != b'/' {
                bi += 1;
            }
            while ti < target_len && target[ti] != b'/' {
                ti += 1;
            }
            if target[t0..ti] != base[b0..bi] {
                break;
            }
            if bi < base_len {
                bi += 1;
            }
            if ti < target_len {
                ti += 1;
            }
            b0 = bi;
            t0 = ti;
        }
        if &base[b0..bi] == b".." {
            return RelativePath::Unrelated;
        }
        if b0 != base_len {
            let separators = base[b0..base_len]
                .iter()
                .filter(|&&byte| byte == b'/')
                .count();
            let mut rel = b"..".to_vec();
            for _ in 0..separators {
                rel.extend_from_slice(b"/..");
            }
            if t0 != target_len {
                rel.push(b'/');
                rel.extend_from_slice(&target[t0..]);
            }
            return RelativePath::Relative(rel);
        }
        RelativePath::Relative(target[t0..].to_vec())
    }

    /// Go filepath.Clean on Unix.
    fn clean(path: &[u8]) -> Vec<u8> {
        if path.is_empty() {
            return b".".to_vec();
        }
        let rooted = path[0] == b'/';
        let len = path.len();
        let mut out: Vec<u8> = Vec::with_capacity(len);
        let (mut read, mut dotdot) = (0, 0);
        if rooted {
            out.push(b'/');
            read = 1;
            dotdot = 1;
        }
        while read < len {
            let at_end = |index: usize| index == len || path[index] == b'/';
            if path[read] == b'/' || (path[read] == b'.' && at_end(read + 1)) {
                read += 1;
            } else if path[read] == b'.' && path[read + 1] == b'.' && at_end(read + 2) {
                read += 2;
                if out.len() > dotdot {
                    let mut end = out.len() - 1;
                    while end > dotdot && out[end] != b'/' {
                        end -= 1;
                    }
                    out.truncate(end);
                } else if !rooted {
                    if !out.is_empty() {
                        out.push(b'/');
                    }
                    out.extend_from_slice(b"..");
                    dotdot = out.len();
                }
            } else {
                if (rooted && out.len() != 1) || (!rooted && !out.is_empty()) {
                    out.push(b'/');
                }
                while read < len && path[read] != b'/' {
                    out.push(path[read]);
                    read += 1;
                }
            }
        }
        if out.is_empty() {
            return b".".to_vec();
        }
        out
    }
}
