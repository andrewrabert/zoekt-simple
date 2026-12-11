use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{CONTENT_TYPE, LOCATION};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use tower::ServiceExt;

use crate::assets::{StaticAsset, StaticListing};
use crate::clean_path::CleanPath;
use crate::config::IndexName;
use crate::docs::{DocsPage, OpenApiSpec};
use crate::index_page::{IndexPage, UnknownIndex};

/// The top-level route table (Go cmd/zoekt-server's ServeMux).
///
/// Each index is mounted under /index/<name>/; the default index is also
/// served at the root. Routing follows Go's ServeMux: non-canonical paths are
/// redirected to their cleaned form, subtree roots without their trailing
/// slash are redirected, and GET patterns also answer HEAD.
pub(crate) struct Site {
    default_index: IndexName,
    default_router: Router,
    indexes: BTreeMap<IndexName, Router>,
}

impl Site {
    pub(crate) fn new(
        default_index: IndexName,
        default_router: Router,
        indexes: BTreeMap<IndexName, Router>,
    ) -> Site {
        Site {
            default_index,
            default_router,
            indexes,
        }
    }

    pub(crate) fn into_router(self) -> Router {
        let site = Arc::new(self);
        Router::new().fallback(move |request: Request| {
            let site = Arc::clone(&site);
            async move { site.dispatch(request).await }
        })
    }

    async fn dispatch(&self, request: Request) -> Response {
        let method = request.method().clone();
        let path = request.uri().path().to_owned();
        let query = request.uri().query().map(str::to_owned);
        let with_query = |target: String| match &query {
            Some(query) => format!("{target}?{query}"),
            None => target,
        };
        let fetch = method == Method::GET || method == Method::HEAD;

        if method != Method::CONNECT {
            let clean = Self::clean_path(&path);
            if clean != path {
                return Self::redirect(&method, &with_query(clean));
            }
        }

        if path == "/index/" && fetch {
            let names: Vec<IndexName> = self.indexes.keys().cloned().collect();
            return IndexPage::new(&names, &self.default_index).into_response();
        }
        if let Some(rest) = path.strip_prefix("/index/") {
            match rest.split_once('/') {
                Some((name, tail)) if !name.is_empty() => {
                    return match self
                        .indexes
                        .iter()
                        .find(|(index, _)| index.as_str() == name)
                    {
                        Some((_, router)) => {
                            Self::forward(router, request, &with_query(format!("/{tail}"))).await
                        }
                        None => UnknownIndex::from(name.to_owned()).into_response(),
                    };
                }
                None if !rest.is_empty() => {
                    return Self::redirect(&method, &with_query(format!("{path}/")));
                }
                _ => {}
            }
        }
        if path == "/index" && fetch {
            return Self::redirect(&method, &with_query("/index/".to_owned()));
        }

        if fetch {
            if path == "/docs" {
                return Self::redirect(&method, &with_query("/docs/".to_owned()));
            }
            if path == "/docs/openapi.yaml" {
                return OpenApiSpec.into_response();
            }
            if path.starts_with("/docs/") {
                return DocsPage.into_response();
            }
        }

        if path == "/static" {
            return Self::redirect(&method, &with_query("/static/".to_owned()));
        }
        if let Some(rest) = path.strip_prefix("/static/") {
            return Self::serve_static(rest, &query);
        }

        if path == "/api" {
            return Self::redirect(&method, &with_query("/api/".to_owned()));
        }

        let target = with_query(path);
        Self::forward(&self.default_router, request, &target).await
    }

    /// Hands the request to a mounted router with its path rewritten (Go
    /// http.StripPrefix).
    async fn forward(router: &Router, mut request: Request, path_and_query: &str) -> Response {
        match path_and_query.parse::<Uri>() {
            Ok(uri) => *request.uri_mut() = uri,
            Err(_) => return StatusCode::BAD_REQUEST.into_response(),
        }
        match router.clone().oneshot(request).await {
            Ok(response) => response,
            Err(never) => match never {},
        }
    }

    /// Go http.FileServer over the embedded assets, mounted with
    /// StripPrefix("/static/").
    fn serve_static(rest: &str, query: &Option<String>) -> Response {
        let local_redirect = |target: String| {
            let target = match query {
                Some(query) => format!("{target}?{query}"),
                None => target,
            };
            let mut headers = HeaderMap::new();
            if let Ok(value) = HeaderValue::from_str(&target) {
                headers.insert(LOCATION, value);
            }
            (StatusCode::MOVED_PERMANENTLY, headers).into_response()
        };

        let url = format!("/{rest}");
        if url.ends_with("/index.html") {
            return local_redirect("./".to_owned());
        }
        let name: CleanPath = std::iter::once(url.as_str()).collect();
        if name.as_str() == "/" {
            return StaticListing.into_response();
        }
        match name.as_str().trim_start_matches('/').parse::<StaticAsset>() {
            Ok(_) if url.ends_with('/') => {
                let base: CleanPath = std::iter::once(url.as_str()).collect();
                local_redirect(format!("../{}", base.base()))
            }
            Ok(asset) => asset.into_response(),
            Err(unknown) => unknown.into_response(),
        }
    }

