//! Repository metadata (Go `zoekt.Repository` and friends).

use crate::document::SkipReason;
use crate::go_url::GoUrl;
use crate::go_vec::GoVec;
use crate::shard::branches::BranchMask;
use crate::time::Timestamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct TenantId(pub i64);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct RepoName(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct RepoUrl(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct RepoSource(pub String);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct SubRepoPath(pub String);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct BranchName(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct CommitId(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommitUrlTemplate(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileUrlTemplate(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LineFragmentTemplate(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct IndexOptionsHash(pub String);

/// Importance of a repository; bigger is more important.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Rank(pub u16);

/// An indexed branch: a name and the commit it pointed at.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RepositoryBranch {
    pub name: BranchName,
    pub version: CommitId,
}

/// Repository metadata stored in every shard.
#[derive(Debug, Clone, Default)]
pub struct Repository {
    pub tenant_id: TenantId,
    pub id: zoekt_query::RepoId,
    pub name: RepoName,
    pub url: RepoUrl,
    pub metadata: RepoMetadata,
    pub source: RepoSource,
    pub branches: GoVec<RepositoryBranch>,
    pub sub_repo_map: std::collections::BTreeMap<SubRepoPath, Repository>,
    pub commit_url_template: CommitUrlTemplate,
    pub file_url_template: FileUrlTemplate,
    pub line_fragment_template: LineFragmentTemplate,
    pub(crate) priority: f64,
    pub raw_config: std::collections::BTreeMap<String, String>,
    pub rank: Rank,
    pub index_options: IndexOptionsHash,
    pub has_symbols: SymbolIndex,
    pub tombstone: Tombstone,
    pub latest_commit_date: Timestamp,
    pub skipped_files: SkippedFiles,
}

/// Documents skipped at index time, per reason (Go `zoekt.SkippedFiles`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SkippedFiles {
    pub too_large: SkippedFileCount,
    pub too_small: SkippedFileCount,
    pub binary: SkippedFileCount,
    pub too_many_trigrams: SkippedFileCount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SkippedFileCount {
    pub total: u64,
    pub default_branch: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid repository ID {value:?}")]
pub struct ParseRepoIdError {
    value: String,
    #[source]
    source: std::num::ParseIntError,
}

/// Go's `Metadata map[string]string`, where nil and empty differ on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum RepoMetadata {
    #[default]
    Unset,
    Entries(std::collections::BTreeMap<String, String>),
}

/// Whether the repository has indexed ctags output (Go `HasSymbols`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SymbolIndex {
    #[default]
    Absent,
    Indexed,
}

/// Whether the repository may be searched (Go `Tombstone`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tombstone {
    #[default]
    Searchable,
    Tombstoned,
}

/// Outcome of `Repository::merge_mutable` (Go's `mutated` result).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Merged {
    Unchanged,
    Updated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum MergeError {
    #[error("repository ID is immutable")]
    Id,
    #[error("repository name is immutable")]
    Name,
    #[error("repository branches are immutable")]
    Branches,
}

impl Repository {
    /// The "priority" from RawConfig, read when the metadata was loaded
    /// (Go `GetPriority`).
    pub fn priority(&self) -> f64 {
        self.priority
    }

    /// Go `ParseRepoID`: a decimal integer that fits in 32 bits. Unlike
    /// Rust's integer parser, Go's `ParseUint` rejects a leading '+'.
    pub fn parse_id(value: &str) -> Result<zoekt_query::RepoId, ParseRepoIdError> {
        let parsed = if value.starts_with('+') {
            // A sign alone is never a digit, which yields the invalid-digit error.
            "+".parse::<u32>()
        } else {
            value.parse::<u32>()
        };
        parsed
            .map(zoekt_query::RepoId::from)
            .map_err(|source| ParseRepoIdError {
                value: value.to_owned(),
                source,
            })
    }

    /// Go `MergeMutable`: merges the mutable fields of `other` into `self`.
    ///
    /// SubRepoMap, IndexOptions and HasSymbols are ignored (computed while
    /// indexing), as are the RawConfig keys "name" and "id".
    pub(crate) fn merge_mutable(&mut self, other: &Repository) -> Result<Merged, MergeError> {
        if self.id != other.id {
            return Err(MergeError::Id);
        }
        if self.name != other.name {
            return Err(MergeError::Name);
        }
        if self.branches != other.branches {
            return Err(MergeError::Branches);
        }

        let mut merged = Merged::Unchanged;
        for (key, value) in &other.raw_config {
            if key == "name" || key == "id" {
                continue;
            }
            // Go allocates a nil map here and counts that as a change.
            if self.raw_config.is_empty() {
                merged = Merged::Updated;
            }
            if self.raw_config.get(key).map_or("", String::as_str) != value {
                merged = Merged::Updated;
                self.raw_config.insert(key.clone(), value.clone());
            }
        }

        if self.url != other.url {
            merged = Merged::Updated;
            self.url = other.url.clone();
        }
        if self.commit_url_template != other.commit_url_template {
            merged = Merged::Updated;
            self.commit_url_template = other.commit_url_template.clone();
        }
        if self.file_url_template != other.file_url_template {
            merged = Merged::Updated;
            self.file_url_template = other.file_url_template.clone();
        }
        if self.line_fragment_template != other.line_fragment_template {
            merged = Merged::Updated;
            self.line_fragment_template = other.line_fragment_template.clone();
        }

        Ok(merged)
    }
}

impl SkippedFiles {
    /// Go `countSkipped`: counts one skipped document; the default branch is
    /// the lowest bit of the mask.
    pub(crate) fn count(&mut self, reason: SkipReason, branches: BranchMask) {
        let count = match reason {
            SkipReason::TooLarge => &mut self.too_large,
            SkipReason::TooSmall => &mut self.too_small,
            SkipReason::Binary => &mut self.binary,
            SkipReason::TooManyTrigrams => &mut self.too_many_trigrams,
        };
        count.total += 1;
        if branches.0 & 1 == 1 {
            count.default_branch += 1;
        }
    }
}

impl From<&GoUrl> for RepoName {
    /// Go `filepath.Join(u.Host, u.Path)`.
    fn from(url: &GoUrl) -> RepoName {
        RepoName(GoUrl::join_segments(&[url.host(), url.path()]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shard::branches::BranchMask;

    fn repo(id: u32, name: &str) -> Repository {
        Repository {
            id: zoekt_query::RepoId::from(id),
            name: RepoName(name.to_owned()),
            ..Repository::default()
        }
    }

    #[test]
    fn parses_decimal_repository_id() {
        assert_eq!(
            Repository::parse_id("42"),
            Ok(zoekt_query::RepoId::from(42))
        );
        assert_eq!(
            Repository::parse_id("4294967295"),
            Ok(zoekt_query::RepoId::from(u32::MAX))
        );
    }

    #[test]
    fn rejects_ids_go_parse_uint_rejects() {
        for value in ["+1", "-1", "", "4294967296", "1.0", " 1", "0x10"] {
            assert!(
                Repository::parse_id(value).is_err(),
                "{value:?} should be rejected"
            );
        }
    }

    #[test]
    fn repository_id_error_names_the_value() {
        let err = Repository::parse_id("+7").unwrap_err();
        assert_eq!(err.to_string(), "invalid repository ID \"+7\"");
        assert_eq!(
            std::error::Error::source(&err).map(ToString::to_string),
            Some("invalid digit found in string".to_owned())
        );
    }

    #[test]
    fn merge_refuses_to_change_identity() {
        let mut base = repo(1, "r");
        assert_eq!(base.merge_mutable(&repo(2, "r")), Err(MergeError::Id));
        assert_eq!(base.merge_mutable(&repo(1, "other")), Err(MergeError::Name));
        let mut branched = repo(1, "r");
        branched.branches = GoVec(vec![RepositoryBranch {
            name: BranchName("main".to_owned()),
            version: CommitId("abc".to_owned()),
        }]);
        assert_eq!(base.merge_mutable(&branched), Err(MergeError::Branches));
    }

    #[test]
    fn merge_of_identical_repository_is_unchanged() {
        let mut base = repo(1, "r");
        base.url = RepoUrl("https://example.com/r".to_owned());
        base.raw_config.insert("public".to_owned(), "1".to_owned());
        let same = base.clone();
        assert_eq!(base.merge_mutable(&same), Ok(Merged::Unchanged));
    }

    #[test]
    fn merge_copies_urls_and_templates() {
        let mut base = repo(1, "r");
        let mut other = repo(1, "r");
        other.url = RepoUrl("https://example.com/r".to_owned());
        other.commit_url_template = CommitUrlTemplate("c".to_owned());
        other.file_url_template = FileUrlTemplate("f".to_owned());
        other.line_fragment_template = LineFragmentTemplate("l".to_owned());

        assert_eq!(base.merge_mutable(&other), Ok(Merged::Updated));
        assert_eq!(base.url, other.url);
        assert_eq!(base.commit_url_template, other.commit_url_template);
        assert_eq!(base.file_url_template, other.file_url_template);
        assert_eq!(base.line_fragment_template, other.line_fragment_template);
    }

    #[test]
    fn merge_updates_raw_config_except_name_and_id() {
        let mut base = repo(1, "r");
        base.raw_config.insert("public".to_owned(), "0".to_owned());
        let mut other = repo(1, "r");
        other.raw_config.insert("public".to_owned(), "1".to_owned());
        other
            .raw_config
            .insert("name".to_owned(), "renamed".to_owned());
        other.raw_config.insert("id".to_owned(), "99".to_owned());

        assert_eq!(base.merge_mutable(&other), Ok(Merged::Updated));
        assert_eq!(
            base.raw_config.into_iter().collect::<Vec<_>>(),
            vec![("public".to_owned(), "1".to_owned())]
        );
    }

    #[test]
    fn merge_only_ignored_raw_config_keys_is_unchanged() {
        let mut base = repo(1, "r");
        let mut other = repo(1, "r");
        other.raw_config.insert("name".to_owned(), "x".to_owned());
        assert_eq!(base.merge_mutable(&other), Ok(Merged::Unchanged));
        assert!(base.raw_config.is_empty());
    }

    #[test]
    fn merge_into_empty_raw_config_counts_as_update_even_for_empty_value() {
        let mut base = repo(1, "r");
        let mut other = repo(1, "r");
        other
            .raw_config
            .insert("archived".to_owned(), String::new());
        assert_eq!(base.merge_mutable(&other), Ok(Merged::Updated));
    }

    #[test]
    fn counts_skipped_files_per_reason_and_default_branch() {
        let mut skipped = SkippedFiles::default();
        skipped.count(SkipReason::TooLarge, BranchMask(0b1));
        skipped.count(SkipReason::TooLarge, BranchMask(0b10));
        skipped.count(SkipReason::Binary, BranchMask(0b11));
        skipped.count(SkipReason::TooSmall, BranchMask(0));
        skipped.count(SkipReason::TooManyTrigrams, BranchMask(0b1));
        assert_eq!(
            skipped,
            SkippedFiles {
                too_large: SkippedFileCount {
                    total: 2,
                    default_branch: 1
                },
                too_small: SkippedFileCount {
                    total: 1,
                    default_branch: 0
                },
                binary: SkippedFileCount {
                    total: 1,
                    default_branch: 1
                },
                too_many_trigrams: SkippedFileCount {
                    total: 1,
                    default_branch: 1
                },
            }
        );
    }

    #[test]
    fn repo_name_from_url_joins_host_and_path() {
        let name = |url: &str| RepoName::from(&url.parse::<GoUrl>().unwrap()).0;
        assert_eq!(name("https://github.com/foo/bar"), "github.com/foo/bar");
        assert_eq!(name("https://github.com/foo/bar/"), "github.com/foo/bar");
        assert_eq!(name("https://host:8080/a/../b"), "host:8080/b");
        assert_eq!(name("file:///srv/repo"), "/srv/repo");
    }

    #[test]
    fn priority_defaults_to_zero() {
        assert_eq!(Repository::default().priority(), 0.0);
    }
}
