//! The fan-out and merge half of Go shardedSearcher.List.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use super::error::SearchError;
use super::select::Selection;
use crate::{
    ListOptions, ListedRepos, ListedReposMap, MinimalRepoListEntry, RepoList, RepoListEntry,
    RepoName, RepoStats, ReposMap, SearchContext,
};

impl Selection {
    /// Lists every selected shard on up to one worker per CPU and merges the
    /// lists: a repository found in several shards appears once with summed
    /// stats, and the first entry per ID wins in the minimal map. The first
    /// shard error fails the whole list.
    pub(crate) fn list(
        self,
        ctx: &SearchContext,
        opts: &ListOptions,
    ) -> Result<RepoList, SearchError> {
        let Selection { shards, q } = self;

        let mut repos: Vec<RepoListEntry> = Vec::new();
        let mut positions: HashMap<RepoName, usize> = HashMap::new();
        let mut repos_map: HashMap<zoekt_query::RepoId, MinimalRepoListEntry> = HashMap::new();
        let mut crashes = 0;
        let mut stats = RepoStats::default();

        if !shards.is_empty() {
            let parallelism = std::thread::available_parallelism().map_or(1, |n| n.get());
            let workers = parallelism.min(shards.len());
            let next = AtomicUsize::new(0);
            let (shards, q, next) = (&shards, &q, &next);

            std::thread::scope(|scope| -> Result<(), SearchError> {
                let (tx, rx) = mpsc::channel();
                for _ in 0..workers {
                    let tx = tx.clone();
                    scope.spawn(move || {
                        while let Some(shard) = shards.get(next.fetch_add(1, Ordering::Relaxed)) {
                            if tx.send(shard.list(ctx, q, opts)).is_err() {
                                break;
                            }
                        }
                    });
                }
                drop(tx);

                for _ in 0..shards.len() {
                    let Ok(result) = rx.recv() else { break };
                    let list = result?;

                    crashes += list.crashes;
                    stats.add(&list.stats);

                    if let ListedRepos::Entries(entries) = list.repos {
                        for entry in entries {
                            match positions.entry(entry.repository.name.clone()) {
                                Entry::Occupied(position) => {
                                    repos[*position.get()].stats.add(&entry.stats)
                                }
                                Entry::Vacant(position) => {
                                    position.insert(repos.len());
                                    repos.push(entry);
                                }
                            }
                        }
                    }

                    if let ListedReposMap::Entries(ReposMap(entries)) = list.repos_map {
                        for (id, entry) in entries {
                            repos_map.entry(id).or_insert(entry);
                        }
                    }
                }

                Ok(())
            })?;
        }

        // A repository can span several shards, so the count comes from the
        // merged lists, not from the shards' Stats.Repos.
        stats.repos = repos.len() + repos_map.len();

        Ok(RepoList {
            repos: ListedRepos::Entries(repos),
            repos_map: ListedReposMap::Entries(ReposMap(repos_map)),
            crashes,
            stats,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::set::ShardSet;
    use crate::search::set::tests::{alpha_and_beta, loaded, repository, shard_file};
    use zoekt_query::Q;

    #[test]
    fn repository_spanning_shards_is_listed_once_with_summed_stats() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let set = ShardSet::new();
        set.load(vec![
            shard_file(first.path(), repository("alpha", 1), &[("a", "foo\n")]),
            shard_file(
                second.path(),
                repository("alpha", 1),
                &[("b", "x\n"), ("c", "y\n")],
            ),
        ]);
        let list = loaded(&set)
            .select(Q::Const(zoekt_query::Const::MatchAll))
            .list(&SearchContext::background(), &ListOptions::default())
            .unwrap();
        let ListedRepos::Entries(entries) = &list.repos else {
            panic!("expected repository entries");
        };
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].stats.shards, 2);
        assert_eq!(entries[0].stats.documents, 3);
        assert_eq!(list.stats.repos, 1);
        assert_eq!(list.stats.shards, 2);
        assert_eq!(list.stats.documents, 3);
    }

    #[test]
    fn minimal_map_keeps_one_entry_per_repository_id() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let set = ShardSet::new();
        set.load(vec![
            shard_file(first.path(), repository("alpha", 1), &[("a", "foo\n")]),
            shard_file(second.path(), repository("alpha", 1), &[("b", "foo\n")]),
        ]);
        let list = loaded(&set)
            .select(Q::Const(zoekt_query::Const::MatchAll))
            .list(&SearchContext::background(), &ListOptions::from(2))
            .unwrap();
        let ListedReposMap::Entries(map) = &list.repos_map else {
            panic!("expected a repository map");
        };
        assert_eq!(map.0.len(), 1);
        assert_eq!(list.stats.repos, 1);
    }

    #[test]
    fn empty_selection_lists_empty_collections() {
        let dir = tempfile::tempdir().unwrap();
        let set = alpha_and_beta(dir.path());
        let list = loaded(&set)
            .select("repo:gamma".parse().unwrap())
            .list(&SearchContext::background(), &ListOptions::default())
            .unwrap();
        assert!(matches!(&list.repos, ListedRepos::Entries(entries) if entries.is_empty()));
        assert!(matches!(&list.repos_map, ListedReposMap::Entries(map) if map.0.is_empty()));
        assert_eq!(list.stats.repos, 0);
        assert_eq!(list.crashes, 0);
    }
}
