use std::sync::Arc;
use std::time::Instant;

use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use zoekt_index::{
    DirectorySearcher, DocLimit, FileContent, FileMatch, ListOptions, MatchLimit, NanoDuration,
    QueryValues, SearchContext, SearchOptions, SearchResult, WholeFile,
};
use zoekt_query::{Const, Q};

use crate::api_result::{ApiSearchResult, ApiSearchResultJson};
use crate::go_json_reply::GoJson;
use crate::health::HealthError;
use crate::json::reply::SearchResultJson;
use crate::json::server::JsonServer;
use crate::last_input::{AutoFocus, LastInput, MaxResults, QueryText};
use crate::page_error::{AmbiguousFiles, PageError};
use crate::plain_error::PlainError;
use crate::print::PrintInput;
use crate::repo_list::RepoListInput;
use crate::request::{PrintFormat, PrintRequest, ResponseFormat, SearchParams, SearchTarget};
use crate::request_context::RequestContext;
use crate::results::ResultInput;
use crate::search_box::SearchBoxInput;
use crate::stats_cache::StatsCache;
use crate::templates::{
    AboutPage, PrintPage, RepoListPage, ResultsPage, RobotsPage, SearchBoxPage,
};

/// One index's web server: the HTML UI, the JSON API and the health checks
/// (Go `web.Server` as zoekt-simple configures it: HTML, RPC and Print on).
pub struct Server {
    searcher: Arc<DirectorySearcher>,
    started: Instant,
    stats: StatsCache,
}

impl Server {
    /// Uptime counts from here.
    pub fn new(searcher: Arc<DirectorySearcher>) -> Server {
        Server {
            searcher,
            started: Instant::now(),
            stats: StatsCache::default(),
        }
    }

    /// Go `web.NewMux`. Every route accepts any method, and a path no route
    /// claims shows the search box, as Go's "/" pattern does. Clones of the
    /// router share this server, its start time and its statistics cache.
    pub fn into_router(self) -> Router {
        let api = JsonServer::router(Arc::clone(&self.searcher));
        Router::new()
            .route("/robots.txt", any(Server::serve_robots))
            .route("/search", any(Server::serve_search))
            .route("/", any(Server::serve_search_box))
            .route("/about", any(Server::serve_about))
            .route("/print", any(Server::serve_print))
            .route("/healthz", any(Server::serve_healthz))
            .route("/readyz", any(Server::serve_readyz))
            .fallback(Server::serve_search_box)
            .with_state(Arc::new(self))
            .merge(api)
    }

    /// Searches for anything, bypassing the scheduler, and answers the result as JSON.
    async fn serve_healthz(server: State<Arc<Server>>) -> Response {
        let server = server.0;
        let request = RequestContext::new();
        match request.run(move |ctx| server.healthz(ctx)).await {
            Ok(result) => GoJson(SearchResultJson::from(&result)).into_response(),
            Err(err) => PlainError::from(err).into_response(),
        }
    }

    /// zoekt-simple's searcher loads its shards synchronously, so it is always ready.
    async fn serve_readyz() -> Response {
        StatusCode::OK.into_response()
    }

    async fn serve_search(server: State<Arc<Server>>, uri: Uri) -> Response {
        let server = server.0;
        let values = QueryValues::from(uri.query().unwrap_or_default());
        let params = match SearchParams::try_from(&values) {
            Ok(params) => params,
            Err(err) => return PlainError::from(err).into_response(),
        };
        let format = params.format;
        let target = params.target;
        let request = RequestContext::new();
        let result = match request.run(move |ctx| server.search(ctx, target)).await {
            Ok(result) => result,
            Err(err) => return PlainError::from(err).into_response(),
        };
        match (format, result) {
            (ResponseFormat::Json, result) => {
                GoJson(ApiSearchResultJson::from(&result)).into_response()
            }
            (ResponseFormat::Html, ApiSearchResult::Result(input)) => {
                ResultsPage { input }.into_response()
            }
            (ResponseFormat::Html, ApiSearchResult::Repos(input)) => {
                RepoListPage { input }.into_response()
            }
        }
    }

