//! Go indexData.List (index/eval.go): the repositories of this shard that
//! match a query.

use std::collections::HashSet;

use zoekt_query::{Const, Q};

use crate::context::SearchContext;
use crate::eval::error::EvalError;
use crate::options::{ListOptions, MatchLimit, RepoListField, SearchOptions};
use crate::repo_list::{
    ListedRepos, ListedReposMap, MinimalRepoListEntry, RepoList, RepoListEntry, ReposMap,
};
use crate::repository::{RepoName, Tombstone};
use crate::shard::data::Shard;

impl Shard {
    pub(crate) fn list(
        &self,
        ctx: &SearchContext,
        q: &Q,
        opts: &ListOptions,
    ) -> Result<RepoList, EvalError> {
        let found: Found = match self.simplify(q.clone()) {
            Q::Const(Const::MatchNothing) => return Ok(RepoList::default()),
            Q::Const(Const::MatchAll) => Found::All,
            q => {
                let search_opts = SearchOptions {
                    shard_repo_max_match_count: MatchLimit(1),
                    ..SearchOptions::default()
                };
                let result = self.search(ctx, &q, &search_opts)?;
                Found::Repos(
                    result
                        .files
                        .iter()
                        .map(|file| file.repository.clone())
                        .collect(),
                )
            }
        };

        let field = opts.field()?;
        let mut list = RepoList::default();
        match field {
            RepoListField::Repos => list.repos = ListedRepos::Entries(Vec::new()),
            RepoListField::ReposMap => {
                list.repos_map = ListedReposMap::Entries(ReposMap::default())
            }
        }

        for entry in self.repos().iter().map(|repo| repo.list_entry()) {
            if entry.repository.tombstone == Tombstone::Tombstoned {
                continue;
            }
            let included = match &found {
                Found::All => true,
                Found::Repos(names) => names.contains(&entry.repository.name),
            };
            if !included {
                continue;
            }
            list.stats.add(&entry.stats);

            // Backwards compatibility for entries without an ID.
            if entry.repository.id == zoekt_query::RepoId::default() {
                push_repo(&mut list.repos, entry);
                continue;
            }
            match field {
                RepoListField::Repos => push_repo(&mut list.repos, entry),
                RepoListField::ReposMap => {
                    if let ListedReposMap::Entries(map) = &mut list.repos_map {
                        map.0.insert(
                            entry.repository.id,
                            MinimalRepoListEntry {
                                has_symbols: entry.repository.has_symbols,
                                branches: entry.repository.branches.clone(),
                                index_time_unix: entry.index_metadata.index_time.unix_seconds(),
                            },
                        );
                    }
                }
            }
        }

        // Only one of the two fields is populated; its size is the number of
        // repositories of the shard.
        let repos = match &list.repos {
            ListedRepos::Entries(entries) => entries.len(),
            ListedRepos::Unset => 0,
        };
        let mapped = match &list.repos_map {
            ListedReposMap::Entries(map) => map.0.len(),
            ListedReposMap::Unset => 0,
        };
        list.stats.repos = repos + mapped;

        Ok(list)
    }
}

/// The repositories a query matched.
enum Found {
    All,
    Repos(HashSet<RepoName>),
}

