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
