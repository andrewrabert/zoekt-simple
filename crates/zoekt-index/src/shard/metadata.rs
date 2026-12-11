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
use crate::repository::{Rank, RepoName, Repository, TenantId, Tombstone};
use crate::shard::file::IndexFile;
use crate::shard::json::{IndexMetadataJson, go_parse_float};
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
    pub(crate) repositories: Vec<Repository>,
    pub index: IndexMetadata,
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

impl<'de> serde::Deserialize<'de> for FileTombstones {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<FileTombstones, D::Error> {
        let names: Option<std::collections::BTreeMap<String, serde::de::IgnoredAny>> =
            serde::Deserialize::deserialize(deserializer)?;
        Ok(FileTombstones(
            names.unwrap_or_default().into_keys().collect(),
        ))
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
        let json: IndexMetadataJson = serde_json::from_slice(file.read(toc.metadata)?)?;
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
            index.id = ShardId::from(Xid::backfill(&first.name));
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
        self.repositories.iter()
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
    ) -> Result<Vec<Repository>, LoadError> {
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
        // A repository is a JSON object: one, or from format 17 a list of them.
        let objects: Vec<serde_json::Map<String, serde_json::Value>> =
            if format.0 >= NEXT_INDEX_FORMAT_VERSION.0 {
                serde_json::from_slice(blob)?
            } else {
                vec![serde_json::from_slice(blob)?]
            };
        let mut repositories = Vec::with_capacity(objects.len());
        for object in objects {
            let mut repository: Repository =
                serde_json::from_value(serde_json::Value::Object(object))?;
            // Older shards record the ID and tenant only in the raw config. The
            // rank comes from the raw config's latestCommitDate or priority.
            if let Some(value) = repository.raw_config.get("repoid")
                && u32::from(repository.id) == 0
                && let Ok(id) = Repository::parse_id(value)
            {
                repository.id = id;
            }
            if let Some(value) = repository.raw_config.get("tenantID")
                && repository.tenant_id.0 == 0
                && let Ok(tenant) = value.parse::<i64>()
            {
                repository.tenant_id = TenantId(tenant);
            }
            if repository.raw_config.contains_key("latestCommitDate") {
                repository.rank = Rank(repository.latest_commit_date.months_since_1970());
            } else if let Some(value) = repository.raw_config.get("priority") {
                repository.priority = go_parse_float(value);
                if repository.rank.0 == 0 && repository.priority > 0.0 {
                    let priority = repository.priority;
                    repository.rank =
                        Rank((priority / (5000.0 + priority) * f64::from(u16::MAX)) as u16);
                }
            }
            repositories.push(repository);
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
        id[4..].copy_from_slice(&CRC_ECMA.checksum(name.as_str().as_bytes()).to_be_bytes());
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

    use crate::document::{Document, DocumentContent, Indexability, ShardDocument};
    use crate::file_match::FileName;
    use crate::go_vec::GoVec;
    use crate::repository::{BranchName, CommitId, RepositoryBranch};
    use crate::shard::shard_builder::ShardBuilder;

    fn repository(name: &str) -> Repository {
        Repository {
            branches: GoVec(vec![RepositoryBranch {
                name: BranchName("main".to_owned()),
                version: CommitId("c0ffee".to_owned()),
            }]),
            ..Repository::new(RepoName::try_from(name.to_owned()).unwrap())
        }
    }

    fn write_shard(dir: &Path, repository: Repository, id: &str) -> PathBuf {
        let mut builder =
            ShardBuilder::new(repository, Timestamp::default(), ShardId(id.to_owned()))
                .expect("valid repository");
        builder
            .add(ShardDocument::classify(
                Document {
                    name: FileName::from(b"a.go".to_vec()),
                    sub_repo_path: crate::repository::SubRepoPath::default(),
                    branches: vec![BranchName("main".to_owned())],
                    content: DocumentContent::Bytes(b"package a\n".to_vec()),
                },
                Indexability::Indexable,
            ))
            .expect("adds document");
        let path = dir.join("shard.zoekt");
        builder
            .write(fs::File::create(&path).expect("creates shard"))
            .expect("writes shard");
        path
    }

    #[test]
    fn formats_ids_as_base32hex_like_xid() {
        let id = Xid([
            0x4d, 0x88, 0xe1, 0x5b, 0x60, 0xf4, 0x86, 0xe4, 0x28, 0x41, 0x2d, 0xc9,
        ]);
        assert_eq!(
            ShardId::from(id),
            ShardId("9m4e2mr0ui3e8a215n4g".to_owned())
        );
        assert_eq!(
            ShardId::from(Xid([0; 12])),
            ShardId("00000000000000000000".to_owned())
        );
        assert_eq!(
            ShardId::from(Xid([0xff; 12])),
            ShardId("vvvvvvvvvvvvvvvvvvvg".to_owned())
        );
    }

    #[test]
    fn backfills_ids_from_the_crc64_of_the_repository_name() {
        assert_eq!(
            Xid::backfill(&RepoName::try_from("123456789".to_owned()).unwrap()),
            Xid([0, 0, 0, 0, 0x99, 0x5d, 0xc9, 0xbb, 0xdf, 0x19, 0x39, 0xfa])
        );
        assert_eq!(
            ShardId::from(Xid::backfill(
                &RepoName::try_from("repo".to_owned()).unwrap()
            )),
            ShardId("00000046r4b0rrasgtgg".to_owned())
        );
    }

    #[test]
    fn new_ids_start_with_the_time_and_differ() {
        let time = Timestamp::from(
            chrono::DateTime::parse_from_rfc3339("2024-01-02T03:04:05Z").expect("valid time"),
        );
        let first = Xid::new(&time);
        let second = Xid::new(&time);
        assert_eq!(first.0[..4], 1_704_164_645_u32.to_be_bytes());
        assert_eq!(first.0[..9], second.0[..9]);
        assert_ne!(first, second);
    }

    #[test]
    fn reads_metadata_of_a_written_shard() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_shard(dir.path(), repository("repo"), "my-id");
        let metadata = ShardMetadata::read(&path).expect("reads");
        assert_eq!(metadata.index.index_format_version, INDEX_FORMAT_VERSION);
        assert_eq!(metadata.index.index_feature_version, FEATURE_VERSION);
        assert_eq!(metadata.index.id, ShardId("my-id".to_owned()));
        let names: Vec<&RepoName> = metadata.repositories().map(|repo| &repo.name).collect();
        assert_eq!(names, [&RepoName::try_from("repo".to_owned()).unwrap()]);
        assert!(metadata.repositories[0].file_tombstones.is_empty());
    }

    #[test]
    fn backfills_a_missing_shard_id() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_shard(dir.path(), repository("repo"), "");
        let metadata = ShardMetadata::read(&path).expect("reads");
        assert_eq!(
            metadata.index.id,
            ShardId("00000046r4b0rrasgtgg".to_owned())
        );
    }

