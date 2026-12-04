//! Results of listing repositories (Go `zoekt.RepoList` and friends).

use crate::go_vec::GoVec;
use crate::metadata::IndexMetadata;
use crate::repository::{Repository, RepositoryBranch, SymbolIndex};

/// Statistics of one repository, or the aggregate of several.
#[derive(Debug, Clone, Default)]
pub struct RepoStats {
    pub repos: usize,
    pub shards: usize,
    pub documents: usize,
    pub index_bytes: u64,
    pub content_bytes: u64,
    pub file_content_bytes: u64,
    pub new_lines_count: u64,
    pub default_branch_new_lines_count: u64,
    pub other_branches_new_lines_count: u64,
}

impl RepoStats {
    /// Go `RepoStats.Add`. `repos` is not summed: one repository may span
    /// several shards.
    pub fn add(&mut self, other: &RepoStats) {
        self.shards += other.shards;
        self.index_bytes = self.index_bytes.wrapping_add(other.index_bytes);
        self.documents += other.documents;
        self.content_bytes = self.content_bytes.wrapping_add(other.content_bytes);
        self.file_content_bytes = self
            .file_content_bytes
            .wrapping_add(other.file_content_bytes);

        self.new_lines_count = self.new_lines_count.wrapping_add(other.new_lines_count);
        self.default_branch_new_lines_count = self
            .default_branch_new_lines_count
            .wrapping_add(other.default_branch_new_lines_count);
        self.other_branches_new_lines_count = self
            .other_branches_new_lines_count
            .wrapping_add(other.other_branches_new_lines_count);
    }
}

#[derive(Debug, Clone)]
pub struct RepoListEntry {
    pub repository: Repository,
    pub index_metadata: IndexMetadata,
    pub stats: RepoStats,
}

#[derive(Debug, Clone)]
pub struct MinimalRepoListEntry {
    pub has_symbols: SymbolIndex,
    pub branches: GoVec<RepositoryBranch>,
    pub index_time_unix: i64,
}

#[derive(Debug, Clone, Default)]
pub struct ReposMap(pub std::collections::HashMap<zoekt_query::RepoId, MinimalRepoListEntry>);

#[derive(Debug, Clone, Default)]
pub struct RepoList {
    pub repos: ListedRepos,
    pub repos_map: ListedReposMap,
    pub crashes: usize,
    pub stats: RepoStats,
}

/// Go's `Repos []*RepoListEntry`, where nil and empty differ.
#[derive(Debug, Clone, Default)]
pub enum ListedRepos {
    #[default]
    Unset,
    Entries(Vec<RepoListEntry>),
}

/// Go's `ReposMap`, where nil and empty differ.
#[derive(Debug, Clone, Default)]
pub enum ListedReposMap {
    #[default]
    Unset,
    Entries(ReposMap),
}
