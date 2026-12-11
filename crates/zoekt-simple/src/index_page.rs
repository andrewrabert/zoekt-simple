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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn names(yaml: &str) -> (Vec<IndexName>, IndexName) {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.yaml");
        std::fs::write(&path, yaml).unwrap();
        let config = Config::load(&path).unwrap();
        (
            config.resolved_indexes().into_keys().collect(),
            config.resolved_default_index(),
        )
    }

    #[test]
    fn lists_each_index_with_its_web_ui_and_mcp_endpoint() {
        let (names, default_index) =
            names("indexes:\n  oss: {}\n  work: {}\ndefault_index: work\n");
        let IndexPage(page) = IndexPage::new(&names, &default_index);
        assert!(page.starts_with("<!DOCTYPE html><html>"));
        assert!(page.contains(zoekt_http::HEAD_HTML));
        assert!(page.ends_with("</tbody></table></div></body></html>"));
        assert!(page.contains(concat!(
            "<tr><td>oss</td>",
            r#"<td><a href="/index/oss/">/index/oss/</a></td>"#,
            "<td><code>/index/oss/mcp</code></td></tr>",
            "<tr><td>work (default)</td>",
            r#"<td><a href="/index/work/">/index/work/</a></td>"#,
            "<td><code>/index/work/mcp</code></td></tr>",
        )));
    }

    #[test]
    fn escapes_index_names_as_go_html_escape_string() {
        let (names, default_index) =
            names("indexes:\n  \"a&b<c>'d\\\"\": {}\ndefault_index: other\n");
        let IndexPage(page) = IndexPage::new(&names, &default_index);
        let escaped = "a&amp;b&lt;c&gt;&#39;d&#34;";
        assert!(page.contains(&format!("<tr><td>{escaped}</td>")), "{page}");
        assert!(page.contains(&format!(r#"<a href="/index/{escaped}/">"#)));
        assert!(page.contains(&format!("<code>/index/{escaped}/mcp</code>")));
        assert!(!page.contains("(default)"));
    }

    #[test]
    fn the_legacy_config_has_one_default_index() {
        let (names, default_index) = names("");
        let IndexPage(page) = IndexPage::new(&names, &default_index);
        assert!(page.contains("<tr><td>default (default)</td>"));
        assert_eq!(page.matches("<tr><td>").count(), 1);
    }

    #[tokio::test]
    async fn serves_the_page_as_html() {
        let (names, default_index) = names("");
        let response = IndexPage::new(&names, &default_index).into_response();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[CONTENT_TYPE], "text/html; charset=utf-8");
    }

    #[tokio::test]
    async fn unknown_index_is_a_plain_text_not_found() {
        let response = UnknownIndex::from("nope".to_owned()).into_response();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            response.headers()[CONTENT_TYPE],
            "text/plain; charset=utf-8"
        );
        assert_eq!(response.headers()[X_CONTENT_TYPE_OPTIONS], "nosniff");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body.as_ref(), b"unknown index \"nope\"\n");
    }
}
