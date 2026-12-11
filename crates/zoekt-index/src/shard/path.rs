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
        let mut prefix = String::with_capacity(repo.as_str().len());
        for &byte in repo.as_str().as_bytes() {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(path: &Path) -> IndexDir {
        IndexDir::from(path.to_path_buf())
    }

    fn name(path: &ShardPath) -> String {
        path.as_path()
            .file_name()
            .expect("shard paths have a file name")
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn query_escapes_the_repository_name() {
        let path = ShardPath::new(
            &dir(Path::new("/idx")),
            &RepoName::try_from("github.com/foo/bar baz-\u{e9}_~.x".to_owned()).unwrap(),
            ShardNumber(3),
        );
        assert_eq!(
            path.as_path(),
            Path::new("/idx/github.com%2Ffoo%2Fbar+baz-%C3%A9_~.x_v16.00003.zoekt")
        );
        assert_eq!(
            path.to_string(),
            "/idx/github.com%2Ffoo%2Fbar+baz-%C3%A9_~.x_v16.00003.zoekt"
        );
    }

    #[test]
    fn cuts_long_prefixes_and_appends_their_hash() {
        let path = ShardPath::new(
            &dir(Path::new("/idx")),
            &RepoName::try_from("a".repeat(250)).unwrap(),
            ShardNumber(0),
        );
        assert_eq!(
            name(&path),
            format!("{}b5d5e3e0_v16.00000.zoekt", "a".repeat(200))
        );
    }

    #[test]
    fn keeps_a_prefix_of_exactly_200_bytes() {
        let path = ShardPath::new(
            &dir(Path::new("/idx")),
            &RepoName::try_from("b".repeat(200)).unwrap(),
            ShardNumber(12345),
        );
        assert_eq!(name(&path), format!("{}_v16.12345.zoekt", "b".repeat(200)));
    }

    #[test]
    fn lists_the_shard_and_its_meta_sidecar_when_present() {
        let temp = tempfile::tempdir().expect("temp dir");
        let path = ShardPath::new(
            &dir(temp.path()),
            &RepoName::try_from("r".to_owned()).unwrap(),
            ShardNumber(0),
        );
        assert_eq!(path.index_files().expect("lists"), Vec::<PathBuf>::new());

        std::fs::write(path.as_path(), b"x").expect("writes shard");
        assert_eq!(
            path.index_files().expect("lists"),
            [path.as_path().to_path_buf()]
        );

        let meta = temp.path().join("r_v16.00000.zoekt.meta");
        std::fs::write(&meta, b"{}").expect("writes meta");
        assert_eq!(
            path.index_files().expect("lists"),
            [path.as_path().to_path_buf(), meta]
        );
    }

    #[test]
    fn finds_consecutive_shards_from_zero() {
        let temp = tempfile::tempdir().expect("temp dir");
        let index = dir(temp.path());
        let repo = RepoName::try_from("r".to_owned()).unwrap();
        assert!(index.shards(&repo).is_empty());
        for number in [0, 1, 3] {
            std::fs::write(
                ShardPath::new(&index, &repo, ShardNumber(number)).as_path(),
                b"x",
            )
            .expect("writes shard");
        }
        assert_eq!(
            index.shards(&repo),
            [
                ShardPath::new(&index, &repo, ShardNumber(0)),
                ShardPath::new(&index, &repo, ShardNumber(1)),
            ]
        );
    }

    #[test]
    fn missing_shard_zero_hides_later_shards() {
        let temp = tempfile::tempdir().expect("temp dir");
        let index = dir(temp.path());
        let repo = RepoName::try_from("r".to_owned()).unwrap();
        std::fs::write(
            ShardPath::new(&index, &repo, ShardNumber(1)).as_path(),
            b"x",
        )
        .expect("writes shard");
        assert!(index.shards(&repo).is_empty());
    }
}
