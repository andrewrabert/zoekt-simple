//! Buffers documents into uniformly sized shards, builds them in parallel
//! and publishes them all at the end (Go index Builder).

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};

use crate::build::BuildError;
use crate::build::checker::DocChecker;
use crate::build::job::{FinishedShard, ShardJob};
use crate::build::options::{BuildOptions, IndexDir, Parallelism};
use crate::ctags::command::UniversalCtags;
use crate::document::{Document, DocumentContent, Indexability, ShardDocument, SkipReason};
use crate::go_url::GoUrl;
use crate::repository::{RepoName, Repository, SkippedFiles, SubRepoPath, SymbolIndex};
use crate::shard::path::{ShardNumber, ShardPath};

/// Go Options.ShardMax: the corpus size at which a shard is cut.
const SHARD_MAX: usize = 100 << 20;

/// Builds the shards of one repository. Dropping a builder without calling
/// finish aborts the build: nothing is published and temporary shards are
/// removed.
#[derive(Debug)]
pub struct Builder {
    job: Arc<ShardJob>,
    parallelism: Parallelism,
    next_shard: ShardNumber,
    todo: Vec<ShardDocument>,
    size: usize,
    checker: DocChecker,
    throttle: Arc<Throttle>,
    building: Vec<JoinHandle<()>>,
    progress: Arc<Mutex<BuildProgress>>,
    /// Where the repository's shards are published.
    index_dir: IndexDir,
    /// The repository name the shard files are named after.
    repo_name: RepoName,
}

#[derive(Debug, Default)]
enum BuildHealth {
    #[default]
    Healthy,
    Failed(BuildError),
}

#[derive(Debug, Default)]
struct BuildProgress {
    health: BuildHealth,
    finished: Vec<FinishedShard>,
}

/// A counting semaphore bounding the shard builds that run at once.
#[derive(Debug)]
struct Throttle {
    available: Mutex<usize>,
    released: Condvar,
}

impl Builder {
    /// Go NewBuilder: derives the name from the URL when it is empty, checks
    /// the ctags binary and the repository's templates and branches.
    pub fn new(
        options: &BuildOptions,
        repository: Repository,
        sub_repositories: BTreeMap<SubRepoPath, Repository>,
    ) -> Result<Builder, BuildError> {
        let mut repository = repository;
        if repository.name.0.is_empty()
            && !repository.url.0.is_empty()
            && let Ok(url) = repository.url.0.parse::<GoUrl>()
        {
            repository.name = RepoName::from(&url);
        }
        if repository.name.0.is_empty() {
            return Err(BuildError::MissingName);
        }

        let ctags = UniversalCtags::probe(&options.ctags)
            .map_err(|error| BuildError::Ctags(Arc::new(error)))?;

        repository.has_symbols = SymbolIndex::Indexed;
        repository.sub_repo_map = sub_repositories;
        repository.index_options = options.options_hash();
        repository.skipped_files = SkippedFiles::default();
        let repo_name = repository.name.clone();
        let job = ShardJob::new(repository, ctags, options.index_dir.clone())?;

        Ok(Builder {
            job: Arc::new(job),
            parallelism: options.parallelism,
            next_shard: ShardNumber(0),
            todo: Vec::new(),
            size: 0,
            checker: DocChecker::default(),
            throttle: Arc::new(Throttle::new(options.parallelism)),
            building: Vec::new(),
            progress: Arc::new(Mutex::new(BuildProgress::default())),
            index_dir: options.index_dir.clone(),
            repo_name,
        })
    }

    /// Buffers a document, classifying it while its content is available.
    /// Skipped documents keep only their name. A shard is cut once the
    /// buffered size passes the shard limit.
    pub fn add(&mut self, document: Document) -> Result<(), BuildError> {
        let indexability = match &document.content {
            DocumentContent::Bytes(bytes) => match SkipReason::for_size(bytes.len() as u64) {
                Indexability::Indexable => self.checker.check(bytes),
                skipped @ Indexability::Skipped(_) => skipped,
            },
            DocumentContent::Skipped(reason) => Indexability::Skipped(*reason),
        };
        let document = ShardDocument::classify(document, indexability);

        let name_len = document.document.name.as_bytes().len();
        self.size += match &document.document.content {
            DocumentContent::Bytes(bytes) => name_len + bytes.len(),
            DocumentContent::Skipped(_) => name_len,
        };
        self.todo.push(document);

        if self.size > SHARD_MAX {
            return self.flush();
        }
        Ok(())
    }

    /// Builds the last shard, then publishes every shard and removes the
    /// repository's old shards.
    pub fn finish(mut self) -> Result<(), BuildError> {
        self.complete()
    }

