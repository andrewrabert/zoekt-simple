//! Go shardedSearcher: the live set of loaded shards, searched and listed
//! as one.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Instant;

use super::collect::{Aggregate, Collector};
use super::error::SearchError;
use super::ranked::RankedShard;
use super::sched::{Admission, Scheduler};
use crate::context::SearchPurpose;
use crate::shard::data::Shard;
use crate::{
    GoSort, ListOptions, NanoDuration, RepoList, SchedulingClass, SearchContext, SearchOptions,
    SearchResult, ShardPath,
};

/// Whether every shard present at startup has been loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Readiness {
    Loading,
    Ready,
}

/// What happens to one shard path in [`ShardSet::replace`].
#[derive(Debug)]
pub(crate) enum ShardChange {
    Loaded(Box<Shard>),
    Dropped,
}

/// A snapshot of the ranked shards (Go loaded).
#[derive(Debug, Clone)]
pub(crate) struct Loaded {
    pub(crate) shards: Arc<[Arc<RankedShard>]>,
    pub(crate) readiness: Readiness,
}

#[derive(Debug)]
pub(crate) struct ShardSet {
    scheduler: Scheduler,
    shards: Mutex<HashMap<ShardPath, Arc<RankedShard>>>,
    ready: RwLock<Readiness>,
    ranked: RwLock<Arc<[Arc<RankedShard>]>>,
}

impl ShardSet {
    pub(crate) fn new() -> ShardSet {
        let capacity = std::thread::available_parallelism().unwrap_or(NonZeroUsize::MIN);
        ShardSet {
            scheduler: Scheduler::new(capacity),
            shards: Mutex::new(HashMap::new()),
            ready: RwLock::new(Readiness::Loading),
            ranked: RwLock::new(Arc::from(Vec::new())),
        }
    }

    /// Go shardedSearcher.Search.
    pub(crate) fn search(
        &self,
        ctx: &SearchContext,
        q: &zoekt_query::Q,
        opts: &SearchOptions,
    ) -> Result<SearchResult, SearchError> {
        let admission = match ctx.purpose() {
            SearchPurpose::Query => Admission::Shed,
            SearchPurpose::HealthCheck => Admission::HealthCheck,
        };
        // MaxWallTime counts from the request's arrival, so it also bounds
        // the wait for the scheduler.
        let ctx = match opts.max_wall_time {
            NanoDuration(0) => ctx.with_cancel(),
            limit => ctx.with_timeout(limit),
        };

        let mut collector = Collector::new(opts);

        let start = Instant::now();
        let mut process = self
            .scheduler
            .acquire(&ctx, opts.scheduling_class, admission)?;
        let wait = start.elapsed();
        let start = Instant::now();

        let loaded = self.loaded();
        loaded
            .select(q.clone())
            .search(&ctx, &mut process, opts, &mut collector)?;

        let mut aggregate = match collector.finish() {
            Aggregate::Collected(result) => *result,
            Aggregate::Empty => SearchResult::default(),
        };

        if loaded.readiness == Readiness::Loading {
            // We may have missed results due to not being fully loaded.
            aggregate.stats.crashes += 1;
        }

        aggregate.stats.wait = NanoDuration::from(wait);
        aggregate.stats.duration = NanoDuration::from(start.elapsed());

        Ok(aggregate)
    }

    /// Go shardedSearcher.List. List is never shed: clients use it to learn
    /// what is indexed.
    pub(crate) fn list(
        &self,
        ctx: &SearchContext,
        q: &zoekt_query::Q,
        opts: &ListOptions,
    ) -> Result<RepoList, SearchError> {
        let q = q.clone().simplify();

        let _process =
            self.scheduler
                .acquire(ctx, SchedulingClass::Interactive, Admission::Wait)?;

        let loaded = self.loaded();
        let mut list = loaded.select(q).list(ctx, opts)?;

        if loaded.readiness == Readiness::Loading {
            // We may have missed results due to not being fully loaded.
            list.crashes += 1;
        }

        Ok(list)
    }

