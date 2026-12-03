//! The metadata sections of a shard (Go ReadMetadata, parseMetadata) and
//! shard IDs (github.com/rs/xid).

use std::ffi::OsString;
use std::fs;
use std::hash::{BuildHasher, RandomState};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU32, Ordering};

use std::collections::HashSet;

use crate::metadata::{FormatVersion, IndexMetadata, ShardId};
use crate::repository::{RepoName, Repository, Tombstone};
use crate::shard::file::IndexFile;
use crate::shard::json::{IndexMetadataJson, RepositoryJson};
use crate::shard::load::LoadError;
use crate::shard::toc::{Toc, TocSelection};
use crate::shard::{
    FEATURE_VERSION, INDEX_FORMAT_VERSION, NEXT_INDEX_FORMAT_VERSION, READ_MIN_FEATURE_VERSION,
};
use crate::time::Timestamp;

/// The repositories and index metadata of a shard. A compound shard
/// (format 17) holds several repositories.
#[derive(Debug, Clone)]
pub struct ShardMetadata {
    pub(crate) repositories: Vec<StoredRepository>,
    pub index: IndexMetadata,
}

/// One repository of a shard's metadata.
#[derive(Debug, Clone)]
pub(crate) struct StoredRepository {
    pub(crate) repository: Repository,
    pub(crate) file_tombstones: FileTombstones,
}

/// The file names of a repository that are removed from search (Go
/// Repository.FileTombstones).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FileTombstones(pub(crate) HashSet<String>);

/// Whether a file is removed from search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileLiveness {
    Tombstoned,
    Live,
}

