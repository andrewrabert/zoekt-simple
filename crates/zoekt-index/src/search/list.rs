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
