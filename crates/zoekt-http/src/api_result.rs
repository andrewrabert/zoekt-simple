use std::collections::BTreeMap;

use zoekt_index::RepoMetadata;

use crate::json::reply::{RepoStatsJson, StatsJson};
use crate::last_input::{AutoFocus, LastInput};
use crate::repo_list::{BranchRow, RepoListInput, RepoRow};
use crate::results::{Fragment, Occurrence, ResultFile, ResultInput, ResultLine};
use crate::snippet::Snippet;

/// What /search produced: file results or a repository list (Go ApiSearchResult).
#[derive(Clone, Debug)]
pub(crate) enum ApiSearchResult {
    Result(ResultInput),
    Repos(RepoListInput),
}

/// /search?format=json (Go ApiSearchResult with its omitempty pointers).
#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct ApiSearchResultJson {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    result: Option<ResultInputJson>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    repos: Option<RepoListInputJson>,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ResultInputJson {
    last: LastInputJson,
    query_str: String,
    query: String,
    stats: StatsJson,
    duration: i64,
    file_matches: Option<Vec<ResultFileJson>>,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct LastInputJson {
    query: String,
    num: i64,
    ctx: i64,
    auto_focus: bool,
    debug: bool,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ResultFileJson {
    file_name: String,
    repo: String,
    #[serde(rename = "ResultID")]
    result_id: String,
    language: String,
    #[serde(rename = "DuplicateID")]
    duplicate_id: String,
    branches: Option<Vec<String>>,
    matches: Option<Vec<ResultLineJson>>,
    #[serde(rename = "URL")]
    url: String,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ResultLineJson {
    #[serde(rename = "URL")]
    url: String,
    file_name: String,
    line_num: u32,
    fragments: Option<Vec<FragmentJson>>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    after: Option<String>,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct FragmentJson {
    pre: String,
    #[serde(rename = "Match")]
    matched: String,
    post: String,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct RepoListInputJson {
    last: LastInputJson,
    stats: RepoStatsJson,
    repos: Option<Vec<RepoRowJson>>,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct RepoRowJson {
    name: String,
    #[serde(rename = "URL")]
    url: String,
    index_time: chrono::DateTime<chrono::FixedOffset>,
    branches: Option<Vec<BranchRowJson>>,
    files: usize,
    metadata: Option<BTreeMap<String, String>>,
    size: u64,
    memory_size: u64,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct BranchRowJson {
    name: String,
    version: String,
    #[serde(rename = "URL")]
    url: String,
}

impl From<&ApiSearchResult> for ApiSearchResultJson {
    fn from(result: &ApiSearchResult) -> ApiSearchResultJson {
        match result {
            ApiSearchResult::Result(input) => ApiSearchResultJson {
                result: Some(input.into()),
                repos: None,
            },
            ApiSearchResult::Repos(input) => ApiSearchResultJson {
                result: None,
                repos: Some(input.into()),
            },
        }
    }
}

impl From<&ResultInput> for ResultInputJson {
    fn from(input: &ResultInput) -> ResultInputJson {
        ResultInputJson {
            last: (&input.last).into(),
            query_str: input.query_str.0.clone(),
            query: input.query.clone(),
            stats: (&input.stats).into(),
            duration: input.duration.0,
            file_matches: (!input.file_matches.is_empty()).then(|| {
                input
                    .file_matches
                    .iter()
                    .map(ResultFileJson::from)
                    .collect()
            }),
        }
    }
}

impl From<&LastInput> for LastInputJson {
    fn from(last: &LastInput) -> LastInputJson {
        LastInputJson {
            query: last.query.0.clone(),
            num: last.num.0,
            ctx: last.ctx.0,
            auto_focus: last.auto_focus == AutoFocus::Focused,
            debug: last.debug == zoekt_index::DebugScore::Record,
        }
    }
}

impl From<&ResultFile> for ResultFileJson {
    fn from(file: &ResultFile) -> ResultFileJson {
        ResultFileJson {
            file_name: file.file_name.to_string(),
            repo: file.repo.as_str().to_owned(),
            result_id: file.result_id.0.clone(),
            language: file.language.clone(),
            duplicate_id: match &file.occurrence {
                Occurrence::First => String::new(),
                Occurrence::DuplicateOf(first) => first.0.clone(),
            },
            branches: (!file.branches.is_empty())
                .then(|| file.branches.iter().map(|b| b.0.clone()).collect()),
            matches: (!file.matches.is_empty())
                .then(|| file.matches.iter().map(ResultLineJson::from).collect()),
            url: file.url.0.clone(),
        }
    }
}

impl From<&ResultLine> for ResultLineJson {
    fn from(line: &ResultLine) -> ResultLineJson {
        let text = |snippet: &Snippet| String::from_utf8_lossy(snippet.as_bytes()).into_owned();
        let context = |snippet: &Snippet| (!snippet.as_bytes().is_empty()).then(|| text(snippet));
        ResultLineJson {
            url: line.url.0.clone(),
            file_name: line.file_name.to_string(),
            line_num: line.line_num.0,
            fragments: (!line.fragments.is_empty())
                .then(|| line.fragments.iter().map(FragmentJson::from).collect()),
            before: context(&line.before),
            after: context(&line.after),
        }
    }
}

impl From<&Fragment> for FragmentJson {
    fn from(fragment: &Fragment) -> FragmentJson {
        let text = |snippet: &Snippet| String::from_utf8_lossy(snippet.as_bytes()).into_owned();
        FragmentJson {
            pre: text(&fragment.pre),
            matched: text(&fragment.matched),
            post: text(&fragment.post),
        }
    }
}

impl From<&RepoListInput> for RepoListInputJson {
    fn from(input: &RepoListInput) -> RepoListInputJson {
        RepoListInputJson {
            last: (&input.last).into(),
            stats: (&input.stats).into(),
            repos: (!input.repos.is_empty())
                .then(|| input.repos.iter().map(RepoRowJson::from).collect()),
        }
    }
}

impl From<&RepoRow> for RepoRowJson {
    fn from(row: &RepoRow) -> RepoRowJson {
        RepoRowJson {
            name: row.name.as_str().to_owned(),
            url: row.url.0.clone(),
            index_time: *row.index_time.as_datetime(),
            branches: (!row.branches.is_empty())
                .then(|| row.branches.iter().map(BranchRowJson::from).collect()),
            files: row.files,
            metadata: match &row.metadata {
                RepoMetadata::Unset => None,
                RepoMetadata::Entries(entries) => Some(entries.clone()),
            },
            size: row.size,
            memory_size: row.memory_size,
        }
    }
}

impl From<&BranchRow> for BranchRowJson {
    fn from(branch: &BranchRow) -> BranchRowJson {
        BranchRowJson {
            name: branch.name.0.clone(),
            version: branch.version.0.clone(),
            url: branch.url.0.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use zoekt_index::{
        BranchName, CommitId, ContextLines, DebugScore, FileName, GoVec, LineNumber, NanoDuration,
        RepoName, RepoStats, RepoUrl, Stats, Timestamp,
    };

    use crate::last_input::{MaxResults, QueryText};
    use crate::repo_list::CommitUrl;
    use crate::results::{FileUrl, LineUrl, ResultId};

    fn snippet(text: &str) -> Snippet {
        Snippet::from(text.as_bytes())
    }

    fn last() -> LastInput {
        LastInput {
            query: QueryText::from("needle"),
            num: MaxResults(5),
            ctx: ContextLines(2),
            auto_focus: AutoFocus::Focused,
            debug: DebugScore::Skip,
        }
    }

    fn result_input(file_matches: Vec<ResultFile>) -> ResultInput {
        ResultInput {
            last: last(),
            query_str: QueryText::from("needle"),
            query: "substr:\"needle\"".to_owned(),
            stats: Stats::default(),
            duration: NanoDuration(0),
            file_matches: GoVec::from(file_matches),
        }
    }

    fn result_file(occurrence: Occurrence, matches: Vec<ResultLine>) -> ResultFile {
        ResultFile {
            file_name: FileName::from(b"a.go".to_vec()),
            repo: RepoName::try_from("r".to_owned()).unwrap(),
            result_id: ResultId("r:a.go".to_owned()),
            language: "Go".to_owned(),
            occurrence,
            branches: GoVec::default(),
            matches: GoVec::from(matches),
            url: FileUrl("print?f=a.go".to_owned()),
            score_debug: String::new(),
        }
    }

    fn to_json(result: &ApiSearchResult) -> serde_json::Value {
        serde_json::to_value(ApiSearchResultJson::from(result)).unwrap()
    }

    #[test]
    fn file_results_serialize_under_result_only() {
        let value = to_json(&ApiSearchResult::Result(result_input(Vec::new())));
        let object = value.as_object().unwrap();
        assert_eq!(object.keys().collect::<Vec<_>>(), ["result"]);
        assert_eq!(
            value["result"]["Last"],
            json!({
                "Query": "needle", "Num": 5, "Ctx": 2, "AutoFocus": true, "Debug": false
            })
        );
        assert_eq!(value["result"]["QueryStr"], json!("needle"));
        assert_eq!(value["result"]["Query"], json!("substr:\"needle\""));
        assert_eq!(value["result"]["Duration"], json!(0));
        assert_eq!(value["result"]["FileMatches"], json!(null));
        assert_eq!(value["result"]["Stats"]["MatchCount"], json!(0));
    }

    #[test]
    fn result_files_serialize_with_go_field_names() {
        let line = ResultLine {
            url: LineUrl("print?f=a.go#l3".to_owned()),
            file_name: FileName::from(b"a.go".to_vec()),
            line_num: LineNumber(3),
            fragments: GoVec::from(vec![Fragment {
                pre: snippet("x "),
                matched: snippet("needle"),
                post: snippet(" y"),
            }]),
            before: snippet("b\n"),
            after: Snippet::default(),
            score_debug: String::new(),
        };
        let first = result_file(Occurrence::First, vec![line]);
        let duplicate = result_file(
            Occurrence::DuplicateOf(ResultId("s:b.go".to_owned())),
            Vec::new(),
        );
        let value = to_json(&ApiSearchResult::Result(result_input(vec![
            first, duplicate,
        ])));
        assert_eq!(
            value["result"]["FileMatches"],
            json!([
                {
                    "FileName": "a.go",
                    "Repo": "r",
                    "ResultID": "r:a.go",
                    "Language": "Go",
                    "DuplicateID": "",
                    "Branches": null,
                    "Matches": [{
                        "URL": "print?f=a.go#l3",
                        "FileName": "a.go",
                        "LineNum": 3,
                        "Fragments": [{"Pre": "x ", "Match": "needle", "Post": " y"}],
                        "Before": "b\n"
                    }],
                    "URL": "print?f=a.go"
                },
                {
                    "FileName": "a.go",
                    "Repo": "r",
                    "ResultID": "r:a.go",
                    "Language": "Go",
                    "DuplicateID": "s:b.go",
                    "Branches": null,
                    "Matches": null,
                    "URL": "print?f=a.go"
                }
            ])
        );
    }

    #[test]
    fn line_without_fragments_serializes_null_fragments() {
        let line = ResultLine {
            url: LineUrl(String::new()),
            file_name: FileName::default(),
            line_num: LineNumber(1),
            fragments: GoVec::default(),
            before: Snippet::default(),
            after: snippet("after"),
            score_debug: String::new(),
        };
        let value = serde_json::to_value(ResultLineJson::from(&line)).unwrap();
        assert_eq!(
            value,
            json!({"URL": "", "FileName": "", "LineNum": 1, "Fragments": null, "After": "after"})
        );
    }

    #[test]
    fn invalid_utf8_snippets_serialize_lossily() {
        let fragment = Fragment {
            pre: Snippet::from(&b"\xff"[..]),
            matched: snippet("m"),
            post: Snippet::default(),
        };
        let value = serde_json::to_value(FragmentJson::from(&fragment)).unwrap();
        assert_eq!(value, json!({"Pre": "\u{FFFD}", "Match": "m", "Post": ""}));
    }

    #[test]
    fn repository_lists_serialize_under_repos_only() {
        let index_time = Timestamp::from(
            chrono::DateTime::parse_from_rfc3339("2024-05-06T07:08:09+02:00").unwrap(),
        );
        let row = RepoRow {
            name: RepoName::try_from("r".to_owned()).unwrap(),
            url: RepoUrl("https://r".to_owned()),
            index_time,
            branches: GoVec::from(vec![BranchRow {
                name: BranchName("main".to_owned()),
                version: CommitId("abc".to_owned()),
                url: CommitUrl("https://r/commit/abc".to_owned()),
            }]),
            files: 4,
            metadata: RepoMetadata::Entries(BTreeMap::from([("k".to_owned(), "v".to_owned())])),
            size: 100,
            memory_size: 200,
        };
        let input = RepoListInput {
            last: last(),
            stats: RepoStats {
                repos: 1,
                ..Default::default()
            },
            repos: GoVec::from(vec![row]),
        };
        let value = to_json(&ApiSearchResult::Repos(input));
        assert_eq!(
            value.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["repos"]
        );
        assert_eq!(value["repos"]["Stats"]["Repos"], json!(1));
        assert_eq!(
            value["repos"]["Repos"],
            json!([{
                "Name": "r",
                "URL": "https://r",
                "IndexTime": "2024-05-06T07:08:09+02:00",
                "Branches": [{"Name": "main", "Version": "abc", "URL": "https://r/commit/abc"}],
                "Files": 4,
                "Metadata": {"k": "v"},
                "Size": 100,
                "MemorySize": 200
            }])
        );
    }

    #[test]
    fn empty_repository_list_serializes_null_repos() {
        let input = RepoListInput {
            last: LastInput::default(),
            stats: RepoStats::default(),
            repos: GoVec::default(),
        };
        let value = to_json(&ApiSearchResult::Repos(input));
        assert_eq!(value["repos"]["Repos"], json!(null));
        assert_eq!(value["repos"]["Last"]["AutoFocus"], json!(false));
    }

    #[test]
    fn unset_metadata_and_no_branches_serialize_null() {
        let row = RepoRow {
            name: RepoName::try_from(String::from("repo")).unwrap(),
            url: RepoUrl::default(),
            index_time: Timestamp::default(),
            branches: GoVec::default(),
            files: 0,
            metadata: RepoMetadata::Unset,
            size: 0,
            memory_size: 0,
        };
        let value = serde_json::to_value(RepoRowJson::from(&row)).unwrap();
        assert_eq!(value["Branches"], json!(null));
        assert_eq!(value["Metadata"], json!(null));
        assert_eq!(value["IndexTime"], json!("0001-01-01T00:00:00Z"));
    }
}
