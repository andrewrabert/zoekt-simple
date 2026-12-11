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
                    .map(|entry| String::from(entry.repository.name))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::set::tests::{repository, shard_file};
    use std::time::{Duration, Instant};

    /// A searcher over alpha (contains "foo"), beta (contains "foo") and
    /// gamma (no "foo"), once its startup load has finished.
    fn searcher(dir: &std::path::Path) -> DirectorySearcher {
        shard_file(dir, repository("alpha", 1), &[("a.go", "func foo() {}\n")]);
        shard_file(
            dir,
            repository("beta", 2),
            &[("foo.go", "foo foo\n"), ("b.md", "bar\n")],
        );
        shard_file(dir, repository("gamma", 3), &[("g.txt", "bar\n")]);
        let searcher = DirectorySearcher::new(IndexDir::from(dir.to_path_buf()));
        let ctx = SearchContext::background();
        let deadline = Instant::now() + Duration::from_secs(10);
        while searcher
            .list(
                &ctx,
                &Q::Const(zoekt_query::Const::MatchAll),
                &ListOptions::default(),
            )
            .unwrap()
            .crashes
            > 0
        {
            assert!(Instant::now() < deadline, "shards did not load");
            std::thread::sleep(Duration::from_millis(20));
        }
        searcher
    }

    fn search(searcher: &DirectorySearcher, query: &str) -> Result<SearchResult, SearchError> {
        let q: Q = query.parse().unwrap();
        searcher.search(&SearchContext::background(), &q, &SearchOptions::default())
    }

    fn repos(result: &SearchResult) -> Vec<String> {
        let mut names: Vec<String> = result
            .files
            .iter()
            .map(|f| f.repository.as_str().to_owned())
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    #[test]
    fn searches_the_shards_of_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        let searcher = searcher(dir.path());
        let result = search(&searcher, "foo").unwrap();
        assert_eq!(repos(&result), ["alpha", "beta"]);
        assert_eq!(result.stats.crashes, 0);
        assert_eq!(result.files[0].file_name.to_string(), "foo.go");
    }

    #[test]
    fn type_repo_resolves_to_the_repositories_it_lists() {
        let dir = tempfile::tempdir().unwrap();
        let searcher = searcher(dir.path());
        let q: Q = "type:repo foo".parse().unwrap();
        let (resolved, crashes) = searcher
            .resolve_type_repo(&SearchContext::background(), &q)
            .unwrap();
        assert_eq!(crashes, 0);
        assert_eq!(
            resolved.to_string(),
            Q::RepoSet(RepoSet::from_iter(["alpha".to_owned(), "beta".to_owned()])).to_string()
        );
    }

    #[test]
    fn type_repo_subquery_restricts_the_outer_search() {
        let dir = tempfile::tempdir().unwrap();
        let searcher = searcher(dir.path());
        let result = search(&searcher, "bar (type:repo foo)").unwrap();
        assert_eq!(repos(&result), ["beta"]);
    }

    #[test]
    fn unbound_type_repo_is_a_missing_subquery() {
        let dir = tempfile::tempdir().unwrap();
        let searcher = searcher(dir.path());
        let q = Q::Type(Type {
            kind: ResultType::Repo,
            child: TypeChild::Unbound,
        });
        assert!(matches!(
            searcher.search(&SearchContext::background(), &q, &SearchOptions::default()),
            Err(SearchError::MatchTree(MatchTreeError::NilQuery))
        ));
    }

    #[test]
    fn lists_repositories_matching_the_query() {
        let dir = tempfile::tempdir().unwrap();
        let searcher = searcher(dir.path());
        let q: Q = "bar".parse().unwrap();
        let list = searcher
            .list(&SearchContext::background(), &q, &ListOptions::default())
            .unwrap();
        let ListedRepos::Entries(entries) = list.repos else {
            panic!("expected repository entries");
        };
        let mut names: Vec<String> = entries
            .into_iter()
            .map(|e| String::from(e.repository.name))
            .collect();
        names.sort_unstable();
        assert_eq!(names, ["beta", "gamma"]);
    }

    #[test]
    fn displays_as_go_sharded_searcher() {
        let dir = tempfile::tempdir().unwrap();
        let searcher = DirectorySearcher::new(IndexDir::from(dir.path().to_path_buf()));
        assert_eq!(searcher.to_string(), "shardedSearcher");
    }
}
