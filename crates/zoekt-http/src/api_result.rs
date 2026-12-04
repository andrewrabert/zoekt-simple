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
            repo: file.repo.0.clone(),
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
            name: row.name.0.clone(),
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
