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
