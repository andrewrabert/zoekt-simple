//! Go NewDirectorySearcherFast: typeRepoSearcher over directorySearcher
//! over shardedSearcher, with its DirectoryWatcher, folded into one type.

use std::fmt;
use std::sync::Arc;

use zoekt_query::{Q, RepoSet, ResultType, Type, TypeChild};

use super::error::SearchError;
use super::set::ShardSet;
use super::watcher::DirectoryWatcher;
use crate::{
    IndexDir, ListOptions, ListedRepos, MatchTreeError, RepoList, SearchContext, SearchOptions,
    SearchResult,
};

/// The live set of shards in an index directory. Shards load in the
/// background, so searches answer (reporting a crash while not all shards
/// present at startup are loaded) right away.
#[derive(Debug)]
pub struct DirectorySearcher {
    _watcher: DirectoryWatcher,
    shards: Arc<ShardSet>,
}

impl DirectorySearcher {
    pub fn new(dir: IndexDir) -> DirectorySearcher {
        let shards = Arc::new(ShardSet::new());
        let watcher = DirectoryWatcher::start(dir, Arc::clone(&shards));
        DirectorySearcher {
            _watcher: watcher,
            shards,
        }
    }

    pub fn search(
        &self,
        ctx: &SearchContext,
        q: &Q,
        opts: &SearchOptions,
    ) -> Result<SearchResult, SearchError> {
        let (q, crashes) = self.resolve_type_repo(ctx, q)?;
        let mut result = self.shards.search(ctx, &q, opts)?;
        result.stats.crashes += crashes;
        Ok(result)
    }

    pub fn list(
        &self,
        ctx: &SearchContext,
        q: &Q,
        opts: &ListOptions,
    ) -> Result<RepoList, SearchError> {
        let (q, crashes) = self.resolve_type_repo(ctx, q)?;
        let mut list = self.shards.list(ctx, &q, opts)?;
        list.crashes += crashes;
        Ok(list)
    }

    /// Go typeRepoSearcher.eval: replaces each type:repo sub-query by the set
    /// of repository names it lists, innermost first. Returns the shards that
    /// crashed while listing, whose repositories are missing from the sets.
    fn resolve_type_repo(&self, ctx: &SearchContext, q: &Q) -> Result<(Q, usize), SearchError> {
        let mut crashes = 0;
        let q = q.clone().try_map(&mut |q: Q| -> Result<Q, SearchError> {
            let child = match q {
                Q::Type(Type {
                    kind: ResultType::Repo,
                    child,
                }) => child,
                other => return Ok(other),
            };
            let child = match child {
                TypeChild::Bound(child) => *child,
                TypeChild::Unbound => return Err(MatchTreeError::NilQuery.into()),
            };

            let list = self.shards.list(ctx, &child, &ListOptions::default())?;
            crashes += list.crashes;

            let set: RepoSet = match list.repos {
                ListedRepos::Entries(entries) => entries
                    .into_iter()
                    .map(|entry| entry.repository.name.0)
                    .collect(),
                ListedRepos::Unset => RepoSet::default(),
            };
            Ok(Q::RepoSet(set))
        })?;
        Ok((q, crashes))
    }
}

impl fmt::Display for DirectorySearcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("shardedSearcher")
    }
}