    /// Go's ServeMux cleanPath: a leading slash, path.Clean, and the trailing
    /// slash kept.
    fn clean_path(path: &str) -> String {
        if path.is_empty() {
            return "/".to_owned();
        }
        let rooted = if path.starts_with('/') {
            path.to_owned()
        } else {
            format!("/{path}")
        };
        let clean: CleanPath = std::iter::once(rooted.as_str()).collect();
        let mut clean = clean.as_str().to_owned();
        if rooted.ends_with('/') && clean != "/" {
            clean.push('/');
        }
        clean
    }

    /// Go http.Redirect with 301 Moved Permanently.
    fn redirect(method: &Method, location: &str) -> Response {
        let mut headers = HeaderMap::new();
        if let Ok(value) = HeaderValue::from_str(location) {
            headers.insert(LOCATION, value);
        }
        if method == Method::GET || method == Method::HEAD {
            headers.insert(
                CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            );
        }
        let body = if method == Method::GET {
            let escaped = location
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&#34;")
                .replace('\'', "&#39;");
            Body::from(format!("<a href=\"{escaped}\">Moved Permanently</a>.\n\n"))
        } else {
            Body::empty()
        };
        (StatusCode::MOVED_PERMANENTLY, headers, body).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    /// A site with indexes "oss" (the default) and "work", each echoing
    /// the requests it receives.
    fn site() -> Router {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.yaml");
        std::fs::write(
            &path,
            "default_index: oss\nindexes:\n  oss: {}\n  work: {}\n",
        )
        .unwrap();
        let config = Config::load(&path).unwrap();
        let echo = |label: &'static str| {
            Router::new().fallback(move |request: Request| async move {
                format!("{label} {} {}", request.method(), request.uri())
            })
        };
        let indexes: BTreeMap<IndexName, Router> = config
            .resolved_indexes()
            .into_keys()
            .map(|name| {
                let label = if name.as_str() == "oss" {
                    "oss"
                } else {
                    "work"
                };
                (name, echo(label))
            })
            .collect();
        Site::new(config.resolved_default_index(), echo("default"), indexes).into_router()
    }