    /// Hands the buffered documents to a shard build. The first flush always
    /// builds a shard, so an empty repository still gets shard 0.
    fn flush(&mut self) -> Result<(), BuildError> {
        let todo = std::mem::take(&mut self.todo);
        self.size = 0;
        {
            let progress = self.progress.lock().unwrap_or_else(PoisonError::into_inner);
            if let BuildHealth::Failed(error) = &progress.health {
                return Err(error.clone());
            }
        }

        if todo.is_empty() && self.next_shard.0 > 0 {
            return Ok(());
        }

        let number = self.next_shard;
        self.next_shard = ShardNumber(number.0 + 1);

        if self.parallelism.get() > 1 {
            self.throttle.acquire();
            let job = Arc::clone(&self.job);
            let throttle = Arc::clone(&self.throttle);
            let progress = Arc::clone(&self.progress);
            self.building.push(thread::spawn(move || {
                let result = job.build(number, todo);
                throttle.release();
                let mut progress = progress.lock().unwrap_or_else(PoisonError::into_inner);
                match result {
                    Ok(finished) => progress.finished.push(finished),
                    Err(error) => {
                        if let BuildHealth::Healthy = progress.health {
                            progress.health = BuildHealth::Failed(error);
                        }
                    }
                }
            }));
            Ok(())
        } else {
            let result = self.job.build(number, todo);
            let mut progress = self.progress.lock().unwrap_or_else(PoisonError::into_inner);
            match result {
                Ok(finished) => {
                    progress.finished.push(finished);
                    Ok(())
                }
                Err(error) => {
                    progress.health = BuildHealth::Failed(error.clone());
                    Err(error)
                }
            }
        }
    }

    /// Go Builder.Finish: publishes data shards ascending with shard 0 last,
    /// removes stale .meta sidecars, deletes old shards that were not
    /// replaced, and rolls back new shards when publication fails.
    fn complete(&mut self) -> Result<(), BuildError> {
        let _ = self.flush();
        self.join_builds();

        let failure = {
            let progress = self.progress.lock().unwrap_or_else(PoisonError::into_inner);
            match &progress.health {
                BuildHealth::Failed(error) => Err(error.clone()),
                BuildHealth::Healthy => Ok(()),
            }
        };
        if let Err(error) = failure {
            self.abort();
            return Err(error);
        }

        let mut artifacts = {
            let mut progress = self.progress.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut progress.finished)
        };
        let old_shards = self.index_dir.shards(&self.repo_name);

        if artifacts.is_empty() {
            return Ok(());
        }

        let mut to_delete: HashSet<PathBuf> = HashSet::new();
        for shard in &old_shards {
            match shard.index_files() {
                Ok(paths) => to_delete.extend(paths),
                Err(source) => {
                    for artifact in &artifacts {
                        Self::remove_artifact(artifact.temp());
                    }
                    return Err(BuildError::OldShardPaths {
                        shard: shard.clone(),
                        source: Arc::new(source),
                    });
                }
            }
        }

        // Data before metadata (there is none here), ascending, shard 0 last
        // for discovery and indexing decisions.
        artifacts.sort_by_key(|artifact| (artifact.number().0 == 0, artifact.number()));

        let shard_zero = ShardPath::new(&self.index_dir, &self.repo_name, ShardNumber(0));
        let had_shard_zero = old_shards.first() == Some(&shard_zero);

        let mut failure: Result<(), BuildError> = Ok(());
        let mut renamed = 0;
        for artifact in &artifacts {
            let path = artifact.path().as_path();
            if let Err(error) = std::fs::rename(artifact.temp(), path) {
                failure = Err(BuildError::Io(Arc::new(error)));
                break;
            }
            renamed += 1;
            to_delete.remove(path);
            // The old sidecar overrides embedded metadata: remove it once its
            // shard is replaced.
            let mut meta = path.as_os_str().to_owned();
            meta.push(".meta");
            let meta = PathBuf::from(meta);
            if let Err(error) = std::fs::remove_file(&meta)
                && error.kind() != io::ErrorKind::NotFound
            {
                failure = Err(BuildError::Io(Arc::new(error)));
                break;
            }
            to_delete.remove(&meta);
        }

        if let Err(error) = failure {
            // Keep un-replaced old shards live. Without an old shard 0, remove
            // the new data too: a smaller retry could not retire it.
            for (index, artifact) in artifacts.iter().enumerate() {
                Self::remove_artifact(artifact.temp());
                if !had_shard_zero && index < renamed {
                    Self::remove_artifact(artifact.path().as_path());
                }
            }
            return Err(error);
        }

