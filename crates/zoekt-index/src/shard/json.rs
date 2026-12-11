//! The JSON of the shard's index metadata section, and times as JSON.
//! `Repository` derives its own JSON.

use std::collections::BTreeMap;

use chrono::{DateTime, Offset, Timelike};
use serde::{Deserialize, Deserializer};

use crate::metadata::{
    ContentCharset, FeatureVersion, FormatVersion, IndexMetadata, LanguageCode, ShardId,
    ZoektVersion,
};
use crate::time::Timestamp;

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
pub(crate) fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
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

impl serde::Serialize for Timestamp {
    /// RFC 3339 with nanoseconds, trailing zeros trimmed, and "Z" for UTC.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(&JsonTime::from(self), serializer)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    /// RFC 3339.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Timestamp, D::Error> {
        Timestamp::try_from(JsonTime::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

/// Go strconv.ParseFloat, where an error gives 0: out-of-range values are
/// errors in Go, not infinities.
pub(crate) fn go_parse_float(value: &str) -> f64 {
    match value.parse::<f64>() {
        Ok(parsed) if parsed.is_infinite() && !value.to_ascii_lowercase().contains("inf") => 0.0,
        Ok(parsed) => parsed,
        Err(_) => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::go_vec::GoVec;
    use crate::repository::{
        BranchName, CommitId, IndexOptionsHash, Rank, RepoMetadata, RepoName, RepoSource, RepoUrl,
        Repository, RepositoryBranch, SkippedFileCount, SkippedFiles, SubRepoPath, SymbolIndex,
        TenantId, Tombstone,
    };
    use crate::shard::metadata::FileTombstones;

    fn repository(json: &str) -> Repository {
        serde_json::from_str(json).expect("decodes")
    }

    #[test]
    fn a_repository_without_a_name_is_rejected() {
        for json in ["{}", r#"{"Name":""}"#] {
            assert!(serde_json::from_str::<Repository>(json).is_err(), "{json}");
        }
    }

    #[test]
    fn a_time_that_is_not_rfc3339_is_rejected() {
        assert!(
            serde_json::from_str::<Repository>(r#"{"Name":"r","LatestCommitDate":"yesterday"}"#)
                .is_err()
        );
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
        assert_eq!(repo.name, RepoName::try_from("r".to_owned()).unwrap());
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
            RepoName::try_from("lib".to_owned()).unwrap()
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
        let repo = repository(r#"{"Name":"r","FileTombstones":{"a.go":{},"b/c.go":true}}"#);
        assert_eq!(
            repo.file_tombstones,
            FileTombstones(["a.go".to_owned(), "b/c.go".to_owned()].into())
        );
    }

    #[test]
    fn writes_empty_branches_as_null_and_omits_zero_skipped_counts() {
        let json = serde_json::to_value(Repository::new(
            RepoName::try_from(String::from("repo")).unwrap(),
        ))
        .expect("encodes");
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
            ..Repository::new(RepoName::try_from(String::from("repo")).unwrap())
        };
        let json = serde_json::to_value(&repository).expect("encodes");
        assert_eq!(
            json["SkippedFiles"],
            serde_json::json!({ "TooLarge": { "Total": 2 } })
        );
    }

    #[test]
    fn repository_round_trips_through_json() {
        let original = Repository {
            tenant_id: TenantId(1),
            id: zoekt_query::RepoId::from(9),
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
            ..Repository::new(RepoName::try_from("r".to_owned()).unwrap())
        };
        let text = serde_json::to_string(&original).expect("encodes");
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