    async fn send(method: Method, uri: &str) -> (StatusCode, HeaderMap, String) {
        let response = site()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, headers, String::from_utf8_lossy(&body).into_owned())
    }

    async fn redirect(method: Method, uri: &str) -> String {
        let (status, headers, _) = send(method, uri).await;
        assert_eq!(status, StatusCode::MOVED_PERMANENTLY, "{uri}");
        headers[LOCATION].to_str().unwrap().to_owned()
    }

    #[test]
    fn cleans_paths_like_go_serve_mux() {
        let cases = [
            ("", "/"),
            ("/", "/"),
            ("a/b", "/a/b"),
            ("/a//b", "/a/b"),
            ("/a/./b/", "/a/b/"),
            ("/a/../b", "/b"),
            ("/../x", "/x"),
            ("/a/..", "/"),
            ("/a/../", "/"),
            ("//", "/"),
        ];
        for (path, clean) in cases {
            assert_eq!(Site::clean_path(path), clean, "{path:?}");
        }
    }

    #[tokio::test]
    async fn the_default_index_is_served_at_the_root() {
        let (status, _, body) = send(Method::GET, "/search?q=needle").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, "default GET /search?q=needle");
        let (_, _, body) = send(Method::POST, "/api/reindex").await;
        assert_eq!(body, "default POST /api/reindex");
    }

    #[tokio::test]
    async fn indexes_are_mounted_under_their_name_with_the_prefix_stripped() {
        let (status, _, body) = send(Method::GET, "/index/work/api/file?repo=r&path=p").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, "work GET /api/file?repo=r&path=p");
        let (_, _, body) = send(Method::POST, "/index/oss/mcp").await;
        assert_eq!(body, "oss POST /mcp");
        let (_, _, body) = send(Method::GET, "/index/work/").await;
        assert_eq!(body, "work GET /");
    }

    #[tokio::test]
    async fn an_unknown_index_is_not_found() {
        let (status, headers, body) = send(Method::GET, "/index/nope/search").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(headers[CONTENT_TYPE], "text/plain; charset=utf-8");
        assert_eq!(body, "unknown index \"nope\"\n");
    }

    #[tokio::test]
    async fn an_index_root_without_its_slash_is_redirected() {
        assert_eq!(redirect(Method::GET, "/index/work").await, "/index/work/");
        assert_eq!(
            redirect(Method::POST, "/index/work?x=1").await,
            "/index/work/?x=1"
        );
        assert_eq!(redirect(Method::GET, "/index").await, "/index/");
    }

    #[tokio::test]
    async fn lists_the_indexes_at_slash_index() {
        let (status, headers, body) = send(Method::GET, "/index/").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[CONTENT_TYPE], "text/html; charset=utf-8");
        assert!(body.contains("<tr><td>oss (default)</td>"), "{body}");
        assert!(body.contains("<tr><td>work</td>"), "{body}");
    }

    #[tokio::test]
    async fn non_fetch_methods_on_slash_index_reach_the_default_index() {
        let (_, _, body) = send(Method::POST, "/index/").await;
        assert_eq!(body, "default POST /index/");
        let (_, _, body) = send(Method::POST, "/index").await;
        assert_eq!(body, "default POST /index");
    }

    #[tokio::test]
    async fn non_canonical_paths_redirect_to_their_clean_form() {
        assert_eq!(
            redirect(Method::GET, "/a/../search?q=x").await,
            "/search?q=x"
        );
        assert_eq!(
            redirect(Method::GET, "//index//work/").await,
            "/index/work/"
        );
        assert_eq!(
            redirect(Method::POST, "/./api/reindex").await,
            "/api/reindex"
        );
    }

    #[tokio::test]
    async fn get_redirects_carry_an_escaped_html_link() {
        let (status, headers, body) = send(Method::GET, "/x/../docs?a=1&b='2'").await;
        assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
        assert_eq!(headers[CONTENT_TYPE], "text/html; charset=utf-8");
        assert_eq!(
            body,
            "<a href=\"/docs?a=1&amp;b=&#39;2&#39;\">Moved Permanently</a>.\n\n"
        );
    }

    #[tokio::test]
    async fn other_redirects_have_no_body() {
        let (_, headers, body) = send(Method::HEAD, "/docs").await;
        assert_eq!(headers[CONTENT_TYPE], "text/html; charset=utf-8");
        assert_eq!(body, "");
        let (status, headers, body) = send(Method::POST, "/api").await;
        assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
        assert_eq!(headers[LOCATION], "/api/");
        assert!(headers.get(CONTENT_TYPE).is_none());
        assert_eq!(body, "");
    }

    #[tokio::test]
    async fn serves_the_api_docs() {
        assert_eq!(redirect(Method::GET, "/docs").await, "/docs/");
        let (status, headers, _) = send(Method::GET, "/docs/openapi.yaml").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[CONTENT_TYPE], "text/yaml; charset=utf-8");
        for path in ["/docs/", "/docs/anything"] {
            let (status, headers, body) = send(Method::GET, path).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(headers[CONTENT_TYPE], "text/html; charset=utf-8");
            assert!(body.contains("<elements-api"), "{path}");
        }
        let (_, _, body) = send(Method::POST, "/docs/").await;
        assert_eq!(body, "default POST /docs/");
    }

    #[tokio::test]
    async fn serves_embedded_static_assets() {
        assert_eq!(redirect(Method::GET, "/static").await, "/static/");
        let (status, headers, body) = send(Method::GET, "/static/").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[CONTENT_TYPE], "text/html; charset=utf-8");
        assert!(body.contains(r#"<a href="jquery.min.js">"#));
        let (status, headers, _) = send(Method::GET, "/static/jquery.min.js").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[CONTENT_TYPE], "text/javascript; charset=utf-8");
        let (status, _, body) = send(Method::POST, "/static/bootstrap.min.css").await;
        assert_eq!(status, StatusCode::OK);
        assert!(!body.is_empty());
    }

    #[tokio::test]
    async fn unknown_static_files_are_not_found() {
        let (status, _, body) = send(Method::GET, "/static/missing.js").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, "404 page not found\n");
    }

    #[tokio::test]
    async fn static_file_server_redirects_like_go() {
        assert_eq!(redirect(Method::GET, "/static/index.html").await, "./");
        assert_eq!(
            redirect(Method::GET, "/static/jquery.min.js/?v=2").await,
            "../jquery.min.js?v=2"
        );
    }
}