impl FileTombstones {
    /// Go's lookup of string(fileName): a name that is not UTF-8 cannot
    /// equal a decoded JSON key.
    pub(crate) fn check(&self, name: &[u8]) -> FileLiveness {
        match std::str::from_utf8(name) {
            Ok(name) if self.0.contains(name) => FileLiveness::Tombstoned,
            _ => FileLiveness::Live,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Whether the versions must be ones this reader can load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VersionCheck {
    Readable,
    Any,
}

/// A live repository of a shard, by name (Go ReadMetadataPathAlive and a
/// search of its result).
#[derive(Debug, Clone, Copy)]
pub(crate) enum Liveness<'a> {
    Alive(&'a Repository),
    Missing,
}

/// A 12-byte, time-sortable ID (Go xid.ID): 4 bytes of Unix time, 3 of
/// machine ID, 2 of process ID and 3 of counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Xid([u8; 12]);

/// The base32hex alphabet, lower case.
const XID_ALPHABET: &[u8; 32] = b"0123456789abcdefghijklmnopqrstuv";

/// Go crc64.MakeTable(crc64.ECMA), for backfilled IDs.
const CRC_ECMA: crc::Crc<u64> = crc::Crc::<u64>::new(&crc::CRC_64_XZ);

/// Go crc32.ChecksumIEEE, for the process ID.
const CRC_IEEE: crc::Crc<u32> = crc::Crc::<u32>::new(&crc::CRC_32_ISO_HDLC);

/// xid's machine ID: the first 3 bytes of the SHA-256 of the platform
/// machine ID or else the host name, or else random bytes.
static XID_MACHINE: LazyLock<[u8; 3]> = LazyLock::new(|| {
    let platform = ["/etc/machine-id", "/sys/class/dmi/id/product_uuid"]
        .into_iter()
        .map(fs::read)
        .find_map(|read| read.ok().filter(|id| !id.is_empty()));
    let source = platform.or_else(|| {
        fs::read("/proc/sys/kernel/hostname").ok().map(|mut name| {
            if name.last() == Some(&b'\n') {
                name.pop();
            }
            name
        })
    });
    let mut id = [0; 3];
    match source.filter(|source| !source.is_empty()) {
        Some(source) => {
            use sha2::Digest;
            id.copy_from_slice(&sha2::Sha256::digest(&source)[..3]);
        }
        None => id.copy_from_slice(&random_u64().to_be_bytes()[..3]),
    }
    id
});

/// xid's process ID, mixed with the cgroup so containers differ.
static XID_PID: LazyLock<u32> = LazyLock::new(|| {
    let pid = std::process::id();
    match fs::read("/proc/self/cpuset") {
        Ok(cpuset) if cpuset.len() > 1 => pid ^ CRC_IEEE.checksum(&cpuset),
        _ => pid,
    }
});

/// xid's counter, starting at a random 24-bit value.
static XID_COUNTER: LazyLock<AtomicU32> = LazyLock::new(|| {
    let bytes = random_u64().to_be_bytes();
    AtomicU32::new(u32::from(bytes[0]) << 16 | u32::from(bytes[1]) << 8 | u32::from(bytes[2]))
});

impl ShardMetadata {
    /// Go ReadMetadataPath.
    pub fn read(path: &Path) -> Result<ShardMetadata, LoadError> {
        let file = IndexFile::open(path)?;
        ShardMetadata::from_file(&file)
    }

    /// Go ReadMetadata: only the metadata sections, without version checks.
    pub(crate) fn from_file(file: &IndexFile) -> Result<ShardMetadata, LoadError> {
        let toc = Toc::read(file, TocSelection::Metadata)?;
        ShardMetadata::from_toc(file, &toc, VersionCheck::Any)
    }

    /// Go parseMetadata, plus readIndexData's version checks when the
    /// versions must be readable. A ".meta" file next to the shard replaces
    /// the repository section.
    pub(crate) fn from_toc(
        file: &IndexFile,
        toc: &Toc,
        check: VersionCheck,
    ) -> Result<ShardMetadata, LoadError> {
        let json: IndexMetadataJson = crate::go_json::from_slice(file.read(toc.metadata)?)?;
        let mut index = IndexMetadata::try_from(json)?;

        let repositories = ShardMetadata::read_repositories(file, toc, index.index_format_version);
        if check == VersionCheck::Readable
            && index.index_format_version != INDEX_FORMAT_VERSION
            && index.index_format_version != NEXT_INDEX_FORMAT_VERSION
        {
            return Err(LoadError::UnreadableVersion {
                found: index.index_format_version,
            });
        }
        let repositories = repositories?;

        if index.id.0.is_empty() {
            let Some(first) = repositories.first() else {
                return Err(LoadError::EmptyShard);
            };
            index.id = ShardId::from(Xid::backfill(&first.repository.name));
        }

        if check == VersionCheck::Readable {
            if index.index_feature_version < READ_MIN_FEATURE_VERSION {
                return Err(LoadError::FeatureTooOld {
                    found: index.index_feature_version,
                });
            }
            if index.index_min_reader_version > FEATURE_VERSION {
                return Err(LoadError::ReaderTooOld {
                    required: index.index_min_reader_version,
                });
            }
        }
        Ok(ShardMetadata {
            repositories,
            index,
        })
    }

    /// Every repository of the shard, tombstoned ones included.
    pub fn repositories(&self) -> impl Iterator<Item = &Repository> {
        self.repositories.iter().map(|stored| &stored.repository)
    }

    /// The first live repository named `name`.
    pub(crate) fn alive_named(&self, name: &RepoName) -> Liveness<'_> {
        match self
            .repositories()
            .find(|repo| repo.tombstone == Tombstone::Searchable && repo.name == *name)
        {
            Some(repo) => Liveness::Alive(repo),
            None => Liveness::Missing,
        }
    }

    /// Go parseMetadata's repositories: a list from format 17 on, else one
    /// repository.
    fn read_repositories(
        file: &IndexFile,
        toc: &Toc,
        format: FormatVersion,
    ) -> Result<Vec<StoredRepository>, LoadError> {
        let mut meta_path = OsString::from(file.name());
        meta_path.push(".meta");
        let meta = match fs::read(PathBuf::from(meta_path)) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(LoadError::MetaFile(error)),
        };
        let blob: &[u8] = if meta.is_empty() {
            file.read(toc.repo_metadata)?
        } else {
            &meta
        };
        let jsons: Vec<RepositoryJson> = if format.0 >= NEXT_INDEX_FORMAT_VERSION.0 {
            crate::go_json::from_slice(blob)?
        } else {
            vec![crate::go_json::from_slice(blob)?]
        };
        let mut repositories = Vec::with_capacity(jsons.len());
        for json in jsons {
            let file_tombstones = json.file_tombstones();
            repositories.push(StoredRepository {
                repository: Repository::try_from(json)?,
                file_tombstones,
            });
        }
        Ok(repositories)
    }
}

impl Xid {
    /// Go xid.NewWithTime.
    pub(crate) fn new(time: &Timestamp) -> Xid {
        let mut id = [0; 12];
        id[..4].copy_from_slice(&(time.unix_seconds() as u32).to_be_bytes());
        id[4..7].copy_from_slice(&*XID_MACHINE);
        let pid = *XID_PID;
        id[7] = (pid >> 8) as u8;
        id[8] = pid as u8;
        let counter = XID_COUNTER.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        id[9] = (counter >> 16) as u8;
        id[10] = (counter >> 8) as u8;
        id[11] = counter as u8;
        Xid(id)
    }

    /// Go backfillID: time 0, then the CRC-64 (ECMA) of the repository name.
    pub(crate) fn backfill(name: &RepoName) -> Xid {
        let mut id = [0; 12];
        id[4..].copy_from_slice(&CRC_ECMA.checksum(name.0.as_bytes()).to_be_bytes());
        Xid(id)
    }
}

impl From<Xid> for ShardId {
    /// Go xid.ID.String: 20 base32hex characters.
    fn from(id: Xid) -> ShardId {
        let mut value: u128 = 0;
        for byte in id.0 {
            value = value << 8 | u128::from(byte);
        }
        value <<= 4;
        let text = (0..20)
            .map(|index| char::from(XID_ALPHABET[(value >> (95 - 5 * index)) as usize & 0x1f]))
            .collect();
        ShardId(text)
    }
}

/// Random bits without a random number crate: std's per-instance random
/// hash keys.
fn random_u64() -> u64 {
    RandomState::new().hash_one(std::time::SystemTime::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_tombstones_match_exact_utf8_names() {
        let tombstones = FileTombstones(HashSet::from(["a/b.go".to_owned()]));
        assert!(!tombstones.is_empty());
        assert_eq!(tombstones.check(b"a/b.go"), FileLiveness::Tombstoned);
        assert_eq!(tombstones.check(b"a/B.go"), FileLiveness::Live);
        assert_eq!(tombstones.check(b"a/b.go\xff"), FileLiveness::Live);
        assert!(FileTombstones::default().is_empty());
    }
}
