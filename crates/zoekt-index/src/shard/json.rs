//! The JSON of the shard metadata sections: Go's zoekt.Repository and
//! zoekt.IndexMetadata, with Go's field names and null maps and slices.

use std::collections::BTreeMap;

use chrono::{DateTime, Offset, Timelike};
use serde::{Deserialize, Deserializer};

use crate::go_vec::GoVec;
use crate::metadata::{
    ContentCharset, FeatureVersion, FormatVersion, IndexMetadata, LanguageCode, ShardId,
    ZoektVersion,
};
use crate::repository::{
    BranchName, CommitId, CommitUrlTemplate, FileUrlTemplate, IndexOptionsHash,
    LineFragmentTemplate, Rank, RepoMetadata, RepoName, RepoSource, RepoUrl, Repository,
    RepositoryBranch, SkippedFileCount, SkippedFiles, SubRepoPath, SymbolIndex, TenantId,
    Tombstone,
};
use crate::shard::metadata::FileTombstones;
use crate::time::Timestamp;

/// Go zoekt.Repository on the wire.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct RepositoryJson {
    #[serde(rename = "TenantID")]
    tenant_id: i64,
    #[serde(rename = "ID")]
    id: u32,
    name: String,
    #[serde(rename = "URL")]
    url: String,
    metadata: Option<BTreeMap<String, String>>,
    source: String,
    branches: Option<Vec<RepositoryBranchJson>>,
    #[serde(deserialize_with = "null_as_default")]
    sub_repo_map: BTreeMap<String, SubRepositoryJson>,
    #[serde(rename = "CommitURLTemplate")]
    commit_url_template: String,
    #[serde(rename = "FileURLTemplate")]
    file_url_template: String,
    line_fragment_template: String,
    raw_config: Option<BTreeMap<String, String>>,
    rank: u16,
    index_options: String,
    has_symbols: bool,
    tombstone: bool,
    latest_commit_date: JsonTime,
    #[serde(skip_serializing_if = "Option::is_none")]
    skipped_files: Option<SkippedFilesJson>,
    /// Files of a compound shard removed from search; shards this crate
    /// writes have none.
    #[serde(skip_serializing)]
    file_tombstones: BTreeMap<String, serde::de::IgnoredAny>,
}

