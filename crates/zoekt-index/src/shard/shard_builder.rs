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

#[cfg(test)]
mod tests {
    use super::*;

    use crate::document::{Document, DocumentSymbol, SkipReason};
    use crate::file_match::Symbol;
    use crate::go_vec::GoVec;
    use crate::position::ByteOffset;
    use crate::repository::{
        CommitId, FileUrlTemplate, RepoName, RepositoryBranch, SkippedFileCount,
    };

    fn repository(branches: &[&str]) -> Repository {
        Repository {
            branches: branches
                .iter()
                .map(|name| RepositoryBranch {
                    name: BranchName((*name).to_owned()),
                    version: CommitId("c0ffee".to_owned()),
                })
                .collect::<GoVec<_>>(),
            ..Repository::new(RepoName::try_from("repo".to_owned()).unwrap())
        }
    }

    fn builder(repository: Repository) -> ShardBuilder {
        ShardBuilder::new(repository, Timestamp::default(), ShardId("id".to_owned()))
            .expect("valid repository")
    }

    fn document(name: &str, content: DocumentContent, branches: &[&str]) -> Document {
        Document {
            name: FileName::from(name.as_bytes().to_vec()),
            sub_repo_path: SubRepoPath::default(),
            branches: branches
                .iter()
                .map(|branch| BranchName((*branch).to_owned()))
                .collect(),
            content,
        }
    }

    fn symbol(start: u32, end: u32, kind: &str, parent: &str) -> DocumentSymbol {
        DocumentSymbol {
            section: ByteSection {
                start: ByteOffset(start),
                end: ByteOffset(end),
            },
            symbol: Symbol {
                sym: String::new(),
                kind: kind.to_owned(),
                parent: parent.to_owned(),
                parent_kind: String::new(),
            },
        }
    }

    fn classified(document: Document, symbols: Vec<DocumentSymbol>) -> ShardDocument {
        let mut classified = ShardDocument::classify(document, Indexability::Indexable);
        classified.symbols = symbols;
        classified
    }

    #[test]
    fn rejects_more_than_64_branches() {
        let names: Vec<String> = (0..65).map(|index| format!("b{index}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        assert!(matches!(
            ShardBuilder::new(repository(&names), Timestamp::default(), ShardId::default()),
            Err(ShardBuildError::TooManyBranches)
        ));
    }

    #[test]
    fn rejects_invalid_url_templates() {
        let repository = Repository {
            file_url_template: FileUrlTemplate("{{".to_owned()),
            ..repository(&["main"])
        };
        assert!(matches!(
            ShardBuilder::new(repository, Timestamp::default(), ShardId::default()),
            Err(ShardBuildError::Template(_))
        ));
    }

    #[test]
    fn drops_the_root_sub_repository_and_skipped_counts() {
        let mut repo = repository(&["main"]);
        repo.sub_repo_map.insert(
            SubRepoPath(String::new()),
            Repository::new(RepoName::try_from(String::from("repo")).unwrap()),
        );
        repo.sub_repo_map.insert(
            SubRepoPath("vendor/lib".to_owned()),
            Repository::new(RepoName::try_from(String::from("repo")).unwrap()),
        );
        repo.skipped_files.binary = SkippedFileCount {
            total: 3,
            default_branch: 1,
        };
        let shard = builder(repo);
        assert_eq!(
            shard.repository.sub_repo_map.keys().collect::<Vec<_>>(),
            [&SubRepoPath("vendor/lib".to_owned())]
        );
        assert_eq!(shard.repository.skipped_files, SkippedFiles::default());
        assert_eq!(
            shard
                .sub_repo_indices
                .get(&SubRepoPath("vendor/lib".to_owned())),
            Some(&SubRepoIndex(1))
        );
    }

    #[test]
    fn records_documents_and_their_branches() {
        let mut shard = builder(repository(&["main", "dev"]));
        shard
            .add(classified(
                document(
                    "a.go",
                    DocumentContent::Bytes(b"package a\n".to_vec()),
                    &["main", "dev"],
                ),
                Vec::new(),
            ))
            .expect("adds");
        shard
            .add(classified(
                document(
                    "b.go",
                    DocumentContent::Bytes(b"package b\n".to_vec()),
                    &["dev"],
                ),
                Vec::new(),
            ))
            .expect("adds");
        assert_eq!(shard.num_files(), 2);
        assert_eq!(shard.branch_masks, [BranchMask(0b11), BranchMask(0b10)]);
        assert_eq!(shard.content_size(), 20 + 8);
        assert_eq!(shard.sub_repos, [SubRepoIndex(0), SubRepoIndex(0)]);
        assert_eq!(shard.file_end_symbol, [0, 0, 0]);
        assert_eq!(shard.language_map.len(), 1);
        assert_eq!(shard.languages, [LanguageCode(0), LanguageCode(0)]);
    }

