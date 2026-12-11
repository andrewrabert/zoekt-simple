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
            Ok(result) => axum::Json(SearchReply {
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
            Ok(list) => axum::Json(ListReply {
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

    /// Reads the body as one JSON value.
    fn decode<T: DeserializeOwned>(body: &[u8]) -> Result<T, ApiError> {
        serde_json::from_slice(body).map_err(ApiError::Decode)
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;
    use zoekt_index::IndexDir;

    struct Reply {
        status: StatusCode,
        content_type: Option<String>,
        location: Option<String>,
        body: Vec<u8>,
    }

    async fn send(method: Method, uri: &str, body: &str) -> Reply {
        let dir = tempfile::tempdir().unwrap();
        let searcher = Arc::new(DirectorySearcher::new(IndexDir::from(
            dir.path().to_path_buf(),
        )));
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::from(body.to_owned()))
            .unwrap();
        let response = JsonServer::router(searcher).oneshot(request).await.unwrap();
        let header = |name| {
            response
                .headers()
                .get(name)
                .map(|value: &axum::http::HeaderValue| value.to_str().unwrap().to_owned())
        };
        let content_type = header(header::CONTENT_TYPE);
        let location = header(header::LOCATION);
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec();
        Reply {
            status,
            content_type,
            location,
            body,
        }
    }

    fn json(reply: &Reply) -> serde_json::Value {
        serde_json::from_slice(&reply.body).unwrap()
    }

    #[tokio::test]
    async fn search_answers_the_result() {
        let reply = send(Method::POST, "/api/search", r#"{"Q":"needle"}"#).await;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.content_type.as_deref(), Some("application/json"));
        let value = json(&reply);
        assert_eq!(value["Result"]["Files"], serde_json::json!(null));
        assert_eq!(value["Result"]["MatchCount"], serde_json::json!(0));
    }

    #[tokio::test]
    async fn search_requires_post() {
        let reply = send(Method::GET, "/api/search", "").await;
        assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED);
        assert_eq!(
            json(&reply),
            serde_json::json!({"Error": "only POST is supported"})
        );
    }

    #[tokio::test]
    async fn search_with_undecodable_body_is_bad_request() {
        let reply = send(Method::POST, "/api/search", "not json").await;
        let expected = serde_json::from_slice::<SearchArgsJson>(b"not json")
            .unwrap_err()
            .to_string();
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
        assert_eq!(json(&reply), serde_json::json!({ "Error": expected }));
    }

    #[tokio::test]
    async fn search_with_trailing_data_is_bad_request() {
        let reply = send(Method::POST, "/api/search", r#"{"Q":"x"} {}"#).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn search_without_query_is_bad_request() {
        let reply = send(Method::POST, "/api/search", "{}").await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
        assert_eq!(json(&reply), serde_json::json!({"Error": "missing query"}));
    }

    #[tokio::test]
    async fn search_with_unparsable_query_is_bad_request() {
        let reply = send(Method::POST, "/api/search", r#"{"Q":"\"abc"}"#).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
        assert_eq!(
            json(&reply),
            serde_json::json!({"Error": "unterminated quoted string"})
        );
    }

    #[tokio::test]
    async fn list_answers_the_repository_list() {
        let reply = send(Method::POST, "/api/list", r#"{"Q":"r:x"}"#).await;
        assert_eq!(reply.status, StatusCode::OK);
        let value = json(&reply);
        assert_eq!(value["List"]["Stats"]["Repos"], serde_json::json!(0));
    }

    #[tokio::test]
    async fn list_requires_post() {
        let reply = send(Method::PUT, "/api/list", "{}").await;
        assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED);
    }

    #[tokio::test]
    async fn list_with_unparsable_query_is_bad_request() {
        let reply = send(Method::POST, "/api/list", r#"{"Q":"("}"#).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn other_api_paths_are_not_found() {
        for uri in ["/api/", "/api/other", "/api/search/more"] {
            let reply = send(Method::GET, uri, "").await;
            assert_eq!(reply.status, StatusCode::NOT_FOUND, "{uri}");
            assert_eq!(
                reply.content_type.as_deref(),
                Some("text/plain; charset=utf-8")
            );
            assert_eq!(reply.body, b"404 page not found\n");
        }
    }

    #[tokio::test]
    async fn api_root_without_slash_redirects_with_a_link_for_get() {
        let reply = send(Method::GET, "/api?a=1&b=2", "").await;
        assert_eq!(reply.status, StatusCode::MOVED_PERMANENTLY);
        assert_eq!(reply.location.as_deref(), Some("/api/?a=1&b=2"));
        assert_eq!(
            reply.content_type.as_deref(),
            Some("text/html; charset=utf-8")
        );
        assert_eq!(
            reply.body,
            b"<a href=\"/api/?a=1&amp;b=2\">Moved Permanently</a>.\n\n"
        );
    }

    #[tokio::test]
    async fn api_root_without_slash_redirects_without_body_for_post() {
        let reply = send(Method::POST, "/api", "").await;
        assert_eq!(reply.status, StatusCode::MOVED_PERMANENTLY);
        assert_eq!(reply.location.as_deref(), Some("/api/"));
        assert_eq!(reply.content_type, None);
        assert!(reply.body.is_empty());
    }
}