/// A sub-repository on the wire. Its metadata, nested sub-repositories and
/// raw config are always null.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct SubRepositoryJson {
    #[serde(rename = "TenantID")]
    tenant_id: i64,
    #[serde(rename = "ID")]
    id: u32,
    name: String,
    #[serde(rename = "URL")]
    url: String,
    #[serde(skip_deserializing)]
    metadata: (),
    source: String,
    branches: Option<Vec<RepositoryBranchJson>>,
    #[serde(skip_deserializing)]
    sub_repo_map: (),
    #[serde(rename = "CommitURLTemplate")]
    commit_url_template: String,
    #[serde(rename = "FileURLTemplate")]
    file_url_template: String,
    line_fragment_template: String,
    #[serde(skip_deserializing)]
    raw_config: (),
    rank: u16,
    index_options: String,
    has_symbols: bool,
    tombstone: bool,
    latest_commit_date: JsonTime,
    #[serde(skip_serializing_if = "Option::is_none")]
    skipped_files: Option<SkippedFilesJson>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct SkippedFilesJson {
    #[serde(skip_serializing_if = "Option::is_none")]
    too_large: Option<SkippedFileCountJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    too_small: Option<SkippedFileCountJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    binary: Option<SkippedFileCountJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    too_many_trigrams: Option<SkippedFileCountJson>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct SkippedFileCountJson {
    #[serde(skip_serializing_if = "Option::is_none")]
    total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    default_branch: Option<u64>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct RepositoryBranchJson {
    name: String,
    version: String,
}

/// Go zoekt.IndexMetadata on the wire.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct IndexMetadataJson {
    index_format_version: i64,
    index_feature_version: i64,
    index_min_reader_version: i64,
    index_time: JsonTime,
    #[serde(rename = "PlainASCII")]
    plain_ascii: bool,
    #[serde(deserialize_with = "null_as_default")]
    language_map: BTreeMap<String, u16>,
    zoekt_version: String,
    #[serde(rename = "ID")]
    id: String,
}

/// Go time.Time on the wire: RFC 3339 with nanoseconds, trailing zeros
/// trimmed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub(crate) struct JsonTime(String);

/// A time in shard JSON that is not RFC 3339.
#[derive(Debug, thiserror::Error)]
#[error("parse time {value:?}")]
pub struct JsonTimeError {
    value: String,
    source: chrono::ParseError,
}

/// Go decodes JSON null into a map as "no change", leaving it empty.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

impl Default for JsonTime {
    /// Go's zero time.
    fn default() -> JsonTime {
        JsonTime::from(&Timestamp::default())
    }
}

impl From<&Repository> for RepositoryJson {
    fn from(repository: &Repository) -> RepositoryJson {
        RepositoryJson {
            tenant_id: repository.tenant_id.0,
            id: u32::from(repository.id),
            name: repository.name.0.clone(),
            url: repository.url.0.clone(),
            metadata: match &repository.metadata {
                RepoMetadata::Unset => None,
                RepoMetadata::Entries(entries) => Some(entries.clone()),
            },
            source: repository.source.0.clone(),
            branches: branches_json(&repository.branches),
            sub_repo_map: repository
                .sub_repo_map
                .iter()
                .filter(|(path, _)| !path.0.is_empty())
                .map(|(path, sub)| (path.0.clone(), SubRepositoryJson::from(sub)))
                .collect(),
            commit_url_template: repository.commit_url_template.0.clone(),
            file_url_template: repository.file_url_template.0.clone(),
            line_fragment_template: repository.line_fragment_template.0.clone(),
            raw_config: Some(repository.raw_config.clone()),
            rank: repository.rank.0,
            index_options: repository.index_options.0.clone(),
            has_symbols: repository.has_symbols == SymbolIndex::Indexed,
            tombstone: repository.tombstone == Tombstone::Tombstoned,
            latest_commit_date: JsonTime::from(&repository.latest_commit_date),
            skipped_files: skipped_files_json(&repository.skipped_files),
            file_tombstones: BTreeMap::new(),
        }
    }
}

impl RepositoryJson {
    /// The names of the files Go's FileTombstones removes from search.
    pub(crate) fn file_tombstones(&self) -> FileTombstones {
        FileTombstones(self.file_tombstones.keys().cloned().collect())
    }
}

impl TryFrom<RepositoryJson> for Repository {
    type Error = JsonTimeError;

    /// Go Repository.UnmarshalJSON: the decoded fields, then the ID, tenant
    /// and rank that older shards only record in the raw config.
    fn try_from(json: RepositoryJson) -> Result<Repository, JsonTimeError> {
        let mut sub_repo_map = BTreeMap::new();
        for (path, sub) in json.sub_repo_map {
            sub_repo_map.insert(SubRepoPath(path), Repository::try_from(sub)?);
        }
        let mut repository = Repository {
            tenant_id: TenantId(json.tenant_id),
            id: zoekt_query::RepoId::from(json.id),
            name: RepoName(json.name),
            url: RepoUrl(json.url),
            metadata: json
                .metadata
                .map_or(RepoMetadata::Unset, RepoMetadata::Entries),
            source: RepoSource(json.source),
            branches: branches_domain(json.branches),
            sub_repo_map,
            commit_url_template: CommitUrlTemplate(json.commit_url_template),
            file_url_template: FileUrlTemplate(json.file_url_template),
            line_fragment_template: LineFragmentTemplate(json.line_fragment_template),
            priority: 0.0,
            raw_config: json.raw_config.unwrap_or_default(),
            rank: Rank(json.rank),
            index_options: IndexOptionsHash(json.index_options),
            has_symbols: if json.has_symbols {
                SymbolIndex::Indexed
            } else {
                SymbolIndex::Absent
            },
            tombstone: if json.tombstone {
                Tombstone::Tombstoned
            } else {
                Tombstone::Searchable
            },
            latest_commit_date: Timestamp::try_from(json.latest_commit_date)?,
            skipped_files: json
                .skipped_files
                .map(SkippedFiles::from)
                .unwrap_or_default(),
        };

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
        Ok(repository)
    }
}

impl From<&Repository> for SubRepositoryJson {
    fn from(repository: &Repository) -> SubRepositoryJson {
        SubRepositoryJson {
            tenant_id: repository.tenant_id.0,
            id: u32::from(repository.id),
            name: repository.name.0.clone(),
            url: repository.url.0.clone(),
            metadata: (),
            source: repository.source.0.clone(),
            branches: branches_json(&repository.branches),
            sub_repo_map: (),
            commit_url_template: repository.commit_url_template.0.clone(),
            file_url_template: repository.file_url_template.0.clone(),
            line_fragment_template: repository.line_fragment_template.0.clone(),
            raw_config: (),
            rank: repository.rank.0,
            index_options: repository.index_options.0.clone(),
            has_symbols: repository.has_symbols == SymbolIndex::Indexed,
            tombstone: repository.tombstone == Tombstone::Tombstoned,
            latest_commit_date: JsonTime::from(&repository.latest_commit_date),
            skipped_files: skipped_files_json(&repository.skipped_files),
        }
    }
}

impl TryFrom<SubRepositoryJson> for Repository {
    type Error = JsonTimeError;

    /// A sub-repository has no raw config, so none of Go's raw config rules
    /// apply.
    fn try_from(json: SubRepositoryJson) -> Result<Repository, JsonTimeError> {
        Ok(Repository {
            tenant_id: TenantId(json.tenant_id),
            id: zoekt_query::RepoId::from(json.id),
            name: RepoName(json.name),
            url: RepoUrl(json.url),
            metadata: RepoMetadata::Unset,
            source: RepoSource(json.source),
            branches: branches_domain(json.branches),
            sub_repo_map: BTreeMap::new(),
            commit_url_template: CommitUrlTemplate(json.commit_url_template),
            file_url_template: FileUrlTemplate(json.file_url_template),
            line_fragment_template: LineFragmentTemplate(json.line_fragment_template),
            priority: 0.0,
            raw_config: BTreeMap::new(),
            rank: Rank(json.rank),
            index_options: IndexOptionsHash(json.index_options),
            has_symbols: if json.has_symbols {
                SymbolIndex::Indexed
            } else {
                SymbolIndex::Absent
            },
            tombstone: if json.tombstone {
                Tombstone::Tombstoned
            } else {
                Tombstone::Searchable
            },
            latest_commit_date: Timestamp::try_from(json.latest_commit_date)?,
            skipped_files: json
                .skipped_files
                .map(SkippedFiles::from)
                .unwrap_or_default(),
        })
    }
}

impl From<&RepositoryBranch> for RepositoryBranchJson {
    fn from(branch: &RepositoryBranch) -> RepositoryBranchJson {
        RepositoryBranchJson {
            name: branch.name.0.clone(),
            version: branch.version.0.clone(),
        }
    }
}

impl From<RepositoryBranchJson> for RepositoryBranch {
    fn from(json: RepositoryBranchJson) -> RepositoryBranch {
        RepositoryBranch {
            name: BranchName(json.name),
            version: CommitId(json.version),
        }
    }
}

impl From<&SkippedFiles> for SkippedFilesJson {
    fn from(skipped: &SkippedFiles) -> SkippedFilesJson {
        SkippedFilesJson {
            too_large: skipped_count_json(&skipped.too_large),
            too_small: skipped_count_json(&skipped.too_small),
            binary: skipped_count_json(&skipped.binary),
            too_many_trigrams: skipped_count_json(&skipped.too_many_trigrams),
        }
    }
}

impl From<SkippedFilesJson> for SkippedFiles {
    fn from(json: SkippedFilesJson) -> SkippedFiles {
        SkippedFiles {
            too_large: json
                .too_large
                .map(SkippedFileCount::from)
                .unwrap_or_default(),
            too_small: json
                .too_small
                .map(SkippedFileCount::from)
                .unwrap_or_default(),
            binary: json.binary.map(SkippedFileCount::from).unwrap_or_default(),
            too_many_trigrams: json
                .too_many_trigrams
                .map(SkippedFileCount::from)
                .unwrap_or_default(),
        }
    }
}

impl From<&SkippedFileCount> for SkippedFileCountJson {
    fn from(count: &SkippedFileCount) -> SkippedFileCountJson {
        SkippedFileCountJson {
            total: Some(count.total).filter(|&total| total != 0),
            default_branch: Some(count.default_branch).filter(|&count| count != 0),
        }
    }
}

impl From<SkippedFileCountJson> for SkippedFileCount {
    fn from(json: SkippedFileCountJson) -> SkippedFileCount {
        SkippedFileCount {
            total: json.total.unwrap_or(0),
            default_branch: json.default_branch.unwrap_or(0),
        }
    }
}

impl From<&IndexMetadata> for IndexMetadataJson {
    fn from(metadata: &IndexMetadata) -> IndexMetadataJson {
        IndexMetadataJson {
            index_format_version: metadata.index_format_version.0,
            index_feature_version: metadata.index_feature_version.0,
            index_min_reader_version: metadata.index_min_reader_version.0,
            index_time: JsonTime::from(&metadata.index_time),
            plain_ascii: metadata.plain_ascii == ContentCharset::PlainAscii,
            language_map: metadata
                .language_map
                .iter()
                .map(|(name, code)| (name.clone(), code.0))
                .collect(),
            zoekt_version: metadata.zoekt_version.0.clone(),
            id: metadata.id.0.clone(),
        }
    }
}

impl TryFrom<IndexMetadataJson> for IndexMetadata {
    type Error = JsonTimeError;

    fn try_from(json: IndexMetadataJson) -> Result<IndexMetadata, JsonTimeError> {
        Ok(IndexMetadata {
            index_format_version: FormatVersion(json.index_format_version),
            index_feature_version: FeatureVersion(json.index_feature_version),
            index_min_reader_version: FeatureVersion(json.index_min_reader_version),
            index_time: Timestamp::try_from(json.index_time)?,
            plain_ascii: if json.plain_ascii {
                ContentCharset::PlainAscii
            } else {
                ContentCharset::Unicode
            },
            language_map: json
                .language_map
                .into_iter()
                .map(|(name, code)| (name, LanguageCode(code)))
                .collect(),
            zoekt_version: ZoektVersion(json.zoekt_version),
            id: ShardId(json.id),
        })
    }
}

impl From<&Timestamp> for JsonTime {
    /// Go time.Time.MarshalJSON: RFC 3339 with the fraction trimmed of
    /// trailing zeros, and "Z" for a zero offset.
    fn from(time: &Timestamp) -> JsonTime {
        let datetime = time.as_datetime();
        let mut text = datetime.format("%Y-%m-%dT%H:%M:%S").to_string();
        let nanos = datetime.nanosecond() % 1_000_000_000;
        if nanos != 0 {
            let fraction = format!("{nanos:09}");
            text.push('.');
            text.push_str(fraction.trim_end_matches('0'));
        }
        let offset = datetime.offset().fix().local_minus_utc();
        if offset == 0 {
            text.push('Z');
        } else {
            let sign = if offset < 0 { '-' } else { '+' };
            let minutes = offset.unsigned_abs() / 60;
            text.push_str(&format!("{sign}{:02}:{:02}", minutes / 60, minutes % 60));
        }
        JsonTime(text)
    }
}

impl TryFrom<JsonTime> for Timestamp {
    type Error = JsonTimeError;

    fn try_from(json: JsonTime) -> Result<Timestamp, JsonTimeError> {
        match DateTime::parse_from_rfc3339(&json.0) {
            Ok(datetime) => Ok(Timestamp::from(datetime)),
            Err(source) => Err(JsonTimeError {
                value: json.0,
                source,
            }),
        }
    }
}

/// An empty branch list is Go's nil slice, written as null.
fn branches_json(branches: &GoVec<RepositoryBranch>) -> Option<Vec<RepositoryBranchJson>> {
    if branches.0.is_empty() {
        return None;
    }
    Some(branches.0.iter().map(RepositoryBranchJson::from).collect())
}

fn branches_domain(branches: Option<Vec<RepositoryBranchJson>>) -> GoVec<RepositoryBranch> {
    branches
        .unwrap_or_default()
        .into_iter()
        .map(RepositoryBranch::from)
        .collect()
}

/// Go omitzero: no counts at all are left out.
fn skipped_files_json(skipped: &SkippedFiles) -> Option<SkippedFilesJson> {
    if *skipped == SkippedFiles::default() {
        return None;
    }
    Some(SkippedFilesJson::from(skipped))
}

fn skipped_count_json(count: &SkippedFileCount) -> Option<SkippedFileCountJson> {
    if *count == SkippedFileCount::default() {
        return None;
    }
    Some(SkippedFileCountJson::from(count))
}

/// Go strconv.ParseFloat, where an error gives 0: out-of-range values are
/// errors in Go, not infinities.
fn go_parse_float(value: &str) -> f64 {
    match value.parse::<f64>() {
        Ok(parsed) if parsed.is_infinite() && !value.to_ascii_lowercase().contains("inf") => 0.0,
        Ok(parsed) => parsed,
        Err(_) => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repository(json: &str) -> Repository {
        Repository::try_from(serde_json::from_str::<RepositoryJson>(json).expect("decodes"))
            .expect("valid times")
    }

    fn at(rfc3339: &str) -> Timestamp {
        Timestamp::from(DateTime::parse_from_rfc3339(rfc3339).expect("valid RFC 3339"))
    }

    #[test]
    fn writes_times_like_go() {
        assert_eq!(
            JsonTime::from(&Timestamp::default()),
            JsonTime("0001-01-01T00:00:00Z".to_owned())
        );
        assert_eq!(
            JsonTime::from(&at("2024-05-06T07:08:09.500+02:00")),
            JsonTime("2024-05-06T07:08:09.5+02:00".to_owned())
        );
        assert_eq!(
            JsonTime::from(&at("2024-05-06T07:08:09.000000001-09:30")),
            JsonTime("2024-05-06T07:08:09.000000001-09:30".to_owned())
        );
    }

    #[test]
    fn reads_times_back_with_their_offset() {
        let time = Timestamp::try_from(JsonTime("2024-05-06T07:08:09.5+02:00".to_owned()))
            .expect("parses");
        assert_eq!(time, at("2024-05-06T07:08:09.500+02:00"));
        assert_eq!(time.as_datetime().offset().local_minus_utc(), 7200);
    }

    #[test]
    fn rejects_times_that_are_not_rfc3339() {
        let error = Timestamp::try_from(JsonTime("yesterday".to_owned())).expect_err("invalid");
        assert_eq!(error.to_string(), "parse time \"yesterday\"");
    }

    #[test]
    fn decodes_null_and_missing_fields_as_empty() {
        let repo = repository(
            r#"{"Name":"r","Metadata":null,"SubRepoMap":null,"Branches":null,"RawConfig":null}"#,
        );
        assert_eq!(repo.name, RepoName("r".to_owned()));
        assert_eq!(repo.metadata, RepoMetadata::Unset);
        assert!(repo.sub_repo_map.is_empty());
        assert!(repo.branches.is_empty());
        assert!(repo.raw_config.is_empty());
        assert_eq!(repo.latest_commit_date, Timestamp::default());
        assert_eq!(repo.skipped_files, SkippedFiles::default());
    }

    #[test]
    fn decodes_repository_fields() {
        let repo = repository(
            r#"{"TenantID":3,"ID":42,"Name":"r","URL":"https://x/r","Metadata":{"k":"v"},
                "Branches":[{"Name":"main","Version":"abc"}],
                "SubRepoMap":{"lib":{"Name":"lib","Branches":null}},
                "Rank":9,"HasSymbols":true,"Tombstone":true,
                "LatestCommitDate":"2020-01-01T00:00:00Z",
                "SkippedFiles":{"Binary":{"Total":2,"DefaultBranch":1}}}"#,
        );
        assert_eq!(repo.tenant_id, TenantId(3));
        assert_eq!(u32::from(repo.id), 42);
        assert_eq!(repo.url, RepoUrl("https://x/r".to_owned()));
        assert_eq!(
            repo.metadata,
            RepoMetadata::Entries(BTreeMap::from([("k".to_owned(), "v".to_owned())]))
        );
        assert_eq!(
            repo.branches.0,
            [RepositoryBranch {
                name: BranchName("main".to_owned()),
                version: CommitId("abc".to_owned()),
            }]
        );
        assert_eq!(
            repo.sub_repo_map[&SubRepoPath("lib".to_owned())].name,
            RepoName("lib".to_owned())
        );
        assert_eq!(repo.rank, Rank(9));
        assert_eq!(repo.has_symbols, SymbolIndex::Indexed);
        assert_eq!(repo.tombstone, Tombstone::Tombstoned);
        assert_eq!(repo.latest_commit_date, at("2020-01-01T00:00:00Z"));
        assert_eq!(
            repo.skipped_files.binary,
            SkippedFileCount {
                total: 2,
                default_branch: 1
            }
        );
    }

    #[test]
    fn older_shards_take_id_and_tenant_from_raw_config() {
        let repo = repository(r#"{"RawConfig":{"repoid":"17","tenantID":"5"}}"#);
        assert_eq!(u32::from(repo.id), 17);
        assert_eq!(repo.tenant_id, TenantId(5));
    }

    #[test]
    fn stored_id_and_tenant_win_over_raw_config() {
        let repo =
            repository(r#"{"ID":1,"TenantID":2,"RawConfig":{"repoid":"17","tenantID":"5"}}"#);
        assert_eq!(u32::from(repo.id), 1);
        assert_eq!(repo.tenant_id, TenantId(2));
    }

    #[test]
    fn ranks_by_latest_commit_date_when_raw_config_has_one() {
        let repo = repository(
            r#"{"Rank":3,"LatestCommitDate":"1971-02-01T00:00:00Z","RawConfig":{"latestCommitDate":"x","priority":"100"}}"#,
        );
        assert_eq!(repo.rank, Rank(13));
        assert_eq!(repo.priority, 0.0);
    }

    #[test]
    fn ranks_by_priority_when_unranked() {
        let repo = repository(r#"{"RawConfig":{"priority":"5000"}}"#);
        assert_eq!(repo.priority, 5000.0);
        assert_eq!(repo.rank, Rank(32767));
        let ranked = repository(r#"{"Rank":4,"RawConfig":{"priority":"5000"}}"#);
        assert_eq!(ranked.rank, Rank(4));
    }

    #[test]
    fn unparsable_priority_is_zero() {
        let repo = repository(r#"{"RawConfig":{"priority":"high"}}"#);
        assert_eq!(repo.priority, 0.0);
        assert_eq!(repo.rank, Rank(0));
    }

    #[test]
    fn parses_floats_like_go() {
        assert_eq!(go_parse_float("2.5"), 2.5);
        assert_eq!(go_parse_float("1e400"), 0.0);
        assert_eq!(go_parse_float("-1e400"), 0.0);
        assert_eq!(go_parse_float("inf"), f64::INFINITY);
        assert_eq!(go_parse_float("-Inf"), f64::NEG_INFINITY);
        assert_eq!(go_parse_float(""), 0.0);
    }

    #[test]
    fn reads_file_tombstone_names() {
        let json: RepositoryJson =
            serde_json::from_str(r#"{"FileTombstones":{"a.go":{},"b/c.go":true}}"#)
                .expect("decodes");
        assert_eq!(
            json.file_tombstones(),
            FileTombstones(["a.go".to_owned(), "b/c.go".to_owned()].into())
        );
    }

    #[test]
    fn writes_empty_branches_as_null_and_omits_zero_skipped_counts() {
        let json =
            serde_json::to_value(RepositoryJson::from(&Repository::default())).expect("encodes");
        assert_eq!(json["Branches"], serde_json::Value::Null);
        assert_eq!(json["Metadata"], serde_json::Value::Null);
        assert!(json.get("SkippedFiles").is_none());
        assert!(json.get("FileTombstones").is_none());
    }

    #[test]
    fn writes_only_nonzero_skipped_counts() {
        let repository = Repository {
            skipped_files: SkippedFiles {
                too_large: SkippedFileCount {
                    total: 2,
                    default_branch: 0,
                },
                ..SkippedFiles::default()
            },
            ..Repository::default()
        };
        let json = serde_json::to_value(RepositoryJson::from(&repository)).expect("encodes");
        assert_eq!(
            json["SkippedFiles"],
            serde_json::json!({ "TooLarge": { "Total": 2 } })
        );
    }

    #[test]
    fn writes_sub_repositories_without_nested_maps() {
        let mut repository = Repository::default();
        repository
            .sub_repo_map
            .insert(SubRepoPath(String::new()), Repository::default());
        repository.sub_repo_map.insert(
            SubRepoPath("lib".to_owned()),
            Repository {
                name: RepoName("lib".to_owned()),
                ..Repository::default()
            },
        );
        let json = serde_json::to_value(RepositoryJson::from(&repository)).expect("encodes");
        let map = json["SubRepoMap"].as_object().expect("an object");
        assert_eq!(map.keys().collect::<Vec<_>>(), ["lib"]);
        assert_eq!(map["lib"]["Name"], "lib");
        assert_eq!(map["lib"]["RawConfig"], serde_json::Value::Null);
        assert_eq!(map["lib"]["SubRepoMap"], serde_json::Value::Null);
    }

    #[test]
    fn repository_round_trips_through_json() {
        let original = Repository {
            tenant_id: TenantId(1),
            id: zoekt_query::RepoId::from(9),
            name: RepoName("r".to_owned()),
            url: RepoUrl("https://x/r".to_owned()),
            metadata: RepoMetadata::Entries(BTreeMap::new()),
            source: RepoSource("src".to_owned()),
            branches: GoVec(vec![RepositoryBranch {
                name: BranchName("main".to_owned()),
                version: CommitId("abc".to_owned()),
            }]),
            raw_config: BTreeMap::from([("public".to_owned(), "1".to_owned())]),
            rank: Rank(7),
            index_options: IndexOptionsHash("hash".to_owned()),
            has_symbols: SymbolIndex::Indexed,
            latest_commit_date: at("2021-03-04T05:06:07+01:00"),
            ..Repository::default()
        };
        let text = serde_json::to_string(&RepositoryJson::from(&original)).expect("encodes");
        let decoded = repository(&text);
        assert_eq!(decoded.tenant_id, original.tenant_id);
        assert_eq!(decoded.id, original.id);
        assert_eq!(decoded.name, original.name);
        assert_eq!(decoded.url, original.url);
        assert_eq!(decoded.metadata, original.metadata);
        assert_eq!(decoded.source, original.source);
        assert_eq!(decoded.branches, original.branches);
        assert_eq!(decoded.raw_config, original.raw_config);
        assert_eq!(decoded.rank, original.rank);
        assert_eq!(decoded.index_options, original.index_options);
        assert_eq!(decoded.has_symbols, original.has_symbols);
        assert_eq!(decoded.latest_commit_date, original.latest_commit_date);
    }

    #[test]
    fn index_metadata_round_trips_through_json() {
        let original = IndexMetadata {
            index_format_version: FormatVersion(16),
            index_feature_version: FeatureVersion(12),
            index_min_reader_version: FeatureVersion(10),
            index_time: at("2022-02-02T02:02:02Z"),
            plain_ascii: ContentCharset::PlainAscii,
            language_map: BTreeMap::from([("Go".to_owned(), LanguageCode(1))]),
            zoekt_version: ZoektVersion("v1".to_owned()),
            id: ShardId("abc".to_owned()),
        };
        let text = serde_json::to_string(&IndexMetadataJson::from(&original)).expect("encodes");
        let decoded = IndexMetadata::try_from(
            serde_json::from_str::<IndexMetadataJson>(&text).expect("decodes"),
        )
        .expect("valid time");
        assert_eq!(decoded.index_format_version, original.index_format_version);
        assert_eq!(
            decoded.index_feature_version,
            original.index_feature_version
        );
        assert_eq!(
            decoded.index_min_reader_version,
            original.index_min_reader_version
        );
        assert_eq!(decoded.index_time, original.index_time);
        assert_eq!(decoded.plain_ascii, original.plain_ascii);
        assert_eq!(decoded.language_map, original.language_map);
        assert_eq!(decoded.zoekt_version, original.zoekt_version);
        assert_eq!(decoded.id, original.id);
    }

    #[test]
    fn index_metadata_decodes_null_language_map_as_empty() {
        let decoded = IndexMetadata::try_from(
            serde_json::from_str::<IndexMetadataJson>(r#"{"LanguageMap":null,"PlainASCII":false}"#)
                .expect("decodes"),
        )
        .expect("valid time");
        assert!(decoded.language_map.is_empty());
        assert_eq!(decoded.plain_ascii, ContentCharset::Unicode);
        assert_eq!(decoded.index_time, Timestamp::default());
    }
}