    #[test]
    fn checksums_content_with_crc64_iso() {
        let mut shard = builder(repository(&["main"]));
        shard
            .add(classified(
                document(
                    "n.txt",
                    DocumentContent::Bytes(b"123456789".to_vec()),
                    &["main"],
                ),
                Vec::new(),
            ))
            .expect("adds");
        assert_eq!(
            shard.checksums,
            [Checksum([0xB9, 0x09, 0x56, 0xC7, 0x75, 0xA4, 0x10, 0x01])]
        );
    }

    #[test]
    fn replaces_skipped_content_with_a_marker_and_counts_it() {
        let mut shard = builder(repository(&["main", "dev"]));
        let skipped = ShardDocument::classify(
            document(
                "logo.png",
                DocumentContent::Bytes(b"\0PNG".to_vec()),
                &["main"],
            ),
            Indexability::Skipped(SkipReason::Binary),
        );
        shard.add(skipped).expect("adds");
        let skipped = ShardDocument::classify(
            document(
                "big.txt",
                DocumentContent::Skipped(SkipReason::TooLarge),
                &["dev"],
            ),
            Indexability::Indexable,
        );
        shard.add(skipped).expect("adds");
        assert_eq!(
            shard.contents,
            [
                b"NOT-INDEXED: contains binary content".to_vec(),
                b"NOT-INDEXED: exceeds the maximum size limit".to_vec(),
            ]
        );
        assert_eq!(
            shard.repository.skipped_files.binary,
            SkippedFileCount {
                total: 1,
                default_branch: 1
            }
        );
        assert_eq!(
            shard.repository.skipped_files.too_large,
            SkippedFileCount {
                total: 1,
                default_branch: 0
            }
        );
        assert_eq!(
            shard.categories,
            [FileCategory::Binary, FileCategory::Default]
        );
    }

    #[test]
    fn sorts_and_interns_symbols() {
        let mut shard = builder(repository(&["main"]));
        let content = b"fn a() {}\nfn b() {}\n".to_vec();
        shard
            .add(classified(
                document("x.rs", DocumentContent::Bytes(content), &["main"]),
                vec![
                    symbol(13, 14, "function", "Outer"),
                    symbol(3, 4, "function", ""),
                ],
            ))
            .expect("adds");
        assert_eq!(
            shard.doc_sections,
            [vec![
                ByteSection {
                    start: ByteOffset(3),
                    end: ByteOffset(4)
                },
                ByteSection {
                    start: ByteOffset(13),
                    end: ByteOffset(14)
                },
            ]]
        );
        assert_eq!(shard.symbol_kinds.in_id_order(), ["function", ""]);
        assert_eq!(shard.symbol_names.in_id_order(), ["", "Outer"]);
        assert_eq!(shard.symbol_metadata, [0, 0, 0, 1, 0, 0, 1, 1]);
        assert_eq!(shard.file_end_symbol, [0, 2]);
        assert_eq!(
            shard.rune_doc_sections,
            [
                RuneSection {
                    start: crate::corpus::RuneOffset(3),
                    end: crate::corpus::RuneOffset(4)
                },
                RuneSection {
                    start: crate::corpus::RuneOffset(13),
                    end: crate::corpus::RuneOffset(14)
                },
            ]
        );
    }

    #[test]
    fn skipped_documents_drop_their_symbols() {
        let mut shard = builder(repository(&["main"]));
        let mut skipped = ShardDocument::classify(
            document(
                "x.bin",
                DocumentContent::Skipped(SkipReason::Binary),
                &["main"],
            ),
            Indexability::Indexable,
        );
        skipped.symbols = vec![symbol(0, 3, "function", "")];
        shard.add(skipped).expect("adds");
        assert_eq!(shard.doc_sections, [Vec::new()]);
        assert!(shard.symbol_metadata.is_empty());
    }

    #[test]
    fn rejects_overlapping_symbols() {
        let mut shard = builder(repository(&["main"]));
        let result = shard.add(classified(
            document(
                "x.rs",
                DocumentContent::Bytes(b"abcdef".to_vec()),
                &["main"],
            ),
            vec![symbol(0, 3, "f", ""), symbol(2, 4, "f", "")],
        ));
        assert!(matches!(result, Err(ShardBuildError::SectionsOverlap)));
    }

    #[test]
    fn rejects_symbols_past_the_content() {
        let mut shard = builder(repository(&["main"]));
        let result = shard.add(classified(
            document("x.rs", DocumentContent::Bytes(b"abc".to_vec()), &["main"]),
            vec![symbol(1, 4, "f", "")],
        ));
        assert!(matches!(result, Err(ShardBuildError::SectionPastEnd)));
    }

