use axum::body::Body;
use axum::http::StatusCode;
use axum::http::header::{CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::response::{IntoResponse, Response};

use crate::config::IndexName;

/// The /index/ landing page listing every index (Go buildIndexPage).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IndexPage(String);

/// A request under /index/<name>/ for a name that is not configured.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown index {0:?}")]
pub(crate) struct UnknownIndex(String);

impl IndexPage {
    pub(crate) fn new(names: &[IndexName], default_index: &IndexName) -> IndexPage {
        let mut page = String::new();
        page.push_str("<!DOCTYPE html><html>");
        page.push_str(zoekt_http::HEAD_HTML);
        page.push_str("<body>");
        page.push_str(r#"<nav class="navbar navbar-default"><div class="container-fluid">"#);
        page.push_str(
            r#"<div class="navbar-header"><a class="navbar-brand" href="/">Zoekt</a></div>"#,
        );
        page.push_str("</div></nav>");
        page.push_str(r#"<div class="container" style="margin-top:1em">"#);
        page.push_str("<h3>Indexes</h3>");
        page.push_str(r#"<table class="table table-hover table-condensed">"#);
        page.push_str(
            "<thead><tr><th>Name</th><th>Web UI</th><th>MCP Endpoint</th></tr></thead><tbody>",
        );
        for name in names {
            // Go html.EscapeString.
            let escaped = name
                .as_str()
                .replace('&', "&amp;")
                .replace('\'', "&#39;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&#34;");
            let prefix = format!("/index/{escaped}/");
            let mut label = escaped.clone();
            if name == default_index {
                label.push_str(" (default)");
            }
            page.push_str(&format!("<tr><td>{label}</td>"));
            page.push_str(&format!(r#"<td><a href="{prefix}">{prefix}</a></td>"#));
            page.push_str(&format!("<td><code>{prefix}mcp</code></td></tr>"));
        }
        page.push_str("</tbody></table></div></body></html>");
        IndexPage(page)
    }
}

impl IntoResponse for IndexPage {
    fn into_response(self) -> Response {
        (
            [(CONTENT_TYPE, "text/html; charset=utf-8")],
            Body::from(self.0),
        )
            .into_response()
    }
}

impl From<String> for UnknownIndex {
    fn from(name: String) -> UnknownIndex {
        UnknownIndex(name)
    }
}

/// Go http.Error with 404: plain text, nosniff, message plus newline.
impl IntoResponse for UnknownIndex {
    fn into_response(self) -> Response {
        (
            StatusCode::NOT_FOUND,
            [
                (CONTENT_TYPE, "text/plain; charset=utf-8"),
                (X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            Body::from(format!("{self}\n")),
        )
            .into_response()
    }
}
