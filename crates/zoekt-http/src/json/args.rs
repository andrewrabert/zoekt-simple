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

#[cfg(test)]
mod tests {
    use super::*;

    fn search_args(json: &str) -> SearchArgs {
        SearchArgs::from(serde_json::from_str::<SearchArgsJson>(json).unwrap())
    }

    fn full_options() -> SearchOptionsJson {
        SearchOptionsJson {
            estimate_doc_count: true,
            whole: true,
            shard_max_match_count: 1,
            total_max_match_count: 2,
            shard_repo_max_match_count: 3,
            max_wall_time: 4,
            flush_wall_time: 5,
            scheduling_class: 1,
            max_doc_display_count: 6,
            max_match_display_count: 7,
            num_context_lines: 8,
            chunk_matches: true,
            use_bm25_scoring: true,
            bm25_average_file_length: 9.5,
            debug_score: true,
        }
    }

    #[test]
    fn empty_body_object_decodes_to_defaults() {
        let args = search_args("{}");
        assert_eq!(args.q, "");
        assert!(matches!(args.repo_ids, RepoScope::AllRepos));
        assert_eq!(
            format!("{:?}", args.opts),
            format!("{:?}", SearchOptions::default())
        );
    }

    #[test]
    fn decodes_go_field_names() {
        let args = search_args(
            r#"{"Q":"needle","RepoIDs":[3,1],"Opts":{"EstimateDocCount":true,"Whole":true,"ShardMaxMatchCount":1,"TotalMaxMatchCount":2,"ShardRepoMaxMatchCount":3,"MaxWallTime":4,"FlushWallTime":5,"SchedulingClass":1,"MaxDocDisplayCount":6,"MaxMatchDisplayCount":7,"NumContextLines":8,"ChunkMatches":true,"UseBM25Scoring":true,"BM25AverageFileLength":9.5,"DebugScore":true}}"#,
        );
        assert_eq!(args.q, "needle");
        let RepoScope::Only(ids) = &args.repo_ids else {
            panic!("expected repo ids, got {:?}", args.repo_ids);
        };
        assert_eq!(
            format!("{ids:?}"),
            format!(
                "{:?}",
                [3, 1].into_iter().map(RepoId::from).collect::<RepoIds>()
            )
        );
        assert_eq!(
            format!("{:?}", args.opts),
            format!("{:?}", SearchOptions::from(full_options()))
        );
    }

    #[test]
    fn null_repo_ids_search_all_repositories() {
        assert!(matches!(
            search_args(r#"{"Q":"x","RepoIDs":null}"#).repo_ids,
            RepoScope::AllRepos
        ));
    }

    #[test]
    fn empty_repo_ids_restrict_to_no_repositories() {
        assert!(matches!(
            search_args(r#"{"Q":"x","RepoIDs":[]}"#).repo_ids,
            RepoScope::Only(_)
        ));
    }

    #[test]
    fn unknown_fields_are_ignored() {
        assert_eq!(search_args(r#"{"Q":"x","Extra":1}"#).q, "x");
    }

    #[test]
    fn options_convert_to_search_options() {
        let opts = SearchOptions::from(full_options());
        assert_eq!(opts.estimate_doc_count, ResultKind::DocCountEstimate);
        assert_eq!(opts.whole, WholeFile::Include);
        assert_eq!(opts.shard_max_match_count, MatchLimit(1));
        assert_eq!(opts.total_max_match_count, MatchLimit(2));
        assert_eq!(opts.shard_repo_max_match_count, MatchLimit(3));
        assert_eq!(opts.max_wall_time, NanoDuration(4));
        assert_eq!(opts.flush_wall_time, NanoDuration(5));
        assert_eq!(opts.scheduling_class, SchedulingClass::Batch);
        assert_eq!(opts.max_doc_display_count, DocLimit(6));
        assert_eq!(opts.max_match_display_count, MatchLimit(7));
        assert_eq!(opts.num_context_lines, ContextLines(8));
        assert_eq!(opts.match_layout, MatchLayout::Chunks);
        assert_eq!(opts.scoring, Scoring::Bm25);
        assert_eq!(opts.bm25_average_file_length, Bm25FileLength::Average(9.5));
        assert_eq!(opts.debug_score, DebugScore::Record);
    }

    #[test]
    fn default_options_convert_to_default_search_options() {
        assert_eq!(
            format!("{:?}", SearchOptions::from(SearchOptionsJson::default())),
            format!("{:?}", SearchOptions::default())
        );
    }

    #[test]
    fn search_options_round_trip_through_json() {
        let json = SearchOptionsJson::from(&SearchOptions::from(full_options()));
        assert_eq!(
            serde_json::to_value(json).unwrap(),
            serde_json::to_value(full_options()).unwrap()
        );
    }

    #[test]
    fn search_options_serialize_with_go_field_names() {
        let value = serde_json::to_value(SearchOptionsJson::default()).unwrap();
        let mut keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "BM25AverageFileLength",
                "ChunkMatches",
                "DebugScore",
                "EstimateDocCount",
                "FlushWallTime",
                "MaxDocDisplayCount",
                "MaxMatchDisplayCount",
                "MaxWallTime",
                "NumContextLines",
                "SchedulingClass",
                "ShardMaxMatchCount",
                "ShardRepoMaxMatchCount",
                "TotalMaxMatchCount",
                "UseBM25Scoring",
                "Whole",
            ]
        );
    }

    #[test]
    fn missing_query_is_rejected() {
        let err = SearchRequest::try_from(search_args("{}")).unwrap_err();
        assert!(matches!(err, ApiError::MissingQuery), "{err:?}");
    }

    #[test]
    fn unparsable_query_is_rejected() {
        let err = SearchRequest::try_from(search_args(r#"{"Q":"\"abc"}"#)).unwrap_err();
        assert!(matches!(err, ApiError::Parse(_)), "{err:?}");
    }

    #[test]
    fn query_without_repo_ids_is_searched_as_is() {
        let args = search_args(r#"{"Q":"needle","Opts":{"MaxWallTime":7}}"#);
        let expected_opts = SearchOptions {
            max_wall_time: NanoDuration(7),
            ..Default::default()
        };
        let request = SearchRequest::try_from(args).unwrap();
        assert_eq!(
            format!("{request:?}"),
            format!(
                "{:?}",
                SearchRequest::new("needle".parse().unwrap(), expected_opts)
            )
        );
    }

    #[test]
    fn repo_ids_restrict_the_query_to_those_repositories() {
        let request =
            SearchRequest::try_from(search_args(r#"{"Q":"needle","RepoIDs":[4]}"#)).unwrap();
        let ids: RepoIds = [RepoId::from(4)].into_iter().collect();
        let expected = Q::And(vec!["needle".parse().unwrap(), Q::RepoIds(ids)]);
        assert_eq!(
            format!("{request:?}"),
            format!(
                "{:?}",
                SearchRequest::new(expected, SearchOptions::default())
            )
        );
    }

    #[test]
    fn list_args_decode_query_and_field() {
        let args = ListArgs::from(
            serde_json::from_str::<ListArgsJson>(r#"{"Q":"r:x","Opts":{"Field":2}}"#).unwrap(),
        );
        assert_eq!(args.q, "r:x");
        assert_eq!(args.opts.field(), Ok(zoekt_index::RepoListField::ReposMap));
    }

    #[test]
    fn list_args_without_options_list_full_entries() {
        let args = ListArgs::from(serde_json::from_str::<ListArgsJson>("{}").unwrap());
        assert_eq!(args.q, "");
        assert_eq!(args.opts.field(), Ok(zoekt_index::RepoListField::Repos));
    }
}