    #[test]
    fn rejects_unknown_branches() {
        let mut shard = builder(repository(&["main"]));
        let result = shard.add(classified(
            document("x.rs", DocumentContent::Bytes(b"abc".to_vec()), &["dev"]),
            Vec::new(),
        ));
        let Err(error) = result else {
            panic!("unknown branch accepted");
        };
        assert_eq!(error.to_string(), "unknown branch \"dev\"");
    }

    #[test]
    fn rejects_absolute_files_under_a_relative_sub_repository() {
        let mut shard = builder(repository(&["main"]));
        let mut doc = document("/x.go", DocumentContent::Bytes(b"abc".to_vec()), &["main"]);
        doc.sub_repo_path = SubRepoPath("sub".to_owned());
        let Err(error) = shard.add(classified(doc, Vec::new())) else {
            panic!("file outside its sub-repository accepted");
        };
        assert_eq!(
            error.to_string(),
            "path /x.go is not under subrepo path \"sub\""
        );
    }

    #[test]
    fn rejects_a_sub_repository_path_that_leaves_names_unchanged() {
        let mut shard = builder(repository(&["main"]));
        let mut doc = document("x.go", DocumentContent::Bytes(b"abc".to_vec()), &["main"]);
        doc.sub_repo_path = SubRepoPath("./".to_owned());
        assert!(matches!(
            shard.add(classified(doc, Vec::new())),
            Err(ShardBuildError::NotInSubRepo { .. })
        ));
    }

    #[test]
    fn rejects_unknown_sub_repositories() {
        let mut shard = builder(repository(&["main"]));
        let mut doc = document(
            "sub/x.go",
            DocumentContent::Bytes(b"abc".to_vec()),
            &["main"],
        );
        doc.sub_repo_path = SubRepoPath("sub".to_owned());
        let Err(error) = shard.add(classified(doc, Vec::new())) else {
            panic!("unknown sub-repository accepted");
        };
        assert_eq!(error.to_string(), "unknown subrepo path \"sub\"");
    }

    #[test]
    fn indexes_files_of_known_sub_repositories() {
        let mut repo = repository(&["main"]);
        repo.sub_repo_map.insert(
            SubRepoPath("sub".to_owned()),
            Repository::new(RepoName::try_from(String::from("repo")).unwrap()),
        );
        let mut shard = builder(repo);
        let mut doc = document(
            "sub/x.go",
            DocumentContent::Bytes(b"abc".to_vec()),
            &["main"],
        );
        doc.sub_repo_path = SubRepoPath("sub".to_owned());
        shard.add(classified(doc, Vec::new())).expect("adds");
        assert_eq!(shard.sub_repos, [SubRepoIndex(1)]);
    }

    #[test]
    fn cleans_paths_like_go() {
        let cases: [(&str, &str); 12] = [
            ("", "."),
            (".", "."),
            ("a/b/../c", "a/c"),
            ("a//b/./", "a/b"),
            ("a/..", "."),
            ("../../a", "../../a"),
            ("a/../../b", "../b"),
            ("/../a", "/a"),
            ("/", "/"),
            ("//a//", "/a"),
            ("./a/./b/", "a/b"),
            ("abc/def/../../..", ".."),
        ];
        for (path, cleaned) in cases {
            assert_eq!(
                String::from_utf8(ShardBuilder::clean(path.as_bytes())).expect("utf8"),
                cleaned,
                "{path:?}"
            );
        }
    }

    #[test]
    fn relates_paths_like_go() {
        let relative = |base: &str, target: &str| match ShardBuilder::relative(
            base.as_bytes(),
            target.as_bytes(),
        ) {
            RelativePath::Relative(path) => String::from_utf8(path).expect("utf8"),
            RelativePath::Unrelated => "<unrelated>".to_owned(),
        };
        assert_eq!(relative("sub", "sub/x.go"), "x.go");
        assert_eq!(relative("sub", "sub"), ".");
        assert_eq!(relative("a/b", "a/c/d"), "../c/d");
        assert_eq!(relative("a/b/c", "a"), "../..");
        assert_eq!(relative(".", "x"), "x");
        assert_eq!(relative("/a", "b"), "<unrelated>");
        assert_eq!(relative("../x", "y"), "<unrelated>");
    }

    #[test]
    fn displays_build_errors() {
        assert_eq!(
            ShardBuildError::TooManyBranches.to_string(),
            "too many branches"
        );
        assert_eq!(
            ShardBuildError::SectionsOverlap.to_string(),
            "sections overlap"
        );
        assert_eq!(
            ShardBuildError::SectionPastEnd.to_string(),
            "section goes past end of content"
        );
        assert_eq!(
            ShardBuildError::NoRuneForSection(5).to_string(),
            "section boundary at byte 5 is not on a character boundary"
        );
        assert_eq!(
            ShardBuildError::TooManyLanguages.to_string(),
            "too many languages"
        );
    }
}
