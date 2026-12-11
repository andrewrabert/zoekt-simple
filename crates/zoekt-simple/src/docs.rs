use axum::body::Body;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};

/// The /docs/ page: Stoplight Elements rendering the OpenAPI description.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DocsPage;

/// The /docs/openapi.yaml description.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OpenApiSpec;

const DOCS_PAGE: &str = r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>zoekt-server API</title>
  <link rel="stylesheet" href="/static/stoplight-elements.min.css">
</head>
<body>
  <elements-api
    apiDescriptionUrl="/docs/openapi.yaml"
    router="hash"
    layout="sidebar"
    tryItCredentialsPolicy="same-origin"
  />
  <script src="/static/stoplight-elements.min.js"></script>
</body>
</html>"#;

const OPENAPI_SPEC: &[u8] = include_bytes!("../assets/openapi.yaml");

impl IntoResponse for DocsPage {
    fn into_response(self) -> Response {
        (
            [(CONTENT_TYPE, "text/html; charset=utf-8")],
            Body::from(DOCS_PAGE),
        )
            .into_response()
    }
}

impl IntoResponse for OpenApiSpec {
    fn into_response(self) -> Response {
        (
            [(CONTENT_TYPE, "text/yaml; charset=utf-8")],
            Body::from(OPENAPI_SPEC),
        )
            .into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn docs_page_points_stoplight_at_the_openapi_description() {
        let response = DocsPage.into_response();
        assert_eq!(response.headers()[CONTENT_TYPE], "text/html; charset=utf-8");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let page = std::str::from_utf8(&body).unwrap();
        assert_eq!(page, DOCS_PAGE);
        assert!(page.contains(r#"apiDescriptionUrl="/docs/openapi.yaml""#));
        assert!(page.contains(r#"<script src="/static/stoplight-elements.min.js"></script>"#));
    }

    #[tokio::test]
    async fn openapi_spec_is_served_as_yaml() {
        let response = OpenApiSpec.into_response();
        assert_eq!(response.headers()[CONTENT_TYPE], "text/yaml; charset=utf-8");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body.as_ref(), OPENAPI_SPEC);
        assert!(body.starts_with(b"openapi:"));
    }
}
