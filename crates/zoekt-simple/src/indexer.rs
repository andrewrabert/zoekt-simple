use std::ffi::OsStr;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime};

use tokio::time::{Instant, Interval, MissedTickBehavior};
use tokio_util::sync::CancellationToken;
use zoekt_http::ErrorChain;
use zoekt_index::NanoDuration;

use crate::config::mirror_invocation::ScopedMirror;
use crate::config::mirrors::Mirroring;
use crate::data_dir::DataDir;
use crate::mirror::clone::GitCommandError;
use crate::repos_dir::{InvalidRepoPath, RepoPath, ReposDir};
use crate::tasks::{TaskStatus, TaskTracker};

pub(crate) mod queue;
pub mod settings;
pub mod target;

use queue::{Dequeued, QueueReceiver, QueueSender, Request};
use settings::IndexerSettings;
use target::IndexTarget;

/// How often orphaned shards and old logs are cleaned up.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Periodic mirroring, fetching and indexing of the bare repositories
/// (Go internal/indexer Indexer).
pub(crate) struct Indexer {
    settings: IndexerSettings,
    repos_dir: ReposDir,
    log_dir: PathBuf,
    targets: Vec<IndexTarget>,
    mirrors: Mirroring,
    queue: QueueSender,
    tasks: TaskTracker,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum MirrorRepoError {
    #[error(transparent)]
    InvalidPath(#[from] InvalidRepoPath),
    #[error("no mirror config found for {:?}", .0.as_str())]
    NoMirror(RepoPath),
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum IndexRepoError {
    #[error(transparent)]
    Git(#[from] zoekt_git::IndexGitError),
    #[error("indexer panicked: {0}")]
    Panic(String),
    #[error("indexing {dir} timed out after {timeout}")]
    Timeout {
        timeout: NanoDuration,
        dir: zoekt_git::GitDir,
    },
}

impl Indexer {
    pub(crate) fn new(
        settings: IndexerSettings,
        data_dir: &DataDir,
        targets: Vec<IndexTarget>,
        mirrors: Mirroring,
        queue: QueueSender,
        tasks: TaskTracker,
    ) -> Indexer {
        Indexer {
            settings,
            repos_dir: data_dir.repos(),
            log_dir: data_dir.log_dir(),
            targets,
            mirrors,
            queue,
            tasks,
        }
    }

    /// Go Run: the mirror, orphan, log and indexing loops plus the fetch
    /// loop, all until shutdown.
    pub(crate) async fn run(&self, requests: QueueReceiver, shutdown: CancellationToken) {
        tokio::join!(
            self.periodic_mirror(&shutdown),
            self.delete_orphan_indexes(&shutdown),
            self.delete_logs_loop(&shutdown),
            self.index_pending(requests, &shutdown),
            self.periodic_fetch(&shutdown),
        );
    }

    /// Go periodicFetch: fetch every bare repository and queue it.
    async fn periodic_fetch(&self, shutdown: &CancellationToken) {
        let mut ticker = Self::ticker(self.settings.fetch_interval);
        loop {
            match tokio::task::block_in_place(|| {
                zoekt_git::GitDir::find_all(self.repos_dir.as_path())
            }) {
                Err(err) => tracing::error!(error = %ErrorChain(&err), "FindGitRepos"),
                Ok(dirs) => {
                    for dir in dirs {
                        if let Err(err) = Self::fetch_origin(&dir).await {
                            tracing::warn!(dir = %dir, error = %ErrorChain(&err), "fetch failed");
                        }
                        self.queue.push_low(Request::Refresh(dir));
                    }
                }
            }
            tokio::select! {
                biased;
                () = shutdown.cancelled() => return,
                _ = ticker.tick() => {}
            }
        }
    }

    /// Go fetchGitRepo: `git --git-dir DIR fetch origin --prune`, its stderr
    /// passed through.
    async fn fetch_origin(dir: &zoekt_git::GitDir) -> Result<(), GitCommandError> {
        let status = tokio::process::Command::new("git")
            .arg("--git-dir")
            .arg(dir.as_path())
            .args(["fetch", "origin", "--prune"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .status()
            .await
            .map_err(GitCommandError::Spawn)?;
        if status.success() {
            Ok(())
        } else {
            Err(GitCommandError::Exit(status))
        }
    }

    /// Go periodicMirror: run every mirror, queue what they report, and
    /// remove stale git mirrors.
    async fn periodic_mirror(&self, shutdown: &CancellationToken) {
        let Mirroring::Enabled(mirrors) = &self.mirrors else {
            return;
        };
        let mut ticker = Self::ticker(self.settings.mirror_interval);
        loop {
            mirrors
                .execute(|dir| {
                    self.queue
                        .push_low(Request::Refresh(zoekt_git::GitDir::from(dir)))
                })
                .await;
            tokio::task::block_in_place(|| mirrors.cleanup_stale_git_repos());
            tokio::select! {
                biased;
                () = shutdown.cancelled() => return,
                _ = ticker.tick() => {}
            }
        }
    }

    /// Go indexPending: index queued repositories one at a time.
    async fn index_pending(&self, mut requests: QueueReceiver, shutdown: &CancellationToken) {
        loop {
            match requests.next(shutdown).await {
                Dequeued::Request(request) => self.process(request).await,
                Dequeued::Shutdown => return,
            }
        }
    }

    /// One iteration of Go indexPending: mirror a missing requested
    /// repository, index it into every target, clean up temporary files and
    /// report the outcome on the task.
    async fn process(&self, request: Request) {
        let dir = match &request {
            Request::Refresh(dir) => dir,
            Request::Reindex { repo, dir, task } => {
                self.tasks.update(task, TaskStatus::Running);
                let missing = matches!(std::fs::metadata(dir.as_path()), Err(err) if err.kind() == ErrorKind::NotFound);
                if missing && let Err(err) = self.mirror_single_repo(repo).await {
                    tracing::error!(repo = %repo, error = %ErrorChain(&err), "mirror failed");
                    self.tasks
                        .update(task, TaskStatus::Failed(ErrorChain(&err).to_string()));
                    return;
                }
                dir
            }
        };

        let repo = self.repos_dir.repo_path(dir);
        let mut outcome: Result<(), IndexRepoError> = Ok(());
        for target in &self.targets {
            let indexed = self.index_repo_for_target(dir, &repo, target).await;
            if outcome.is_ok() {
                outcome = indexed;
            }
        }

        self.remove_temp_files();

        if let Request::Reindex { task, .. } = &request {
            let status = match outcome {
                Ok(()) => TaskStatus::Completed,
                Err(err) => TaskStatus::Failed(ErrorChain(&err).to_string()),
            };
            self.tasks.update(task, status);
        }
    }

    /// Go mirrorSingleRepo: run the first mirror whose GitHub owner matches,
    /// scoped to this one repository.
    async fn mirror_single_repo(&self, repo: &RepoPath) -> Result<(), MirrorRepoError> {
        let (owner, name) = repo.owner_and_name()?;
        let Mirroring::Enabled(mirrors) = &self.mirrors else {
            return Err(MirrorRepoError::NoMirror(repo.clone()));
        };
        match mirrors.scoped(owner, name) {
            ScopedMirror::Matched(invocation) => {
                tracing::info!(repo = %repo, owner, name, "mirroring single repo");
                mirrors.run(&invocation).await;
                Ok(())
            }
            ScopedMirror::Unmatched => Err(MirrorRepoError::NoMirror(repo.clone())),
        }
    }

    /// Go indexRepoForTarget: resolve the branches, then index on a blocking
    /// thread with the index timeout. A timed-out build keeps running, as
    /// Go's goroutine does.
    async fn index_repo_for_target(
        &self,
        dir: &zoekt_git::GitDir,
        repo: &RepoPath,
        target: &IndexTarget,
    ) -> Result<(), IndexRepoError> {
        let branches = tokio::task::block_in_place(|| target.match_repo(repo).branches(dir));
        if branches.is_empty() {
            return Ok(());
        }
        let branch_names: Vec<&str> = branches.iter().map(|branch| branch.0.as_str()).collect();
        tracing::info!(repo = %repo, target = %target.name(), branches = ?branch_names, "indexing");

        let options = zoekt_git::GitIndexOptions {
            repo_dir: dir.clone(),
            repo_cache_dir: zoekt_git::RepoCacheDir::from(&self.repos_dir),
            build: zoekt_index::BuildOptions {
                index_dir: target.index_dir().clone(),
                parallelism: self.settings.parallelism,
                ctags: Self::ctags_location(),
            },
            branches,
        };
        let build = tokio::task::spawn_blocking(move || options.index());
        let timeout = self.settings.index_timeout;
        let result = match tokio::time::timeout(timeout.saturating_std(), build).await {
            Ok(Ok(indexed)) => indexed.map_err(IndexRepoError::Git),
            Ok(Err(join)) if join.is_panic() => {
                let payload = join.into_panic();
                let message = match (
                    payload.downcast_ref::<&str>(),
                    payload.downcast_ref::<String>(),
                ) {
                    (Some(text), _) => (*text).to_owned(),
                    (None, Some(text)) => text.clone(),
                    (None, None) => "unknown panic payload".to_owned(),
                };
                Err(IndexRepoError::Panic(message))
            }
            Ok(Err(join)) => Err(IndexRepoError::Panic(join.to_string())),
            Err(_elapsed) => {
                tracing::error!(dir = %dir, target = %target.name(), timeout = %timeout, "indexRepo timeout");
                return Err(IndexRepoError::Timeout {
                    timeout,
                    dir: dir.clone(),
                });
            }
        };
        match &result {
            Ok(()) => tracing::info!(dir = %dir, target = %target.name(), "indexRepo done"),
            Err(err) => {
                tracing::error!(dir = %dir, target = %target.name(), error = %ErrorChain(err), "indexRepo failed")
            }
        }
        result
    }

    /// Go findCTags: CTAGS_COMMAND, else universal-ctags, else ctags on
    /// PATH (exec.LookPath, where a hit in a relative PATH entry is an error).
    fn ctags_location() -> zoekt_index::CtagsLocation {
        if let Some(command) =
            std::env::var_os("CTAGS_COMMAND").filter(|command| !command.is_empty())
        {
            return zoekt_index::CtagsLocation::Found(zoekt_index::CtagsCommand::from(
                PathBuf::from(command),
            ));
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        // Go filepath.SplitList: an empty PATH has no entries, and an empty
        // entry means the current directory.
        let dirs: Vec<PathBuf> = if path.is_empty() {
            Vec::new()
        } else {
            path.as_bytes()
                .split(|&byte| byte == b':')
                .map(|dir| match dir {
                    b"" => PathBuf::from("."),
                    dir => PathBuf::from(OsStr::from_bytes(dir)),
                })
                .collect()
        };
        for name in ["universal-ctags", "ctags"] {
            let found = dirs.iter().map(|dir| dir.join(name)).find(|candidate| {
                std::fs::metadata(candidate)
                    .is_ok_and(|meta| !meta.is_dir() && meta.permissions().mode() & 0o111 != 0)
            });
            if let Some(found) = found
                && found.is_absolute()
            {
                return zoekt_index::CtagsLocation::Found(zoekt_index::CtagsCommand::from(found));
            }
        }
        zoekt_index::CtagsLocation::NotFound
    }

    /// Removes leftover *.tmp files from every target's index directory.
    fn remove_temp_files(&self) {
        for target in &self.targets {
            let Ok(entries) = std::fs::read_dir(target.index_dir().as_path()) else {
                continue;
            };
            for entry in entries.flatten() {
                if entry.file_name().as_bytes().ends_with(b".tmp") {
                    let path = entry.path();
                    // Go os.Remove: a file, or an empty directory.
                    if std::fs::remove_file(&path).is_err() {
                        let _ = std::fs::remove_dir(&path);
                    }
                }
            }
        }
    }

    /// Go deleteOrphanIndexes: daily, delete shards whose source repository
    /// is gone or no longer belongs to the target.
    async fn delete_orphan_indexes(&self, shutdown: &CancellationToken) {
        let mut ticker = Self::ticker(NanoDuration::from(DAY));
        loop {
            tokio::task::block_in_place(|| {
                for target in &self.targets {
                    self.delete_orphans(target);
                }
            });
            tokio::select! {
                biased;
                () = shutdown.cancelled() => return,
                _ = ticker.tick() => {}
            }
        }
    }

    /// Go deleteOrphansForTarget.
    fn delete_orphans(&self, target: &IndexTarget) {
        let shards = match std::fs::read_dir(target.index_dir().as_path()) {
            Ok(entries) => {
                let mut shards: Vec<PathBuf> = entries
                    .flatten()
                    .filter(|entry| entry.file_name().as_bytes().ends_with(b".zoekt"))
                    .map(|entry| entry.path())
                    .collect();
                shards.sort();
                shards
            }
            // Go Glob ignores directory read errors.
            Err(_) => Vec::new(),
        };

        for shard in shards {
            let metadata = match zoekt_index::ShardMetadata::read(&shard) {
                Ok(metadata) => metadata,
                Err(err) => {
                    tracing::warn!(shard = %shard.display(), error = %ErrorChain(&err), "read shard metadata");
                    continue;
                }
            };
            for repo in metadata.repositories() {
                let source = &repo.source.0;
                if source.is_empty() {
                    continue;
                }
                let source_path = Path::new(source);
                let orphaned = match std::fs::metadata(source_path) {
                    Err(err) if err.kind() == ErrorKind::NotFound => true,
                    _ => {
                        let repo = self
                            .repos_dir
                            .repo_path(&zoekt_git::GitDir::from(source_path.to_path_buf()));
                        !repo.as_str().is_empty()
                            && matches!(
                                target.match_repo(&repo),
                                target::RepoMatch::Excluded | target::RepoMatch::Unmatched
                            )
                    }
                };
                if !orphaned {
                    continue;
                }
                tracing::info!(shard = %shard.display(), target = %target.name(), source = %source, "deleting orphan shard");
                match zoekt_index::ShardPath::from(shard.clone()).index_files() {
                    Ok(paths) => {
                        for path in paths {
                            let _ = std::fs::remove_file(path);
                        }
                    }
                    Err(err) => {
                        tracing::warn!(shard = %shard.display(), error = %ErrorChain(&err), "IndexFilePaths")
                    }
                }
            }
        }
    }

    /// Go deleteLogsLoop.
    async fn delete_logs_loop(&self, shutdown: &CancellationToken) {
        let mut ticker = Self::ticker(NanoDuration::from(DAY));
        loop {
            tokio::task::block_in_place(|| self.delete_logs());
            tokio::select! {
                biased;
                () = shutdown.cancelled() => return,
                _ = ticker.tick() => {}
            }
        }
    }

    /// Go deleteLogs: remove log entries last modified before now minus
    /// max_log_age.
    fn delete_logs(&self) {
        let entries = match std::fs::read_dir(&self.log_dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => return,
            Err(err) => {
                tracing::error!(error = %ErrorChain(&err), "read log dir");
                return;
            }
        };
        let mut entries: Vec<std::fs::DirEntry> = entries.flatten().collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);

        let now = SystemTime::now();
        let age = self.settings.max_log_age.0;
        let magnitude = Duration::from_nanos(age.unsigned_abs());
        let cutoff = if age >= 0 {
            now.checked_sub(magnitude)
        } else {
            now.checked_add(magnitude)
        };
        let Some(cutoff) = cutoff else {
            return;
        };

        for entry in entries {
            let Ok(info) = entry.metadata() else {
                continue;
            };
            let Ok(modified) = info.modified() else {
                continue;
            };
            if modified < cutoff {
                let path = entry.path();
                tracing::info!(path = %path.display(), "deleting old log");
                let _ = if info.is_dir() {
                    std::fs::remove_dir(&path)
                } else {
                    std::fs::remove_file(&path)
                };
            }
        }
    }

    /// Go time.NewTicker: the first tick one period from now; a
    /// non-positive period panics, as in Go.
    fn ticker(period: NanoDuration) -> Interval {
        assert!(period.0 > 0, "non-positive interval for NewTicker");
        let period = period.saturating_std();
        let mut ticker = tokio::time::interval_at(Instant::now() + period, period);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        ticker
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use super::*;
    use crate::config::Config;
    use crate::tasks::{TaskId, TaskLookup};

    /// An indexer over a data dir whose one target excludes every
    /// repository, so nothing is ever built.
    fn indexer(data: &Path, yaml: &str) -> (Indexer, QueueReceiver) {
        let config_path = data.join("config.yaml");
        std::fs::write(&config_path, yaml).unwrap();
        let config = Config::load(&config_path).unwrap();
        let data_dir = DataDir::from(data);
        let targets = config
            .resolved_indexes()
            .into_iter()
            .map(|(name, index)| {
                IndexTarget::compile(name.clone(), data_dir.index_dir(&name), &index).unwrap()
            })
            .collect();
        let settings = IndexerSettings::resolve(&config, NonZeroUsize::MIN).unwrap();
        let (queue, requests) = QueueSender::channel();
        let indexer = Indexer::new(
            settings,
            &data_dir,
            targets,
            Mirroring::Disabled,
            queue,
            TaskTracker::default(),
        );
        (indexer, requests)
    }

    const EXCLUDE_ALL: &str = "indexes:\n  main:\n    exclude: ['.*']\n";

    fn status(indexer: &Indexer, task: &TaskId) -> TaskStatus {
        match indexer.tasks.get(task) {
            TaskLookup::Found(task) => task.status,
            TaskLookup::Unknown => panic!("unknown task"),
        }
    }

    fn age(path: &Path, by: Duration) {
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - by).unwrap();
    }

    #[test]
    fn lays_out_repos_and_logs_under_the_data_dir() {
        let temp = tempfile::tempdir().unwrap();
        let (indexer, _requests) = indexer(temp.path(), EXCLUDE_ALL);
        assert_eq!(indexer.repos_dir.as_path(), temp.path().join("repos"));
        assert_eq!(indexer.log_dir, temp.path().join("log"));
        assert_eq!(indexer.targets.len(), 1);
    }

    #[test]
    fn removes_leftover_temporary_files_from_index_dirs() {
        let temp = tempfile::tempdir().unwrap();
        let (indexer, _requests) = indexer(temp.path(), EXCLUDE_ALL);
        let index_dir = temp.path().join("index/main");
        std::fs::create_dir_all(index_dir.join("empty.tmp")).unwrap();
        std::fs::create_dir_all(index_dir.join("full.tmp")).unwrap();
        std::fs::write(index_dir.join("full.tmp/keep"), "x").unwrap();
        std::fs::write(index_dir.join("shard_v16.00000.zoekt.tmp"), "x").unwrap();
        std::fs::write(index_dir.join("shard_v16.00000.zoekt"), "x").unwrap();
        std::fs::write(index_dir.join("notes.tmpx"), "x").unwrap();

        indexer.remove_temp_files();

        let mut left: Vec<String> = std::fs::read_dir(&index_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["full.tmp", "notes.tmpx", "shard_v16.00000.zoekt"]);
    }

    #[test]
    fn missing_index_dirs_are_skipped_when_cleaning() {
        let temp = tempfile::tempdir().unwrap();
        let (indexer, _requests) = indexer(temp.path(), EXCLUDE_ALL);
        indexer.remove_temp_files();
        indexer.delete_orphans(&indexer.targets[0]);
        assert!(!temp.path().join("index").exists());
    }

    #[test]
    fn unreadable_shards_are_left_in_place() {
        let temp = tempfile::tempdir().unwrap();
        let (indexer, _requests) = indexer(temp.path(), EXCLUDE_ALL);
        let index_dir = temp.path().join("index/main");
        std::fs::create_dir_all(&index_dir).unwrap();
        let shard = index_dir.join("broken_v16.00000.zoekt");
        std::fs::write(&shard, "not a shard").unwrap();
        indexer.delete_orphans(&indexer.targets[0]);
        assert!(shard.exists());
    }

    #[test]
    fn deletes_logs_older_than_the_max_log_age() {
        let temp = tempfile::tempdir().unwrap();
        let (indexer, _requests) = indexer(temp.path(), "max_log_age: 24h\n");
        let log_dir = temp.path().join("log");
        std::fs::create_dir_all(log_dir.join("old-dir")).unwrap();
        std::fs::write(log_dir.join("old.log"), "x").unwrap();
        std::fs::write(log_dir.join("new.log"), "x").unwrap();
        age(
            &log_dir.join("old.log"),
            Duration::from_secs(2 * 24 * 60 * 60),
        );
        let dir = std::fs::File::open(log_dir.join("old-dir")).unwrap();
        dir.set_modified(SystemTime::now() - Duration::from_secs(2 * 24 * 60 * 60))
            .unwrap();

        indexer.delete_logs();

        let mut left: Vec<String> = std::fs::read_dir(&log_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["new.log"]);
    }

    #[test]
    fn a_negative_max_log_age_deletes_every_log() {
        let temp = tempfile::tempdir().unwrap();
        let (indexer, _requests) = indexer(temp.path(), "max_log_age: -1h\n");
        let log_dir = temp.path().join("log");
        std::fs::create_dir_all(&log_dir).unwrap();
        std::fs::write(log_dir.join("fresh.log"), "x").unwrap();
        indexer.delete_logs();
        assert_eq!(std::fs::read_dir(&log_dir).unwrap().count(), 0);
    }

    #[test]
    fn a_missing_log_dir_is_ignored() {
        let temp = tempfile::tempdir().unwrap();
        let (indexer, _requests) = indexer(temp.path(), "");
        indexer.delete_logs();
        assert!(!temp.path().join("log").exists());
    }

    #[test]
    #[should_panic(expected = "non-positive interval for NewTicker")]
    fn a_zero_interval_ticker_panics_as_in_go() {
        Indexer::ticker(NanoDuration(0));
    }

    #[tokio::test]
    async fn a_ticker_first_ticks_one_period_from_now() {
        let start = Instant::now();
        let mut ticker = Indexer::ticker(NanoDuration(20_000_000));
        let tick = ticker.tick().await;
        assert!(tick >= start + Duration::from_millis(20));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reindexing_an_existing_repository_completes_the_task() {
        let temp = tempfile::tempdir().unwrap();
        let (indexer, _requests) = indexer(temp.path(), EXCLUDE_ALL);
        let dir = temp.path().join("repos/h/o/r.git");
        std::fs::create_dir_all(&dir).unwrap();
        let repo = RepoPath::from("h/o/r".to_owned());
        let task = indexer.tasks.create(repo.clone());
        indexer
            .process(Request::Reindex {
                repo,
                dir: zoekt_git::GitDir::from(dir),
                task: task.clone(),
            })
            .await;
        assert_eq!(status(&indexer, &task), TaskStatus::Completed);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refresh_cleans_temporary_files() {
        let temp = tempfile::tempdir().unwrap();
        let (indexer, _requests) = indexer(temp.path(), EXCLUDE_ALL);
        let index_dir = temp.path().join("index/main");
        std::fs::create_dir_all(&index_dir).unwrap();
        std::fs::write(index_dir.join("x.tmp"), "x").unwrap();
        indexer
            .process(Request::Refresh(zoekt_git::GitDir::from(
                temp.path().join("repos/h/o/r.git"),
            )))
            .await;
        assert!(!index_dir.join("x.tmp").exists());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reindexing_a_missing_repository_with_an_invalid_path_fails() {
        let temp = tempfile::tempdir().unwrap();
        let (indexer, _requests) = indexer(temp.path(), EXCLUDE_ALL);
        let repo = RepoPath::from("just-a-name".to_owned());
        let task = indexer.tasks.create(repo.clone());
        indexer
            .process(Request::Reindex {
                dir: indexer.repos_dir.bare_dir(&repo),
                repo,
                task: task.clone(),
            })
            .await;
        assert_eq!(
            status(&indexer, &task),
            TaskStatus::Failed(
                "invalid repository path \"just-a-name\", expected host/owner/name".to_owned()
            )
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reindexing_a_missing_repository_without_mirrors_fails() {
        let temp = tempfile::tempdir().unwrap();
        let (indexer, _requests) = indexer(temp.path(), EXCLUDE_ALL);
        let repo = RepoPath::from("github.com/o/r".to_owned());
        let task = indexer.tasks.create(repo.clone());
        indexer
            .process(Request::Reindex {
                dir: indexer.repos_dir.bare_dir(&repo),
                repo,
                task: task.clone(),
            })
            .await;
        assert_eq!(
            status(&indexer, &task),
            TaskStatus::Failed("no mirror config found for \"github.com/o/r\"".to_owned())
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn shutdown_stops_the_index_loop() {
        let temp = tempfile::tempdir().unwrap();
        let (indexer, requests) = indexer(temp.path(), EXCLUDE_ALL);
        let shutdown = CancellationToken::new();
        shutdown.cancel();
        indexer.index_pending(requests, &shutdown).await;
    }

    #[test]
    fn index_errors_describe_the_failure() {
        let timeout = IndexRepoError::Timeout {
            timeout: NanoDuration(3_600_000_000_000),
            dir: zoekt_git::GitDir::from(PathBuf::from("/data/repos/h/o/r.git")),
        };
        assert_eq!(
            timeout.to_string(),
            "indexing /data/repos/h/o/r.git timed out after 1h0m0s"
        );
        assert_eq!(
            IndexRepoError::Panic("boom".to_owned()).to_string(),
            "indexer panicked: boom"
        );
    }
}