    async fn serve_print(server: State<Arc<Server>>, uri: Uri) -> Response {
        let server = server.0;
        let values = QueryValues::from(uri.query().unwrap_or_default());
        let print = PrintRequest::from(&values);
        let request = RequestContext::new();
        let found = request
            .run(move |ctx| server.print(ctx, &print).map(|file| (print, file)))
            .await;
        let (print, file) = match found {
            Ok(found) => found,
            Err(err) => return PlainError::from(err).into_response(),
        };
        match print.format {
            PrintFormat::Raw => {
                let content = match file.content {
                    FileContent::Whole(content) => content,
                    FileContent::Omitted => Vec::new(),
                };
                (
                    [
                        (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
                        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                    ],
                    content,
                )
                    .into_response()
            }
            PrintFormat::Html => PrintPage {
                input: PrintInput::new(&print, file),
            }
            .into_response(),
        }
    }

    async fn serve_search_box(server: State<Arc<Server>>, uri: Uri) -> Response {
        let server = server.0;
        let values = QueryValues::from(uri.query().unwrap_or_default());
        let last = LastInput {
            query: QueryText::from(values.get("q")),
            num: MaxResults::DEFAULT,
            auto_focus: AutoFocus::Focused,
            ..Default::default()
        };
        let request = RequestContext::new();
        match request.run(move |ctx| server.search_box(ctx, last)).await {
            Ok(input) => SearchBoxPage { input }.into_response(),
            Err(err) => PlainError::from(err).into_response(),
        }
    }

    async fn serve_about(server: State<Arc<Server>>) -> Response {
        let server = server.0;
        let request = RequestContext::new();
        match request
            .run(move |ctx| server.search_box(ctx, LastInput::default()))
            .await
        {
            Ok(input) => AboutPage { input }.into_response(),
            Err(err) => PlainError::from(err).into_response(),
        }
    }

    async fn serve_robots() -> Response {
        RobotsPage.into_response()
    }

    fn healthz(&self, ctx: &SearchContext) -> Result<SearchResult, HealthError> {
        let opts = SearchOptions {
            shard_max_match_count: MatchLimit(1),
            total_max_match_count: MatchLimit(1),
            max_doc_display_count: DocLimit(1),
            ..Default::default()
        };
        Ok(self
            .searcher
            .search(&ctx.with_health_check(), &Q::Const(Const::MatchAll), &opts)?)
    }

    /// Go serveSearchErr after parsing: list repositories, or search files.
    fn search(
        &self,
        ctx: &SearchContext,
        target: SearchTarget,
    ) -> Result<ApiSearchResult, PageError> {
        match target {
            SearchTarget::Repos(request) => {
                let list = self
                    .searcher
                    .list(ctx, &request.q, &ListOptions::default())?;
                Ok(ApiSearchResult::Repos(RepoListInput::new(request, list)?))
            }
            SearchTarget::Files(request) => {
                let result = request.search_request().run(ctx, &self.searcher)?;
                Ok(ApiSearchResult::Result(ResultInput::new(request, result)))
            }
        }
    }

    /// Go servePrintErr: the whole content of the one file the request names.
    fn print(&self, ctx: &SearchContext, request: &PrintRequest) -> Result<FileMatch, PageError> {
        let q = request.query()?;
        let opts = SearchOptions {
            whole: WholeFile::Include,
            ..Default::default()
        };
        let result = self.searcher.search(ctx, &q, &opts)?;
        let mut files = result.files.0;
        if files.len() != 1 {
            return Err(PageError::Ambiguous(AmbiguousFiles(
                files.into_iter().map(|file| file.file_name).collect(),
            )));
        }
        Ok(files.remove(0))
    }

    fn search_box(
        &self,
        ctx: &SearchContext,
        last: LastInput,
    ) -> Result<SearchBoxInput, PageError> {
        let stats = self.stats.fetch(ctx, &self.searcher)?;
        Ok(SearchBoxInput {
            last,
            stats,
            uptime: NanoDuration::from(self.started.elapsed()),
        })
    }
}