        let mut result = Ok(());
        for path in to_delete {
            tracing::info!(shard = %path.display(), "removing old shard file");
            if let Err(error) = std::fs::remove_file(&path) {
                result = Err(BuildError::Io(Arc::new(error)));
            }
        }
        result
    }

    /// Go Builder.Abort: discards buffered documents, waits for running
    /// builds and removes their temporary shards.
    fn abort(&mut self) {
        self.todo.clear();
        self.join_builds();
        let finished = {
            let mut progress = self.progress.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut progress.finished)
        };
        for shard in &finished {
            if let Err(error) = std::fs::remove_file(shard.temp())
                && error.kind() != io::ErrorKind::NotFound
            {
                tracing::warn!(shard = %shard.temp().display(), error = %error, "removing temporary shard after abort failed");
            }
        }
    }

    fn join_builds(&mut self) {
        for build in self.building.drain(..) {
            if let Err(panic) = build.join() {
                std::panic::resume_unwind(panic);
            }
        }
    }

    fn remove_artifact(path: &std::path::Path) {
        if let Err(error) = std::fs::remove_file(path)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(path = %path.display(), error = %error, "removing incomplete shard artifact failed");
        }
    }
}

impl Drop for Builder {
    fn drop(&mut self) {
        self.abort();
    }
}

impl Throttle {
    fn new(parallelism: Parallelism) -> Throttle {
        Throttle {
            available: Mutex::new(parallelism.get()),
            released: Condvar::new(),
        }
    }

    fn acquire(&self) {
        let mut available = self
            .available
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        while *available == 0 {
            available = self
                .released
                .wait(available)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *available -= 1;
    }

    fn release(&self) {
        let mut available = self
            .available
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *available += 1;
        self.released.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::num::NonZeroUsize;

    use crate::ctags::command::CtagsLocation;
    use crate::repository::RepoUrl;

    fn options(parallelism: usize) -> BuildOptions {
        BuildOptions {
            index_dir: IndexDir::from(PathBuf::from("/nonexistent-index")),
            parallelism: Parallelism::from(NonZeroUsize::new(parallelism).expect("nonzero")),
            ctags: CtagsLocation::NotFound,
        }
    }

    #[test]
    fn requires_a_repository_name() {
        assert!(matches!(
            Builder::new(&options(1), Repository::default(), BTreeMap::new()),
            Err(BuildError::MissingName)
        ));
    }

    #[test]
    fn unparsable_url_leaves_the_name_missing() {
        let repository = Repository {
            url: RepoUrl("http://[::1".to_owned()),
            ..Repository::default()
        };
        assert!(matches!(
            Builder::new(&options(1), repository, BTreeMap::new()),
            Err(BuildError::MissingName)
        ));
    }

    #[test]
    fn a_name_from_the_url_gets_past_the_name_check() {
        let repository = Repository {
            url: RepoUrl("https://github.com/foo/bar".to_owned()),
            ..Repository::default()
        };
        let Err(BuildError::Ctags(error)) = Builder::new(&options(1), repository, BTreeMap::new())
        else {
            panic!("expected the ctags check to fail");
        };
        assert!(matches!(
            *error,
            crate::ctags::command::CtagsBinaryError::NotFound
        ));
    }

    #[test]
    fn requires_a_ctags_binary() {
        let repository = Repository {
            name: RepoName("repo".to_owned()),
            ..Repository::default()
        };
        let Err(error) = Builder::new(&options(1), repository, BTreeMap::new()) else {
            panic!("expected the ctags check to fail");
        };
        assert_eq!(
            error.to_string(),
            "ctags binary not found for universal parser type"
        );
    }

    #[test]
    fn throttle_counts_available_builds() {
        let throttle = Throttle::new(Parallelism::from(NonZeroUsize::new(2).expect("nonzero")));
        throttle.acquire();
        throttle.acquire();
        assert_eq!(*throttle.available.lock().expect("unpoisoned"), 0);
        throttle.release();
        assert_eq!(*throttle.available.lock().expect("unpoisoned"), 1);
    }

    #[test]
    fn throttle_waits_for_a_release() {
        let throttle = Arc::new(Throttle::new(Parallelism::from(NonZeroUsize::MIN)));
        throttle.acquire();
        let waiter = {
            let throttle = Arc::clone(&throttle);
            thread::spawn(move || throttle.acquire())
        };
        throttle.release();
        waiter.join().expect("waiter acquires after the release");
        assert_eq!(*throttle.available.lock().expect("unpoisoned"), 0);
    }
}
