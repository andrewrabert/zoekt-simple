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
