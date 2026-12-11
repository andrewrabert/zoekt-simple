use std::time::Duration;

use zoekt_index::{
    DirectorySearcher, DocLimit, MatchLimit, NanoDuration, ResultKind, SearchContext, SearchError,
    SearchOptions, SearchResult,
};
use zoekt_query::Q;

/// Go internal/json's default deadline for a search without a wall time.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(20);

/// A query with its options, run the way Go's JSON API and web UI run searches.
#[derive(Debug)]
pub(crate) struct SearchRequest {
    q: Q,
    opts: SearchOptions,
}

impl SearchRequest {
    pub(crate) fn new(q: Q, opts: SearchOptions) -> SearchRequest {
        SearchRequest { q, opts }
    }

    /// Bounds the search by 20 s when it sets no wall time, fills in the
    /// default match limits, then searches.
    pub(crate) fn run(
        mut self,
        ctx: &SearchContext,
        searcher: &DirectorySearcher,
    ) -> Result<SearchResult, SearchError> {
        let timeout;
        let ctx = if self.opts.max_wall_time == NanoDuration(0) {
            timeout = ctx.with_timeout(NanoDuration::from(DEFAULT_TIMEOUT));
            &timeout
        } else {
            ctx
        };
        let result = self
            .apply_default_limits(ctx, searcher)
            .and_then(|()| searcher.search(ctx, &self.q, &self.opts));
        if self.opts.max_wall_time == NanoDuration(0) {
            ctx.cancel();
        }
        result
    }

    /// Go CalculateDefaultSearchLimits: derives the match limits from the
    /// number of documents to display and an estimate of the files the query touches.
    fn apply_default_limits(
        &mut self,
        ctx: &SearchContext,
        searcher: &DirectorySearcher,
    ) -> Result<(), SearchError> {
        if self.opts.max_doc_display_count == DocLimit(0)
            || self.opts.shard_max_match_count != MatchLimit(0)
        {
            return Ok(());
        }
        let max_result_docs = self.opts.max_doc_display_count.0;
        let estimate = SearchOptions {
            estimate_doc_count: ResultKind::DocCountEstimate,
            ..Default::default()
        };
        let num_docs = i64::try_from(
            searcher
                .search(ctx, &self.q, &estimate)?
                .stats
                .shard_files_considered,
        )
        .unwrap_or(i64::MAX);
        if num_docs > 10_000 {
            // 10k docs, 50 max result docs -> max match = 250 + 250 / 10.
            self.opts.shard_max_match_count = MatchLimit(
                max_result_docs
                    .wrapping_mul(5)
                    .wrapping_add(max_result_docs.wrapping_mul(5) / (num_docs / 1000)),
            );
        } else {
            // Virtually no limits for a small corpus.
            let n = num_docs.wrapping_add(max_result_docs.wrapping_mul(100));
            self.opts.shard_max_match_count = MatchLimit(n);
            self.opts.total_max_match_count = MatchLimit(n);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zoekt_index::{ContextError, IndexDir};

    fn empty_index() -> (tempfile::TempDir, DirectorySearcher) {
        let dir = tempfile::tempdir().unwrap();
        let searcher = DirectorySearcher::new(IndexDir::from(dir.path().to_path_buf()));
        (dir, searcher)
    }

    fn needle() -> Q {
        "needle".parse().unwrap()
    }

    #[test]
    fn small_corpus_gets_virtually_unlimited_matches() {
        let (_dir, searcher) = empty_index();
        let mut request = SearchRequest::new(
            needle(),
            SearchOptions {
                max_doc_display_count: DocLimit(50),
                ..Default::default()
            },
        );
        request
            .apply_default_limits(&SearchContext::background(), &searcher)
            .unwrap();
        assert_eq!(request.opts.shard_max_match_count, MatchLimit(5_000));
        assert_eq!(request.opts.total_max_match_count, MatchLimit(5_000));
    }

    #[test]
    fn limits_are_left_alone_without_a_display_count() {
        let (_dir, searcher) = empty_index();
        let mut request = SearchRequest::new(needle(), SearchOptions::default());
        request
            .apply_default_limits(&SearchContext::background(), &searcher)
            .unwrap();
        assert_eq!(request.opts.shard_max_match_count, MatchLimit(0));
        assert_eq!(request.opts.total_max_match_count, MatchLimit(0));
    }

    #[test]
    fn explicit_shard_limit_is_kept() {
        let (_dir, searcher) = empty_index();
        let mut request = SearchRequest::new(
            needle(),
            SearchOptions {
                max_doc_display_count: DocLimit(50),
                shard_max_match_count: MatchLimit(7),
                ..Default::default()
            },
        );
        request
            .apply_default_limits(&SearchContext::background(), &searcher)
            .unwrap();
        assert_eq!(request.opts.shard_max_match_count, MatchLimit(7));
        assert_eq!(request.opts.total_max_match_count, MatchLimit(0));
    }

    #[test]
    fn search_over_an_empty_index_finds_nothing() {
        let (_dir, searcher) = empty_index();
        let result = SearchRequest::new(needle(), SearchOptions::default())
            .run(&SearchContext::background(), &searcher)
            .unwrap();
        assert!(result.files.is_empty());
    }

    #[test]
    fn search_without_wall_time_leaves_the_callers_context_running() {
        let (_dir, searcher) = empty_index();
        let ctx = SearchContext::background().with_cancel();
        SearchRequest::new(needle(), SearchOptions::default())
            .run(&ctx, &searcher)
            .unwrap();
        assert_eq!(ctx.check(), Ok(()));
    }

    #[test]
    fn search_in_a_canceled_context_fails() {
        let (_dir, searcher) = empty_index();
        let ctx = SearchContext::background().with_cancel();
        ctx.cancel();
        let err = SearchRequest::new(
            needle(),
            SearchOptions {
                max_wall_time: NanoDuration(1_000_000_000),
                ..Default::default()
            },
        )
        .run(&ctx, &searcher)
        .unwrap_err();
        assert!(
            matches!(err, SearchError::Context(ContextError::Canceled)),
            "{err:?}"
        );
    }
}