    #[test]
    fn finds_live_repositories_by_name() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_shard(dir.path(), repository("repo"), "id");
        let metadata = ShardMetadata::read(&path).expect("reads");
        assert!(matches!(
            metadata.alive_named(&RepoName::try_from("repo".to_owned()).unwrap()),
            Liveness::Alive(repo) if repo.name.as_str() == "repo"
        ));
        assert!(matches!(
            metadata.alive_named(&RepoName::try_from("other".to_owned()).unwrap()),
            Liveness::Missing
        ));
    }

    #[test]
    fn tombstoned_repositories_are_not_alive() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut tombstoned = repository("repo");
        tombstoned.tombstone = Tombstone::Tombstoned;
        let path = write_shard(dir.path(), tombstoned, "id");
        let metadata = ShardMetadata::read(&path).expect("reads");
        assert_eq!(metadata.repositories().count(), 1);
        assert!(matches!(
            metadata.alive_named(&RepoName::try_from("repo".to_owned()).unwrap()),
            Liveness::Missing
        ));
    }

    #[test]
    fn meta_sidecar_replaces_the_repository_section() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_shard(dir.path(), repository("repo"), "id");
        let mut json = serde_json::to_value(repository("renamed")).expect("encodes");
        json["FileTombstones"] = serde_json::json!({ "a.go": {} });
        fs::write(dir.path().join("shard.zoekt.meta"), json.to_string()).expect("writes meta");
        let metadata = ShardMetadata::read(&path).expect("reads");
        let names: Vec<&RepoName> = metadata.repositories().map(|repo| &repo.name).collect();
        assert_eq!(names, [&RepoName::try_from("renamed".to_owned()).unwrap()]);
        assert_eq!(
            metadata.repositories[0].file_tombstones.check(b"a.go"),
            FileLiveness::Tombstoned
        );
    }

    /// The repository read from a shard whose ".meta" sidecar is `json`.
    fn sidecar(json: &str) -> Repository {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_shard(dir.path(), repository("repo"), "id");
        fs::write(dir.path().join("shard.zoekt.meta"), json).expect("writes meta");
        let mut metadata = ShardMetadata::read(&path).expect("reads");
        metadata.repositories.remove(0)
    }

    #[test]
    fn older_shards_take_id_and_tenant_from_raw_config() {
        let repo = sidecar(r#"{"Name":"r","RawConfig":{"repoid":"17","tenantID":"5"}}"#);
        assert_eq!(u32::from(repo.id), 17);
        assert_eq!(repo.tenant_id, TenantId(5));
    }

    #[test]
    fn stored_id_and_tenant_win_over_raw_config() {
        let repo = sidecar(
            r#"{"Name":"r","ID":1,"TenantID":2,"RawConfig":{"repoid":"17","tenantID":"5"}}"#,
        );
        assert_eq!(u32::from(repo.id), 1);
        assert_eq!(repo.tenant_id, TenantId(2));
    }

    #[test]
    fn ranks_by_latest_commit_date_when_raw_config_has_one() {
        let repo = sidecar(
            r#"{"Name":"r","Rank":3,"LatestCommitDate":"1971-02-01T00:00:00Z","RawConfig":{"latestCommitDate":"x","priority":"100"}}"#,
        );
        assert_eq!(repo.rank, Rank(13));
        assert_eq!(repo.priority, 0.0);
    }

    #[test]
    fn ranks_by_priority_when_unranked() {
        let repo = sidecar(r#"{"Name":"r","RawConfig":{"priority":"5000"}}"#);
        assert_eq!(repo.priority, 5000.0);
        assert_eq!(repo.rank, Rank(32767));
        let ranked = sidecar(r#"{"Name":"r","Rank":4,"RawConfig":{"priority":"5000"}}"#);
        assert_eq!(ranked.rank, Rank(4));
    }

    #[test]
    fn unparsable_priority_is_zero() {
        let repo = sidecar(r#"{"Name":"r","RawConfig":{"priority":"high"}}"#);
        assert_eq!(repo.priority, 0.0);
        assert_eq!(repo.rank, Rank(0));
    }

    #[test]
    fn a_repository_that_is_not_a_json_object_is_rejected() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_shard(dir.path(), repository("repo"), "id");
        fs::write(dir.path().join("shard.zoekt.meta"), r#"[0,0,"x"]"#).expect("writes meta");
        assert!(matches!(
            ShardMetadata::read(&path),
            Err(LoadError::Json(_))
        ));
    }

    #[test]
    fn unreadable_meta_sidecar_is_an_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_shard(dir.path(), repository("repo"), "id");
        fs::create_dir(dir.path().join("shard.zoekt.meta")).expect("creates directory");
        assert!(matches!(
            ShardMetadata::read(&path),
            Err(LoadError::MetaFile(_))
        ));
    }

    #[test]
    fn missing_shard_is_an_io_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert!(matches!(
            ShardMetadata::read(&dir.path().join("absent.zoekt")),
            Err(LoadError::Io(error)) if error.kind() == io::ErrorKind::NotFound
        ));
    }
}
