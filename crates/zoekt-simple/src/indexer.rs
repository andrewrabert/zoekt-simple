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