    /// Applies a batch of loaded and dropped shards and re-ranks the set.
    /// Dropped shards close once the last search holding them finishes.
    pub(crate) fn replace(&self, changes: HashMap<ShardPath, ShardChange>) {
        if changes.is_empty() {
            return;
        }

        let mut shards = self.shards.lock().unwrap_or_else(PoisonError::into_inner);
        for (path, change) in changes {
            match change {
                ShardChange::Loaded(shard) => {
                    shards.insert(path, Arc::new(RankedShard::new(*shard)));
                }
                ShardChange::Dropped => {
                    shards.remove(&path);
                }
            }
        }

        let mut ranked: Vec<Arc<RankedShard>> = shards.values().cloned().collect();
        ranked.go_sort_by(|a, b| a.rank_order(b));

        *self.ranked.write().unwrap_or_else(PoisonError::into_inner) = Arc::from(ranked);
    }

    /// Called once every shard present at startup has been passed to
    /// [`ShardSet::replace`]; from then on results stop reporting a crash.
    pub(crate) fn mark_ready(&self) {
        *self.ready.write().unwrap_or_else(PoisonError::into_inner) = Readiness::Ready;
    }

    fn loaded(&self) -> Loaded {
        // Readiness is read before the ranked shards so a ready snapshot
        // always holds the final startup set.
        let readiness = *self.ready.read().unwrap_or_else(PoisonError::into_inner);
        let shards = Arc::clone(&self.ranked.read().unwrap_or_else(PoisonError::into_inner));
        Loaded { shards, readiness }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::document::{Document, DocumentContent, Indexability, ShardDocument};
    use crate::shard::shard_builder::ShardBuilder;
    use crate::{
        BranchName, CommitId, FileName, GoVec, IndexDir, ListedRepos, ListedReposMap, RepoName,
        Repository, RepositoryBranch, ShardId, SubRepoPath, Timestamp,
    };
    use zoekt_query::Q;

    /// Repository \`name\` with ID \`id\` and one branch, "main".
    pub(crate) fn repository(name: &str, id: u32) -> Repository {
        Repository {
            id: zoekt_query::RepoId::from(id),
            branches: GoVec(vec![RepositoryBranch {
                name: BranchName("main".to_owned()),
                version: CommitId("abc".to_owned()),
            }]),
            ..Repository::new(RepoName::try_from(name.to_owned()).unwrap())
        }
    }

    /// Writes shard 0 of \`repository\` into \`dir\` holding the (name,
    /// content) documents on branch "main"; symbols are not extracted.
    pub(crate) fn shard_file(
        dir: &std::path::Path,
        repository: Repository,
        documents: &[(&str, &str)],
    ) -> ShardPath {
        let path = ShardPath::new(
            &IndexDir::from(dir.to_path_buf()),
            &repository.name,
            crate::shard::path::ShardNumber(0),
        );
        let mut builder = ShardBuilder::new(
            repository,
            Timestamp::default(),
            ShardId("shard".to_owned()),
        )
        .unwrap();
        for (name, content) in documents {
            let document = Document {
                name: FileName::from(name.as_bytes().to_vec()),
                sub_repo_path: SubRepoPath::default(),
                branches: vec![BranchName("main".to_owned())],
                content: DocumentContent::Bytes(content.as_bytes().to_vec()),
            };
            builder
                .add(ShardDocument::classify(document, Indexability::Indexable))
                .unwrap();
        }
        builder
            .write(std::fs::File::create(path.as_path()).unwrap())
            .unwrap();
        path
    }

    /// A ready shard set of an "alpha" (ID 1) and a "beta" (ID 2) repository.
    pub(crate) fn alpha_and_beta(dir: &std::path::Path) -> ShardSet {
        let set = ShardSet::new();
        set.load(vec![
            shard_file(dir, repository("alpha", 1), &[("a.go", "func foo() {}\n")]),
            shard_file(
                dir,
                repository("beta", 2),
                &[("foo.go", "foo foo\n"), ("c.md", "nothing\n")],
            ),
        ]);
        set
    }

    /// The ranked snapshot, for tests of the modules that consume it.
    pub(crate) fn loaded(set: &ShardSet) -> Loaded {
        set.loaded()
    }

    fn search(set: &ShardSet, query: &str) -> Result<SearchResult, SearchError> {
        let q: Q = query.parse().unwrap();
        set.search(&SearchContext::background(), &q, &SearchOptions::default())
    }

    fn file_names(result: &SearchResult) -> Vec<(String, String)> {
        result
            .files
            .iter()
            .map(|f| (f.repository.as_str().to_owned(), f.file_name.to_string()))
            .collect()
    }

    fn ranked_names(set: &ShardSet) -> Vec<String> {
        set.loaded()
            .shards
            .iter()
            .map(|shard| {
                shard
                    .repos()
                    .next()
                    .map_or(String::new(), |r| r.name.as_str().to_owned())
            })
            .collect()
    }

    #[test]
    fn new_set_is_loading_and_empty() {
        let set = ShardSet::new();
        let loaded = set.loaded();
        assert_eq!(loaded.readiness, Readiness::Loading);
        assert!(loaded.shards.is_empty());
    }

    #[test]
    fn searches_every_shard_and_ranks_files_together() {
        let dir = tempfile::tempdir().unwrap();
        let set = alpha_and_beta(dir.path());
        let result = search(&set, "foo").unwrap();
        assert_eq!(
            file_names(&result),
            [
                ("beta".to_owned(), "foo.go".to_owned()),
                ("alpha".to_owned(), "a.go".to_owned())
            ]
        );
        assert_eq!(result.stats.crashes, 0);
        assert_eq!(result.stats.shards_scanned, 2);
        assert_eq!(result.stats.match_count, 2);
        assert_eq!(
            result
                .repo_urls
                .keys()
                .map(|r| r.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "beta"]
        );
    }

    #[test]
    fn search_before_startup_load_finishes_reports_a_crash() {
        let dir = tempfile::tempdir().unwrap();
        let set = ShardSet::new();
        let path = shard_file(dir.path(), repository("alpha", 1), &[("a.go", "foo\n")]);
        let shard = Shard::open(&path).unwrap();
        set.replace(HashMap::from([(
            path,
            ShardChange::Loaded(Box::new(shard)),
        )]));
        let result = search(&set, "foo").unwrap();
        assert_eq!(result.files.len(), 1);
        assert_eq!(result.stats.crashes, 1);

        set.mark_ready();
        assert_eq!(search(&set, "foo").unwrap().stats.crashes, 0);
    }

    #[test]
    fn empty_set_finds_nothing() {
        let set = ShardSet::new();
        set.mark_ready();
        let result = search(&set, "foo").unwrap();
        assert!(result.files.is_empty());
        assert_eq!(result.stats.crashes, 0);
    }

    #[test]
    fn shards_rank_by_priority_then_repository_name() {
        let dir = tempfile::tempdir().unwrap();
        let mut important = repository("zeta", 3);
        important
            .raw_config
            .insert("priority".to_owned(), "10".to_owned());
        let set = ShardSet::new();
        set.load(vec![
            shard_file(dir.path(), repository("beta", 2), &[("b", "x\n")]),
            shard_file(dir.path(), important, &[("z", "x\n")]),
            shard_file(dir.path(), repository("alpha", 1), &[("a", "x\n")]),
        ]);
        assert_eq!(ranked_names(&set), ["zeta", "alpha", "beta"]);
    }

    #[test]
    fn replacing_a_path_reloads_and_dropping_removes_it() {
        let dir = tempfile::tempdir().unwrap();
        let set = alpha_and_beta(dir.path());
        let alpha = ShardPath::new(
            &IndexDir::from(dir.path().to_path_buf()),
            &RepoName::try_from("alpha".to_owned()).unwrap(),
            crate::shard::path::ShardNumber(0),
        );
        set.replace(HashMap::from([(alpha, ShardChange::Dropped)]));
        assert_eq!(ranked_names(&set), ["beta"]);
        assert_eq!(
            file_names(&search(&set, "foo").unwrap()),
            [("beta".to_owned(), "foo.go".to_owned())]
        );
    }

    #[test]
    fn empty_change_batch_keeps_the_ranking() {
        let dir = tempfile::tempdir().unwrap();
        let set = alpha_and_beta(dir.path());
        let before = set.loaded().shards;
        set.replace(HashMap::new());
        assert!(Arc::ptr_eq(&before, &set.loaded().shards));
    }

    #[test]
    fn repository_filter_searches_only_selected_shards() {
        let dir = tempfile::tempdir().unwrap();
        let set = alpha_and_beta(dir.path());
        let result = search(&set, "repo:alpha foo").unwrap();
        assert_eq!(
            file_names(&result),
            [("alpha".to_owned(), "a.go".to_owned())]
        );
        assert_eq!(result.stats.shards_scanned, 1);
    }

    #[test]
    fn unresolved_type_repo_fails_the_search() {
        let dir = tempfile::tempdir().unwrap();
        let set = alpha_and_beta(dir.path());
        assert!(matches!(
            search(&set, "type:repo foo"),
            Err(SearchError::MatchTree(
                crate::MatchTreeError::UnresolvedTypeRepo
            ))
        ));
    }

    #[test]
    fn canceled_search_is_rejected_by_the_scheduler() {
        let dir = tempfile::tempdir().unwrap();
        let set = alpha_and_beta(dir.path());
        let ctx = SearchContext::background().with_cancel();
        ctx.cancel();
        let q: Q = "foo".parse().unwrap();
        assert!(matches!(
            set.search(&ctx, &q, &SearchOptions::default()),
            Err(SearchError::Context(crate::ContextError::Canceled))
        ));
    }

    #[test]
    fn health_check_search_bypasses_the_queues() {
        let dir = tempfile::tempdir().unwrap();
        let set = alpha_and_beta(dir.path());
        let q: Q = "foo".parse().unwrap();
        let ctx = SearchContext::background().with_health_check();
        let result = set.search(&ctx, &q, &SearchOptions::default()).unwrap();
        assert_eq!(result.files.len(), 2);
    }

    #[test]
    fn display_limit_truncates_the_merged_result() {
        let dir = tempfile::tempdir().unwrap();
        let set = alpha_and_beta(dir.path());
        let q: Q = "foo".parse().unwrap();
        let opts = SearchOptions {
            max_doc_display_count: crate::DocLimit(1),
            ..SearchOptions::default()
        };
        let result = set.search(&SearchContext::background(), &q, &opts).unwrap();
        assert_eq!(
            file_names(&result),
            [("beta".to_owned(), "foo.go".to_owned())]
        );
        assert_eq!(result.stats.match_count, 2);
    }

    #[test]
    fn list_returns_matching_repositories_with_stats() {
        let dir = tempfile::tempdir().unwrap();
        let set = alpha_and_beta(dir.path());
        let q: Q = "nothing".parse().unwrap();
        let list = set
            .list(&SearchContext::background(), &q, &ListOptions::default())
            .unwrap();
        let ListedRepos::Entries(entries) = &list.repos else {
            panic!("expected repository entries");
        };
        assert_eq!(
            entries
                .iter()
                .map(|e| e.repository.name.as_str())
                .collect::<Vec<_>>(),
            ["beta"]
        );
        assert_eq!(entries[0].stats.documents, 2);
        assert_eq!(entries[0].stats.shards, 1);
        assert_eq!(list.stats.repos, 1);
        assert_eq!(list.crashes, 0);
    }

    #[test]
    fn list_of_minimal_entries_fills_the_map() {
        let dir = tempfile::tempdir().unwrap();
        let set = alpha_and_beta(dir.path());
        let q: Q = "foo".parse().unwrap();
        let list = set
            .list(&SearchContext::background(), &q, &ListOptions::from(2))
            .unwrap();
        let ListedReposMap::Entries(map) = &list.repos_map else {
            panic!("expected a repository map");
        };
        let mut ids: Vec<u32> = map.0.keys().map(|id| u32::from(*id)).collect();
        ids.sort_unstable();
        assert_eq!(ids, [1, 2]);
        assert!(matches!(&list.repos, ListedRepos::Entries(entries) if entries.is_empty()));
        assert_eq!(list.stats.repos, 2);
    }

    #[test]
    fn list_with_unsupported_field_fails() {
        let dir = tempfile::tempdir().unwrap();
        let set = alpha_and_beta(dir.path());
        let q: Q = "foo".parse().unwrap();
        assert!(matches!(
            set.list(&SearchContext::background(), &q, &ListOptions::from(1)),
            Err(SearchError::ListField(
                crate::ListFieldError::MinimalNoLongerSupported
            ))
        ));
    }

    #[test]
    fn list_while_loading_reports_a_crash() {
        let set = ShardSet::new();
        let q: Q = "foo".parse().unwrap();
        let list = set
            .list(&SearchContext::background(), &q, &ListOptions::default())
            .unwrap();
        assert_eq!(list.crashes, 1);
        assert!(matches!(&list.repos, ListedRepos::Entries(entries) if entries.is_empty()));
    }
}
