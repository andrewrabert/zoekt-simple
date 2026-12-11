//! Repository metadata (Go `zoekt.Repository` and friends).

use crate::document::SkipReason;
use crate::go_url::GoUrl;
use crate::go_vec::GoVec;
use crate::shard::branches::BranchMask;
use crate::shard::metadata::FileTombstones;
use crate::time::Timestamp;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct TenantId(pub i64);

/// A repository's name; never empty.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String", into = "String")]
pub struct RepoName(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("repository name is empty")]
pub struct EmptyRepoName;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct RepoUrl(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct RepoSource(pub String);

#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
pub struct SubRepoPath(pub String);

#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
pub struct BranchName(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct CommitId(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct CommitUrlTemplate(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct FileUrlTemplate(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct LineFragmentTemplate(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct IndexOptionsHash(pub String);

/// Importance of a repository; bigger is more important.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
pub struct Rank(pub u16);

/// An indexed branch: a name and the commit it pointed at.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct RepositoryBranch {
    pub name: BranchName,
    pub version: CommitId,
}

/// Repository metadata stored in every shard as a JSON object.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Repository {
    #[serde(rename = "TenantID", default)]
    pub tenant_id: TenantId,
    #[serde(rename = "ID", default)]
    pub id: zoekt_query::RepoId,
    pub name: RepoName,
    #[serde(rename = "URL", default)]
    pub url: RepoUrl,
    #[serde(default)]
    pub metadata: RepoMetadata,
    #[serde(default)]
    pub source: RepoSource,
    #[serde(default)]
    pub branches: GoVec<RepositoryBranch>,
    #[serde(default, deserialize_with = "crate::shard::json::null_as_default")]
    pub sub_repo_map: std::collections::BTreeMap<SubRepoPath, Repository>,
    #[serde(rename = "CommitURLTemplate", default)]
    pub commit_url_template: CommitUrlTemplate,
    #[serde(rename = "FileURLTemplate", default)]
    pub file_url_template: FileUrlTemplate,
    #[serde(default)]
    pub line_fragment_template: LineFragmentTemplate,
    #[serde(skip)]
    pub(crate) priority: f64,
    #[serde(default, deserialize_with = "crate::shard::json::null_as_default")]
    pub raw_config: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub rank: Rank,
    #[serde(default)]
    pub index_options: IndexOptionsHash,
    #[serde(default)]
    pub has_symbols: SymbolIndex,
    #[serde(default)]
    pub tombstone: Tombstone,
    #[serde(default)]
    pub latest_commit_date: Timestamp,
    /// Files removed from search; shards this crate writes have none.
    #[serde(default, skip_serializing)]
    pub(crate) file_tombstones: FileTombstones,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub skipped_files: SkippedFiles,
}

/// Documents skipped at index time, per reason (Go `zoekt.SkippedFiles`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SkippedFiles {
    #[serde(skip_serializing_if = "is_zero")]
    pub too_large: SkippedFileCount,
    #[serde(skip_serializing_if = "is_zero")]
    pub too_small: SkippedFileCount,
    #[serde(skip_serializing_if = "is_zero")]
    pub binary: SkippedFileCount,
    #[serde(skip_serializing_if = "is_zero")]
    pub too_many_trigrams: SkippedFileCount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SkippedFileCount {
    #[serde(skip_serializing_if = "is_zero")]
    pub total: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub default_branch: u64,
}

fn is_zero<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid repository ID {value:?}")]
pub struct ParseRepoIdError {
    value: String,
    #[source]
    source: std::num::ParseIntError,
}

/// Go's `Metadata map[string]string`, where nil and empty differ on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(
    from = "Option<std::collections::BTreeMap<String, String>>",
    into = "Option<std::collections::BTreeMap<String, String>>"
)]
pub enum RepoMetadata {
    #[default]
    Unset,
    Entries(std::collections::BTreeMap<String, String>),
}

/// Whether the repository has indexed ctags output (Go `HasSymbols`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(from = "bool", into = "bool")]
pub enum SymbolIndex {
    #[default]
    Absent,
    Indexed,
}

/// Whether the repository may be searched (Go `Tombstone`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(from = "bool", into = "bool")]
pub enum Tombstone {
    #[default]
    Searchable,
    Tombstoned,
}

impl From<Option<std::collections::BTreeMap<String, String>>> for RepoMetadata {
    fn from(entries: Option<std::collections::BTreeMap<String, String>>) -> RepoMetadata {
        entries.map_or(RepoMetadata::Unset, RepoMetadata::Entries)
    }
}

impl From<RepoMetadata> for Option<std::collections::BTreeMap<String, String>> {
    fn from(metadata: RepoMetadata) -> Option<std::collections::BTreeMap<String, String>> {
        match metadata {
            RepoMetadata::Unset => None,
            RepoMetadata::Entries(entries) => Some(entries),
        }
    }
}

impl From<bool> for SymbolIndex {
    fn from(has_symbols: bool) -> SymbolIndex {
        if has_symbols {
            SymbolIndex::Indexed
        } else {
            SymbolIndex::Absent
        }
    }
}

impl From<SymbolIndex> for bool {
    fn from(symbols: SymbolIndex) -> bool {
        symbols == SymbolIndex::Indexed
    }
}

impl From<bool> for Tombstone {
    fn from(tombstoned: bool) -> Tombstone {
        if tombstoned {
            Tombstone::Tombstoned
        } else {
            Tombstone::Searchable
        }
    }
}

impl From<Tombstone> for bool {
    fn from(tombstone: Tombstone) -> bool {
        tombstone == Tombstone::Tombstoned
    }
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
    /// A repository known only by its name; every other field is empty.
    pub fn new(name: RepoName) -> Repository {
        Repository {
            tenant_id: TenantId::default(),
            id: zoekt_query::RepoId::default(),
            name,
            url: RepoUrl::default(),
            metadata: RepoMetadata::default(),
            source: RepoSource::default(),
            branches: GoVec::default(),
            sub_repo_map: std::collections::BTreeMap::new(),
            commit_url_template: CommitUrlTemplate::default(),
            file_url_template: FileUrlTemplate::default(),
            line_fragment_template: LineFragmentTemplate::default(),
            priority: 0.0,
            raw_config: std::collections::BTreeMap::new(),
            rank: Rank::default(),
            index_options: IndexOptionsHash::default(),
            has_symbols: SymbolIndex::default(),
            tombstone: Tombstone::default(),
            latest_commit_date: Timestamp::default(),
            file_tombstones: FileTombstones::default(),
            skipped_files: SkippedFiles::default(),
        }
    }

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

impl RepoName {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for RepoName {
    type Error = EmptyRepoName;

    fn try_from(name: String) -> Result<RepoName, EmptyRepoName> {
        if name.is_empty() {
            return Err(EmptyRepoName);
        }
        Ok(RepoName(name))
    }
}

impl From<RepoName> for String {
    fn from(name: RepoName) -> String {
        name.0
    }
}

impl TryFrom<&GoUrl> for RepoName {
    type Error = EmptyRepoName;

    /// Go `filepath.Join(u.Host, u.Path)`.
    fn try_from(url: &GoUrl) -> Result<RepoName, EmptyRepoName> {
        RepoName::try_from(GoUrl::join_segments(&[url.host(), url.path()]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shard::branches::BranchMask;

    fn repo(id: u32, name: &str) -> Repository {
        Repository {
            id: zoekt_query::RepoId::from(id),
            ..Repository::new(RepoName::try_from(name.to_owned()).unwrap())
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
        let name =
            |url: &str| String::from(RepoName::try_from(&url.parse::<GoUrl>().unwrap()).unwrap());
        assert_eq!(name("https://github.com/foo/bar"), "github.com/foo/bar");
        assert_eq!(name("https://github.com/foo/bar/"), "github.com/foo/bar");
        assert_eq!(name("https://host:8080/a/../b"), "host:8080/b");
        assert_eq!(name("file:///srv/repo"), "/srv/repo");
    }

    #[test]
    fn a_url_without_host_or_path_names_no_repository() {
        assert_eq!(
            RepoName::try_from(&"mailto:".parse::<GoUrl>().unwrap()),
            Err(EmptyRepoName)
        );
    }

    #[test]
    fn an_empty_name_is_not_a_repository_name() {
        assert_eq!(RepoName::try_from(String::new()), Err(EmptyRepoName));
    }

    #[test]
    fn a_name_keeps_its_text() {
        let name = RepoName::try_from(String::from("github.com/a/b")).unwrap();
        assert_eq!(name.as_str(), "github.com/a/b");
        assert_eq!(String::from(name), "github.com/a/b");
    }

    #[test]
    fn priority_defaults_to_zero() {
        assert_eq!(
            Repository::new(RepoName::try_from(String::from("repo")).unwrap()).priority(),
            0.0
        );
    }
}