/// Go's append to RepoList.Repos, which starts a nil list.
fn push_repo(repos: &mut ListedRepos, entry: &RepoListEntry) {
    match repos {
        ListedRepos::Entries(entries) => entries.push(entry.clone()),
        ListedRepos::Unset => *repos = ListedRepos::Entries(vec![entry.clone()]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Document, DocumentContent, Indexability, ShardDocument};
    use crate::file_match::FileName;
    use crate::go_vec::GoVec;
    use crate::metadata::ShardId;
    use crate::options::ListFieldError;
    use crate::repo_list::RepoStats;
    use crate::repository::{
        BranchName, CommitId, RepoName, Repository, RepositoryBranch, SubRepoPath,
    };
    use crate::shard::file::IndexFile;
    use crate::shard::shard_builder::ShardBuilder;
    use crate::time::Timestamp;

    /// Repository "repo" with ID 7 and branch "main".
    fn repository() -> Repository {
        Repository {
            id: zoekt_query::RepoId::from(7),
            branches: GoVec(vec![RepositoryBranch {
                name: BranchName("main".to_owned()),
                version: CommitId("abc123".to_owned()),
            }]),
            ..Repository::new(RepoName::try_from("repo".to_owned()).unwrap())
        }
    }

    /// A loaded shard of the repository holding one Go file, "main.go",
    /// that mentions "needle".
    fn shard(repository: Repository) -> (tempfile::TempDir, Shard) {
        let mut builder = ShardBuilder::new(
            repository,
            Timestamp::default(),
            ShardId("shard".to_owned()),
        )
        .unwrap();
        let document = Document {
            name: FileName::from(b"main.go".to_vec()),
            sub_repo_path: SubRepoPath::default(),
            branches: vec![BranchName("main".to_owned())],
            content: DocumentContent::Bytes(b"package main\n\nfunc needle() {}\n".to_vec()),
        };
        builder
            .add(ShardDocument::classify(document, Indexability::Indexable))
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("repo_v16.00000.zoekt");
        builder
            .write(std::fs::File::create(&path).unwrap())
            .unwrap();
        let shard = Shard::load(IndexFile::open(&path).unwrap()).unwrap();
        (dir, shard)
    }

    fn list(shard: &Shard, query: &str, field: i64) -> Result<RepoList, EvalError> {
        let q: Q = query.parse().unwrap();
        shard.list(&SearchContext::background(), &q, &ListOptions::from(field))
    }

    fn listed_names(list: &RepoList) -> Vec<String> {
        match &list.repos {
            ListedRepos::Entries(entries) => entries
                .iter()
                .map(|entry| entry.repository.name.as_str().to_owned())
                .collect(),
            ListedRepos::Unset => panic!("repos is unset"),
        }
    }

    #[test]
    fn content_match_lists_the_repository_with_its_stats() {
        let (_dir, shard) = shard(repository());
        let list = list(&shard, "needle", 0).unwrap();
        assert_eq!(listed_names(&list), vec!["repo".to_owned()]);
        assert!(matches!(list.repos_map, ListedReposMap::Unset));
        let entry_stats = shard.repos()[0].list_entry().stats.clone();
        assert_eq!(
            format!("{:?}", list.stats),
            format!(
                "{:?}",
                RepoStats {
                    repos: 1,
                    ..entry_stats
                }
            )
        );
        assert_eq!(list.stats.documents, 1);
        assert_eq!(list.crashes, 0);
    }

    #[test]
    fn content_miss_lists_an_empty_set() {
        let (_dir, shard) = shard(repository());
        let list = list(&shard, "haystack", 0).unwrap();
        assert!(listed_names(&list).is_empty());
        assert_eq!(
            format!("{:?}", list.stats),
            format!("{:?}", RepoStats::default())
        );
    }

    #[test]
    fn repository_atom_matching_every_repository_lists_without_searching() {
        let (_dir, shard) = shard(repository());
        let list = list(&shard, "repo:^repo$", 0).unwrap();
        assert_eq!(listed_names(&list), vec!["repo".to_owned()]);
        assert_eq!(list.stats.repos, 1);
    }

    #[test]
    fn repository_atom_matching_nothing_returns_an_unset_list() {
        let (_dir, shard) = shard(repository());
        let list = list(&shard, "repo:other", 0).unwrap();
        assert!(matches!(list.repos, ListedRepos::Unset));
        assert!(matches!(list.repos_map, ListedReposMap::Unset));
        assert_eq!(
            format!("{:?}", list.stats),
            format!("{:?}", RepoStats::default())
        );
    }

    #[test]
    fn repos_map_field_lists_minimal_entries_by_id() {
        let (_dir, shard) = shard(repository());
        let list = list(&shard, "needle", 2).unwrap();
        assert!(matches!(list.repos, ListedRepos::Unset));
        let ListedReposMap::Entries(map) = &list.repos_map else {
            panic!("repos map is unset");
        };
        assert_eq!(map.0.len(), 1);
        let entry = &map.0[&zoekt_query::RepoId::from(7)];
        let listed = shard.repos()[0].list_entry();
        assert_eq!(entry.branches, repository().branches);
        assert_eq!(entry.has_symbols, listed.repository.has_symbols);
        assert_eq!(
            entry.index_time_unix,
            listed.index_metadata.index_time.unix_seconds()
        );
        assert_eq!(list.stats.repos, 1);
    }

    #[test]
    fn repository_without_id_is_listed_in_repos_even_for_the_map() {
        let (_dir, shard) = shard(Repository {
            id: zoekt_query::RepoId::default(),
            ..repository()
        });
        let list = list(&shard, "needle", 2).unwrap();
        assert_eq!(listed_names(&list), vec!["repo".to_owned()]);
        let ListedReposMap::Entries(map) = &list.repos_map else {
            panic!("repos map is unset");
        };
        assert!(map.0.is_empty());
        assert_eq!(list.stats.repos, 1);
    }

    #[test]
    fn tombstoned_repository_is_never_listed() {
        let (_dir, shard) = shard(Repository {
            tombstone: Tombstone::Tombstoned,
            ..repository()
        });
        let list = list(&shard, "repo:repo", 0).unwrap();
        assert!(listed_names(&list).is_empty());
        assert_eq!(
            format!("{:?}", list.stats),
            format!("{:?}", RepoStats::default())
        );
    }

    #[test]
    fn retired_minimal_field_is_an_error() {
        let (_dir, shard) = shard(repository());
        assert!(matches!(
            list(&shard, "needle", 1),
            Err(EvalError::ListField(
                ListFieldError::MinimalNoLongerSupported
            ))
        ));
    }

    #[test]
    fn unknown_field_is_an_error() {
        let (_dir, shard) = shard(repository());
        assert!(matches!(
            list(&shard, "repo:repo", 5),
            Err(EvalError::ListField(ListFieldError::Unknown(5)))
        ));
    }

    #[test]
    fn field_is_not_checked_when_no_repository_can_match() {
        let (_dir, shard) = shard(repository());
        let list = list(&shard, "repo:other", 5).unwrap();
        assert!(matches!(list.repos, ListedRepos::Unset));
    }
}
