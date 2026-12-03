use zoekt_index::{
    Bm25FileLength, ContextLines, DebugScore, DocLimit, ListOptions, MatchLayout, MatchLimit,
    NanoDuration, ResultKind, SchedulingClass, Scoring, SearchOptions, WholeFile,
};
use zoekt_query::{Q, RepoId, RepoIds};

use crate::json::error::ApiError;
use crate::search_request::SearchRequest;

/// A decoded /api/search request (Go jsonSearchArgs).
#[derive(Debug, Default)]
pub(crate) struct SearchArgs {
    q: String,
    repo_ids: RepoScope,
    opts: SearchOptions,
}

/// The repositories a JSON search is restricted to (Go's optional RepoIDs).
#[derive(Debug, Default)]
pub(crate) enum RepoScope {
    #[default]
    AllRepos,
    Only(RepoIds),
}

/// A decoded /api/list request (Go jsonListArgs).
#[derive(Debug, Default)]
pub(crate) struct ListArgs {
    pub(crate) q: String,
    pub(crate) opts: ListOptions,
}

/// The /api/search request body.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SearchArgsJson {
    #[serde(rename = "Q")]
    pub q: String,
    #[serde(rename = "RepoIDs")]
    pub repo_ids: Option<Vec<u32>>,
    #[serde(rename = "Opts")]
    pub opts: Option<SearchOptionsJson>,
}

/// Go zoekt.SearchOptions on the wire.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SearchOptionsJson {
    pub estimate_doc_count: bool,
    pub whole: bool,
    pub shard_max_match_count: i64,
    pub total_max_match_count: i64,
    pub shard_repo_max_match_count: i64,
    pub max_wall_time: i64,
    pub flush_wall_time: i64,
    pub scheduling_class: i8,
    pub max_doc_display_count: i64,
    pub max_match_display_count: i64,
    pub num_context_lines: i64,
    pub chunk_matches: bool,
    #[serde(rename = "UseBM25Scoring")]
    pub use_bm25_scoring: bool,
    #[serde(rename = "BM25AverageFileLength")]
    pub bm25_average_file_length: f64,
    pub debug_score: bool,
}

/// The /api/list request body.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ListArgsJson {
    #[serde(rename = "Q")]
    pub q: String,
    #[serde(rename = "Opts")]
    pub opts: Option<ListOptionsJson>,
}

/// Go zoekt.ListOptions on the wire.
#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ListOptionsJson {
    #[serde(rename = "Field")]
    pub field: i64,
}

/// Go jsonSearch before searching: the query must be present and parse, and
/// RepoIDs, when given, restrict it to those repositories.
impl TryFrom<SearchArgs> for SearchRequest {
    type Error = ApiError;

    fn try_from(args: SearchArgs) -> Result<SearchRequest, ApiError> {
        if args.q.is_empty() {
            return Err(ApiError::MissingQuery);
        }
        let q: Q = args.q.parse()?;
        let q = match args.repo_ids {
            RepoScope::AllRepos => q,
            RepoScope::Only(ids) => Q::And(vec![q, Q::RepoIds(ids)]),
        };
        Ok(SearchRequest::new(q, args.opts))
    }
}

impl From<SearchArgsJson> for SearchArgs {
    fn from(json: SearchArgsJson) -> SearchArgs {
        SearchArgs {
            q: json.q,
            repo_ids: match json.repo_ids {
                None => RepoScope::AllRepos,
                Some(ids) => RepoScope::Only(ids.into_iter().map(RepoId::from).collect()),
            },
            opts: json.opts.map(SearchOptions::from).unwrap_or_default(),
        }
    }
}

impl From<ListArgsJson> for ListArgs {
    fn from(json: ListArgsJson) -> ListArgs {
        ListArgs {
            q: json.q,
            opts: json.opts.map(ListOptions::from).unwrap_or_default(),
        }
    }
}

impl From<SearchOptionsJson> for SearchOptions {
    fn from(json: SearchOptionsJson) -> SearchOptions {
        SearchOptions {
            estimate_doc_count: if json.estimate_doc_count {
                ResultKind::DocCountEstimate
            } else {
                ResultKind::Matches
            },
            whole: if json.whole {
                WholeFile::Include
            } else {
                WholeFile::Omit
            },
            shard_max_match_count: MatchLimit(json.shard_max_match_count),
            total_max_match_count: MatchLimit(json.total_max_match_count),
            shard_repo_max_match_count: MatchLimit(json.shard_repo_max_match_count),
            max_wall_time: NanoDuration(json.max_wall_time),
            flush_wall_time: NanoDuration(json.flush_wall_time),
            scheduling_class: SchedulingClass::from(json.scheduling_class),
            max_doc_display_count: DocLimit(json.max_doc_display_count),
            max_match_display_count: MatchLimit(json.max_match_display_count),
            num_context_lines: ContextLines(json.num_context_lines),
            match_layout: if json.chunk_matches {
                MatchLayout::Chunks
            } else {
                MatchLayout::Lines
            },
            scoring: if json.use_bm25_scoring {
                Scoring::Bm25
            } else {
                Scoring::Default
            },
            bm25_average_file_length: Bm25FileLength::from(json.bm25_average_file_length),
            debug_score: if json.debug_score {
                DebugScore::Record
            } else {
                DebugScore::Skip
            },
        }
    }
}

impl From<&SearchOptions> for SearchOptionsJson {
    fn from(opts: &SearchOptions) -> SearchOptionsJson {
        SearchOptionsJson {
            estimate_doc_count: opts.estimate_doc_count == ResultKind::DocCountEstimate,
            whole: opts.whole == WholeFile::Include,
            shard_max_match_count: opts.shard_max_match_count.0,
            total_max_match_count: opts.total_max_match_count.0,
            shard_repo_max_match_count: opts.shard_repo_max_match_count.0,
            max_wall_time: opts.max_wall_time.0,
            flush_wall_time: opts.flush_wall_time.0,
            scheduling_class: i8::from(opts.scheduling_class),
            max_doc_display_count: opts.max_doc_display_count.0,
            max_match_display_count: opts.max_match_display_count.0,
            num_context_lines: opts.num_context_lines.0,
            chunk_matches: opts.match_layout == MatchLayout::Chunks,
            use_bm25_scoring: opts.scoring == Scoring::Bm25,
            bm25_average_file_length: f64::from(opts.bm25_average_file_length),
            debug_score: opts.debug_score == DebugScore::Record,
        }
    }
}

impl From<ListOptionsJson> for ListOptions {
    fn from(json: ListOptionsJson) -> ListOptions {
        ListOptions::from(json.field)
    }
}
