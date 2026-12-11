//! Go DirectoryWatcher: keep the shard set in sync with the `.zoekt` files
//! of the index directory.

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};
use std::{fs, mem};

use notify::Watcher as _;

use super::human_list::HumanList;
use super::set::ShardSet;
use super::shard_version::ShardVersion;
use crate::shard::{INDEX_FORMAT_VERSION, NEXT_INDEX_FORMAT_VERSION};
use crate::{FormatVersion, IndexDir, ShardPath};

#[derive(Debug)]
enum WatchSignal {
    Fs(notify::Result<notify::Event>),
    Quit,
}

#[derive(Debug)]
enum WatcherThread {
    Running(JoinHandle<()>),
    Joined,
}

/// Scans the index directory now, then again whenever a `.zoekt` or
/// `.meta` file changes and once a minute, loading new or changed shards and
/// dropping removed ones. Dropping the watcher stops it.
#[derive(Debug)]
pub(crate) struct DirectoryWatcher {
    signals: Sender<WatchSignal>,
    thread: WatcherThread,
}

#[derive(Debug)]
struct ShardScanner {
    dir: IndexDir,
    files: HashMap<ShardPath, WatchedFile>,
    shards: Arc<ShardSet>,
}

/// What a scan saw of one shard: a shard is reloaded when any of this
/// changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WatchedFile {
    shard: FileIdentity,
    meta: MetaFile,
    /// The later of the shard's and its `.meta` file's modification times.
    mod_time: SystemTime,
}

/// Go os.SameFile: device and inode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    dev: u64,
    ino: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MetaFile {
    Absent,
    Present(FileIdentity),
}

impl DirectoryWatcher {
    pub(crate) fn start(dir: IndexDir, shards: Arc<ShardSet>) -> DirectoryWatcher {
        let (signals, receiver) = mpsc::channel();
        let scanner = ShardScanner {
            dir,
            files: HashMap::new(),
            shards,
        };
        let events = signals.clone();
        let thread = std::thread::spawn(move || scanner.run(receiver, events));
        DirectoryWatcher {
            signals,
            thread: WatcherThread::Running(thread),
        }
    }
}

impl Drop for DirectoryWatcher {
    fn drop(&mut self) {
        // The thread may already have stopped (the file watcher failed to
        // start), so a failed send is fine.
        let _ = self.signals.send(WatchSignal::Quit);
        if let WatcherThread::Running(thread) =
            mem::replace(&mut self.thread, WatcherThread::Joined)
        {
            let _ = thread.join();
        }
    }
}

impl From<&fs::Metadata> for FileIdentity {
    fn from(meta: &fs::Metadata) -> FileIdentity {
        FileIdentity {
            dev: meta.dev(),
            ino: meta.ino(),
        }
    }
}

impl ShardScanner {
    /// How often the directory is rescanned without a file event.
    const RESCAN_INTERVAL: Duration = Duration::from_secs(60);

    /// Go DirectoryWatcher.scan.
    fn scan(&mut self) {
        let dir = self.dir.as_path();
        // Go filepath.Glob(dir/*.zoekt): "*" also matches a leading dot, and
        // an unreadable directory matches nothing.
        let found: Vec<PathBuf> = match fs::read_dir(dir) {
            Ok(entries) => entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name())
                .filter(|name| name.as_encoded_bytes().ends_with(b".zoekt"))
                .map(|name| dir.join(name))
                .collect(),
            Err(_) => Vec::new(),
        };

        let mut latest: HashMap<OsString, FormatVersion> = HashMap::new();
        for path in &found {
            let ShardVersion { name, version } = ShardVersion::from(path.as_path());

            // In the case of downgrades, avoid reading newer index formats.
            if version > INDEX_FORMAT_VERSION && version > NEXT_INDEX_FORMAT_VERSION {
                continue;
            }

            let newest = latest.entry(name).or_default();
            if *newest < version {
                *newest = version;
            }
        }

