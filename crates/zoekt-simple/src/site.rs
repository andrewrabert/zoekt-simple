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
