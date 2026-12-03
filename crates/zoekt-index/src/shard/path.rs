//! Shard file names (Go shardName, Options.FindAllShards, IndexFilePaths).

use std::fmt::{self, Write as _};
use std::io;
use std::path::{Path, PathBuf};

use sha1::{Digest, Sha1};

use crate::build::options::IndexDir;
use crate::repository::RepoName;
use crate::shard::INDEX_FORMAT_VERSION;

/// The path of a shard file.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ShardPath(PathBuf);

/// The number of a shard within one repository's index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(crate) struct ShardNumber(pub(crate) u32);

impl ShardPath {
    /// `<dir>/<url.QueryEscape(repo)>_v16.<number:05>.zoekt`. Prefixes over
    /// 200 bytes are cut to 200 and followed by 8 hex digits of their SHA-1.
    pub(crate) fn new(dir: &IndexDir, repo: &RepoName, number: ShardNumber) -> ShardPath {
        let mut prefix = String::with_capacity(repo.0.len());
        for &byte in repo.0.as_bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    prefix.push(char::from(byte))
                }
                b' ' => prefix.push('+'),
                _ => {
                    let _ = write!(prefix, "%{byte:02X}");
                }
            }
        }
        if prefix.len() > 200 {
            let digest = Sha1::digest(prefix.as_bytes());
            let hash: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            prefix.truncate(200);
            prefix.push_str(&hash[..8]);
        }
        let name = format!("{prefix}_v{}.{:05}.zoekt", INDEX_FORMAT_VERSION.0, number.0);
        ShardPath(dir.as_path().join(name))
    }

    pub fn as_path(&self) -> &Path {
        &self.0
    }

    /// The shard and its ".meta" sidecar, those that exist.
    pub fn index_files(&self) -> io::Result<Vec<PathBuf>> {
        let mut meta = self.0.as_os_str().to_owned();
        meta.push(".meta");
        let mut existing = Vec::with_capacity(2);
        for path in [self.0.clone(), PathBuf::from(meta)] {
            match std::fs::metadata(&path) {
                Ok(_) => existing.push(path),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(existing)
    }
}

impl From<PathBuf> for ShardPath {
    fn from(path: PathBuf) -> ShardPath {
        ShardPath(path)
    }
}

impl fmt::Display for ShardPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.display())
    }
}

impl IndexDir {
    /// The repository's existing shards: shard 0 and every consecutive shard
    /// after it.
    pub(crate) fn shards(&self, repo: &RepoName) -> Vec<ShardPath> {
        let mut shards = Vec::new();
        for number in 0.. {
            let path = ShardPath::new(self, repo, ShardNumber(number));
            if std::fs::metadata(path.as_path()).is_err() {
                break;
            }
            shards.push(path);
        }
        shards
    }
}
