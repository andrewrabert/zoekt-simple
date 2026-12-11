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
            Ok(result) => axum::Json(SearchResultJson::from(&result)).into_response(),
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
                axum::Json(ApiSearchResultJson::from(&result)).into_response()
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Method, Request};
    use tower::ServiceExt;
    use zoekt_index::IndexDir;

    struct Reply {
        status: StatusCode,
        content_type: Option<String>,
        body: Vec<u8>,
    }

    impl Reply {
        fn text(&self) -> &str {
            std::str::from_utf8(&self.body).unwrap()
        }

        fn json(&self) -> serde_json::Value {
            serde_json::from_slice(&self.body).unwrap()
        }
    }

    async fn send(method: Method, uri: &str) -> Reply {
        let dir = tempfile::tempdir().unwrap();
        let searcher = Arc::new(DirectorySearcher::new(IndexDir::from(
            dir.path().to_path_buf(),
        )));
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        let response = Server::new(searcher)
            .into_router()
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .map(|value| value.to_str().unwrap().to_owned());
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec();
        Reply {
            status,
            content_type,
            body,
        }
    }

    async fn get(uri: &str) -> Reply {
        send(Method::GET, uri).await
    }

    const HTML: Option<&str> = Some("text/html; charset=utf-8");
    const PLAIN: Option<&str> = Some("text/plain; charset=utf-8");

    #[tokio::test]
    async fn robots_disallow_search() {
        let reply = get("/robots.txt").await;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.content_type.as_deref(), PLAIN);
        assert_eq!(reply.text(), "\nuser-agent: *\ndisallow: /search\n");
    }

    #[tokio::test]
    async fn readyz_is_always_ready() {
        let reply = get("/readyz").await;
        assert_eq!(reply.status, StatusCode::OK);
        assert!(reply.body.is_empty());
    }

    #[tokio::test]
    async fn healthz_answers_a_search_result() {
        let reply = get("/healthz").await;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.content_type.as_deref(), Some("application/json"));
        assert_eq!(reply.json()["Files"], serde_json::json!(null));
    }

    #[tokio::test]
    async fn search_without_query_is_a_teapot() {
        let reply = get("/search").await;
        assert_eq!(reply.status, StatusCode::IM_A_TEAPOT);
        assert_eq!(reply.content_type.as_deref(), PLAIN);
        assert_eq!(reply.text(), "no query found\n");
    }

    #[tokio::test]
    async fn search_with_too_many_context_lines_is_a_teapot() {
        let reply = get("/search?q=needle&ctx=11").await;
        assert_eq!(reply.status, StatusCode::IM_A_TEAPOT);
        assert_eq!(
            reply.text(),
            "number of context lines must be between 0 and 10\n"
        );
    }

    #[tokio::test]
    async fn search_with_unknown_order_is_a_teapot() {
        let reply = get("/search?q=r:x&order=bogus").await;
        assert_eq!(reply.status, StatusCode::IM_A_TEAPOT);
        assert_eq!(
            reply.text(),
            "unknown sort key \"bogus\", allowed [rev]name, [rev]time or [rev]size\n"
        );
    }

    #[tokio::test]
    async fn file_search_renders_the_results_page() {
        let reply = get("/search?q=needle").await;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.content_type.as_deref(), HTML);
        assert!(reply.text().contains("needle"));
    }

    #[tokio::test]
    async fn file_search_in_json_answers_the_result() {
        let reply = get("/search?q=needle&num=3&format=json").await;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.content_type.as_deref(), Some("application/json"));
        let value = reply.json();
        assert!(value.get("repos").is_none());
        assert_eq!(
            value["result"]["Last"],
            serde_json::json!({"Query": "needle", "Num": 3, "Ctx": 0, "AutoFocus": true, "Debug": false})
        );
        assert_eq!(value["result"]["FileMatches"], serde_json::json!(null));
    }

    #[tokio::test]
    async fn repo_search_renders_the_repository_list() {
        let reply = get("/search?q=r:foo").await;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.content_type.as_deref(), HTML);
        assert!(reply.text().contains("Found 0 repositories"));
    }

    #[tokio::test]
    async fn repo_search_in_json_answers_the_repository_list() {
        let reply = get("/search?q=r:foo&format=json").await;
        let value = reply.json();
        assert!(value.get("result").is_none());
        assert_eq!(value["repos"]["Repos"], serde_json::json!(null));
        assert_eq!(value["repos"]["Last"]["Query"], serde_json::json!("r:foo"));
    }

    #[tokio::test]
    async fn search_accepts_any_method() {
        let reply = send(Method::POST, "/search?q=needle&format=json").await;
        assert_eq!(reply.status, StatusCode::OK);
    }

    #[tokio::test]
    async fn print_of_a_missing_file_is_ambiguous() {
        let reply = get("/print?f=a.go&r=repo").await;
        assert_eq!(reply.status, StatusCode::IM_A_TEAPOT);
        assert_eq!(reply.content_type.as_deref(), PLAIN);
        assert_eq!(reply.text(), "ambiguous result: []\n");
    }

    #[tokio::test]
    async fn front_page_shows_the_search_box_with_the_query() {
        let reply = get("/?q=hello").await;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.content_type.as_deref(), HTML);
        let text = reply.text();
        assert!(text.contains("<title>Zoekt, en gij zult spinazie eten</title>"));
        assert!(text.contains("hello"));
        assert!(text.contains("from 0 repositories."));
    }

    #[tokio::test]
    async fn unknown_paths_show_the_search_box() {
        let reply = get("/no/such/page").await;
        assert_eq!(reply.status, StatusCode::OK);
        assert!(
            reply
                .text()
                .contains("<title>Zoekt, en gij zult spinazie eten</title>")
        );
    }

    #[tokio::test]
    async fn about_page_renders() {
        let reply = get("/about").await;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.content_type.as_deref(), HTML);
    }

    #[tokio::test]
    async fn api_is_mounted_beside_the_pages() {
        let reply = get("/api/search").await;
        assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED);
    }

    #[test]
    fn print_finding_no_file_reports_ambiguity() {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::new(Arc::new(DirectorySearcher::new(IndexDir::from(
            dir.path().to_path_buf(),
        ))));
        let request = PrintRequest::from(&QueryValues::from("f=a&r=b"));
        let err = server
            .print(&SearchContext::background(), &request)
            .unwrap_err();
        assert!(matches!(&err, PageError::Ambiguous(AmbiguousFiles(files)) if files.is_empty()));
    }
}