        let mut current: HashMap<ShardPath, WatchedFile> = HashMap::new();
        for path in found {
            let ShardVersion { name, version } = ShardVersion::from(path.as_path());
            if latest.get(&name).copied().unwrap_or_default() != version {
                continue;
            }

            let Ok(shard_meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let mut file = WatchedFile {
                shard: FileIdentity::from(&shard_meta),
                meta: MetaFile::Absent,
                mod_time: shard_meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            };

            let mut meta_path = path.clone().into_os_string();
            meta_path.push(".meta");
            if let Ok(meta_meta) = fs::symlink_metadata(&meta_path) {
                file.meta = MetaFile::Present(FileIdentity::from(&meta_meta));
                let meta_time = meta_meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                if meta_time > file.mod_time {
                    file.mod_time = meta_time;
                }
            }

            current.insert(ShardPath::from(path), file);
        }

        let mut to_load = Vec::new();
        for (path, file) in &current {
            if self.files.get(path) != Some(file) {
                to_load.push(path.clone());
                self.files.insert(path.clone(), *file);
            }
        }

        // Unload deleted shards.
        let mut to_drop: Vec<ShardPath> = self
            .files
            .keys()
            .filter(|path| !current.contains_key(*path))
            .cloned()
            .collect();
        for path in &to_drop {
            self.files.remove(path);
        }

        if !to_drop.is_empty() {
            tracing::info!(count = to_drop.len(), shards = %HumanList::new(&mut to_drop, 5), "unloading shards");
        }

        self.shards.unload(to_drop);
        self.shards.load(to_load);
    }

    /// The watcher thread: an initial scan, then a rescan per batch of
    /// relevant file events (events arriving during a scan coalesce into one
    /// rescan) and once a minute, until told to quit. If the file watcher
    /// cannot start, nothing is rescanned.
    fn run(mut self, signals: Receiver<WatchSignal>, sender: Sender<WatchSignal>) {
        self.scan();

        let mut watcher = match notify::recommended_watcher(
            move |event: notify::Result<notify::Event>| {
                let _ = sender.send(WatchSignal::Fs(event));
            },
        ) {
            Ok(watcher) => watcher,
            Err(err) => {
                tracing::error!(dir = %self.dir.as_path().display(), error = %err, "start directory watcher");
                return;
            }
        };
        if let Err(err) = watcher.watch(self.dir.as_path(), notify::RecursiveMode::NonRecursive) {
            tracing::error!(dir = %self.dir.as_path().display(), error = %err, "watch index directory");
            return;
        }

        let mut next_rescan = Instant::now() + Self::RESCAN_INTERVAL;
        loop {
            let mut batch = Vec::new();
            match signals.recv_timeout(next_rescan.saturating_duration_since(Instant::now())) {
                Ok(signal) => batch.push(signal),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            batch.extend(signals.try_iter());

            let now = Instant::now();
            let mut rescan = now >= next_rescan;
            if rescan {
                // Periodically double check the disk.
                next_rescan = now + Self::RESCAN_INTERVAL;
            }

            for signal in batch {
                match signal {
                    WatchSignal::Quit => return,
                    WatchSignal::Fs(Ok(event)) => {
                        // Only files a scan reads matter; this skips the
                        // events of temporary files.
                        let relevant = event.paths.iter().any(|path| {
                            let name = path.as_os_str().as_encoded_bytes();
                            name.ends_with(b".zoekt") || name.ends_with(b".meta")
                        });
                        if relevant {
                            rescan = true;
                        }
                    }
                    WatchSignal::Fs(Err(err)) => {
                        tracing::error!(error = %err, "watcher error");
                    }
                }
            }

            if rescan {
                self.scan();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::set::tests::{loaded, repository, shard_file};

    fn scanner(dir: &std::path::Path) -> ShardScanner {
        ShardScanner {
            dir: IndexDir::from(dir.to_path_buf()),
            files: HashMap::new(),
            shards: Arc::new(ShardSet::new()),
        }
    }

    fn tracked(scanner: &ShardScanner) -> Vec<String> {
        let mut names: Vec<String> = scanner
            .files
            .keys()
            .map(|path| {
                path.as_path()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort_unstable();
        names
    }

    fn loaded_repos(scanner: &ShardScanner) -> Vec<String> {
        loaded(&scanner.shards)
            .shards
            .iter()
            .flat_map(|shard| {
                shard
                    .repos()
                    .map(|r| r.name.as_str().to_owned())
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn loads_shards_found_in_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        shard_file(dir.path(), repository("alpha", 1), &[("a", "foo\n")]);
        let mut scanner = scanner(dir.path());
        scanner.scan();
        assert_eq!(tracked(&scanner), ["alpha_v16.00000.zoekt"]);
        assert_eq!(loaded_repos(&scanner), ["alpha"]);
        assert_eq!(
            loaded(&scanner.shards).readiness,
            crate::search::set::Readiness::Ready
        );
    }

    #[test]
    fn only_the_newest_readable_format_of_a_name_is_used() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "a_v15.00000.zoekt",
            "a_v16.00000.zoekt",
            "b_v16.00000.zoekt",
            "b_v17.00000.zoekt",
            "c_v18.00000.zoekt",
        ] {
            fs::write(dir.path().join(name), b"x").unwrap();
        }
        let mut scanner = scanner(dir.path());
        scanner.scan();
        assert_eq!(
            tracked(&scanner),
            ["a_v16.00000.zoekt", "b_v17.00000.zoekt"]
        );
    }

    #[test]
    fn ignores_files_without_the_shard_suffix() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "a_v16.00000.zoekt.meta",
            "a_v16.00000.zoekt.123.tmp",
            "notes.txt",
        ] {
            fs::write(dir.path().join(name), b"x").unwrap();
        }
        let mut scanner = scanner(dir.path());
        scanner.scan();
        assert!(tracked(&scanner).is_empty());
    }

    #[test]
    fn unversioned_shard_names_are_tracked() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("plain.zoekt"), b"x").unwrap();
        let mut scanner = scanner(dir.path());
        scanner.scan();
        assert_eq!(tracked(&scanner), ["plain.zoekt"]);
    }

    #[test]
    fn records_the_meta_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a_v16.00000.zoekt");
        fs::write(&path, b"x").unwrap();
        let mut scanner = scanner(dir.path());
        scanner.scan();
        assert_eq!(
            scanner.files[&ShardPath::from(path.clone())].meta,
            MetaFile::Absent
        );

        fs::write(dir.path().join("a_v16.00000.zoekt.meta"), b"{}").unwrap();
        scanner.scan();
        assert!(matches!(
            scanner.files[&ShardPath::from(path)].meta,
            MetaFile::Present(_)
        ));
    }

    #[test]
    fn unchanged_directory_reloads_nothing() {
        let dir = tempfile::tempdir().unwrap();
        shard_file(dir.path(), repository("alpha", 1), &[("a", "foo\n")]);
        let mut scanner = scanner(dir.path());
        scanner.scan();
        let before = loaded(&scanner.shards).shards;
        scanner.scan();
        assert!(Arc::ptr_eq(&before, &loaded(&scanner.shards).shards));
    }

    #[test]
    fn removed_shards_are_unloaded_and_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let path = shard_file(dir.path(), repository("alpha", 1), &[("a", "foo\n")]);
        shard_file(dir.path(), repository("beta", 2), &[("b", "foo\n")]);
        let mut scanner = scanner(dir.path());
        scanner.scan();
        fs::remove_file(path.as_path()).unwrap();
        scanner.scan();
        assert_eq!(tracked(&scanner), ["beta_v16.00000.zoekt"]);
        assert_eq!(loaded_repos(&scanner), ["beta"]);
    }

