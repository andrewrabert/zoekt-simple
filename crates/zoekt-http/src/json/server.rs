use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use serde::de::DeserializeOwned;
use zoekt_index::{DirectorySearcher, RepoList, SearchContext, SearchResult};
use zoekt_query::Q;

use crate::go_json_reply::GoJson;
use crate::json::args::{ListArgs, ListArgsJson, SearchArgs, SearchArgsJson};
use crate::json::error::ApiError;
use crate::json::reply::{ListReply, RepoListJson, SearchReply, SearchResultJson};
use crate::plain_error::PlainError;
use crate::request_context::RequestContext;
use crate::search_request::SearchRequest;

/// The JSON API (Go internal/json JSONServer), mounted at `/api/` as Go's
/// `mux.Handle("/api/", http.StripPrefix("/api", JSONServer(...)))` mounts it.
pub(crate) struct JsonServer {
    searcher: Arc<DirectorySearcher>,
}

impl JsonServer {
    /// `/api/search` and `/api/list` accept any method (non-POST is a 405
    /// JSON error), any other path under `/api/` is Go's plain 404, and `/api`
    /// redirects to `/api/` as Go's ServeMux does for a subtree pattern.
    /// Request bodies are not size-limited, as in Go.
    pub(crate) fn router(searcher: Arc<DirectorySearcher>) -> Router {
        Router::new()
            .route("/api/search", any(JsonServer::serve_search))
            .route("/api/list", any(JsonServer::serve_list))
            .route("/api/", any(JsonServer::serve_not_found))
            .route("/api/{*rest}", any(JsonServer::serve_not_found))
            .route("/api", any(JsonServer::serve_subtree_redirect))
            .layer(DefaultBodyLimit::disable())
            .with_state(Arc::new(JsonServer { searcher }))
    }

    async fn serve_search(server: State<Arc<JsonServer>>, method: Method, body: Bytes) -> Response {
        let server = server.0;
        if method != Method::POST {
            return ApiError::MethodNotAllowed.into_response();
        }
        let args = match JsonServer::decode::<SearchArgsJson>(&body) {
            Ok(args) => SearchArgs::from(args),
            Err(err) => return err.into_response(),
        };
        let request = RequestContext::new();
        match request.run(move |ctx| server.search(ctx, args)).await {
            Ok(result) => GoJson(SearchReply {
                result: SearchResultJson::from(&result),
            })
            .into_response(),
            Err(err) => err.into_response(),
        }
    }

    async fn serve_list(server: State<Arc<JsonServer>>, method: Method, body: Bytes) -> Response {
        let server = server.0;
        if method != Method::POST {
            return ApiError::MethodNotAllowed.into_response();
        }
        let args = match JsonServer::decode::<ListArgsJson>(&body) {
            Ok(args) => ListArgs::from(args),
            Err(err) => return err.into_response(),
        };
        let request = RequestContext::new();
        match request.run(move |ctx| server.list(ctx, args)).await {
            Ok(list) => GoJson(ListReply {
                list: RepoListJson::from(&list),
            })
            .into_response(),
            Err(err) => err.into_response(),
        }
    }

    fn search(&self, ctx: &SearchContext, args: SearchArgs) -> Result<SearchResult, ApiError> {
        let request = SearchRequest::try_from(args)?;
        Ok(request.run(ctx, &self.searcher)?)
    }

    fn list(&self, ctx: &SearchContext, args: ListArgs) -> Result<RepoList, ApiError> {
        let q: Q = args.q.parse()?;
        Ok(self.searcher.list(ctx, &q, &args.opts)?)
    }

    /// Reads the first JSON value of the body, as Go's json.Decoder.Decode does;
    /// anything after it is ignored.
    fn decode<T: DeserializeOwned>(body: &[u8]) -> Result<T, ApiError> {
        zoekt_index::go_json::decode_first(body).map_err(ApiError::Decode)
    }

    /// Go http.NotFound.
    async fn serve_not_found() -> Response {
        PlainError::new(StatusCode::NOT_FOUND, "404 page not found".to_owned()).into_response()
    }

    /// Go ServeMux's redirect from a subtree root without its trailing slash,
    /// with http.Redirect's body for GET and HEAD.
    async fn serve_subtree_redirect(method: Method, uri: Uri) -> Response {
        let location = match uri.query() {
            Some(query) => format!("/api/?{query}"),
            None => "/api/".to_owned(),
        };
        if method != Method::GET && method != Method::HEAD {
            return (
                StatusCode::MOVED_PERMANENTLY,
                [(header::LOCATION, location)],
            )
                .into_response();
        }
        let mut href = String::with_capacity(location.len());
        for c in location.chars() {
            match c {
                '&' => href.push_str("&amp;"),
                '<' => href.push_str("&lt;"),
                '>' => href.push_str("&gt;"),
                '"' => href.push_str("&#34;"),
                '\'' => href.push_str("&#39;"),
                c => href.push(c),
            }
        }
        (
            StatusCode::MOVED_PERMANENTLY,
            [
                (header::LOCATION, location),
                (header::CONTENT_TYPE, "text/html; charset=utf-8".to_owned()),
            ],
            format!("<a href=\"{href}\">Moved Permanently</a>.\n\n"),
        )
            .into_response()
    }
}
