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