    #[test]
    fn missing_directory_finds_nothing_but_becomes_ready() {
        let dir = tempfile::tempdir().unwrap();
        let mut scanner = scanner(&dir.path().join("missing"));
        scanner.scan();
        assert!(tracked(&scanner).is_empty());
        assert_eq!(
            loaded(&scanner.shards).readiness,
            crate::search::set::Readiness::Ready
        );
    }

    #[test]
    fn watcher_loads_shards_written_after_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let shards = Arc::new(ShardSet::new());
        let watcher = DirectoryWatcher::start(
            IndexDir::from(dir.path().to_path_buf()),
            Arc::clone(&shards),
        );
        let ready = |want: usize| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                let snapshot = loaded(&shards);
                if snapshot.readiness == crate::search::set::Readiness::Ready
                    && snapshot.shards.len() == want
                {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        };
        assert!(ready(0), "the initial scan marks the set ready");

        // Write under a temporary name and rename, as the builder does.
        let staging = tempfile::tempdir().unwrap();
        let written = shard_file(staging.path(), repository("alpha", 1), &[("a", "foo\n")]);
        fs::rename(
            written.as_path(),
            dir.path().join(written.as_path().file_name().unwrap()),
        )
        .unwrap();
        assert!(ready(1), "a new shard file triggers a rescan");
        drop(watcher);
    }
}
