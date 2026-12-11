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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adding_stats_sums_everything_except_repository_count() {
        let mut total = RepoStats {
            repos: 1,
            shards: 1,
            documents: 10,
            index_bytes: 100,
            content_bytes: 1000,
            file_content_bytes: 900,
            new_lines_count: 50,
            default_branch_new_lines_count: 40,
            other_branches_new_lines_count: 10,
        };
        total.add(&RepoStats {
            repos: 5,
            shards: 2,
            documents: 3,
            index_bytes: 7,
            content_bytes: 11,
            file_content_bytes: 13,
            new_lines_count: 17,
            default_branch_new_lines_count: 19,
            other_branches_new_lines_count: 23,
        });
        assert_eq!(total.repos, 1);
        assert_eq!(total.shards, 3);
        assert_eq!(total.documents, 13);
        assert_eq!(total.index_bytes, 107);
        assert_eq!(total.content_bytes, 1011);
        assert_eq!(total.file_content_bytes, 913);
        assert_eq!(total.new_lines_count, 67);
        assert_eq!(total.default_branch_new_lines_count, 59);
        assert_eq!(total.other_branches_new_lines_count, 33);
    }

    #[test]
    fn byte_counts_wrap_like_go_unsigned_arithmetic() {
        let mut total = RepoStats {
            index_bytes: u64::MAX,
            ..RepoStats::default()
        };
        total.add(&RepoStats {
            index_bytes: 2,
            ..RepoStats::default()
        });
        assert_eq!(total.index_bytes, 1);
    }

    #[test]
    fn listing_fields_default_to_unset() {
        let list = RepoList::default();
        assert!(matches!(list.repos, ListedRepos::Unset));
        assert!(matches!(list.repos_map, ListedReposMap::Unset));
        assert_eq!(list.crashes, 0);
    }
}
