use axum::body::Body;
use axum::http::StatusCode;
use axum::http::header::{ACCEPT_RANGES, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::response::{IntoResponse, Response};

/// A file embedded under /static/.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StaticAsset {
    BootstrapMinCss,
    BootstrapMinJs,
    JqueryMinJs,
    StoplightElementsMinCss,
    StoplightElementsMinJs,
}

/// The /static/ directory listing (Go http.FileServer's dirList).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StaticListing;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("page not found")]
pub(crate) struct UnknownAsset;

const CSS: &str = "text/css; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";

const LISTING: &str = "<!doctype html>
<meta name=\"viewport\" content=\"width=device-width\">
<pre>
<a href=\"bootstrap.min.css\">bootstrap.min.css</a>
<a href=\"bootstrap.min.js\">bootstrap.min.js</a>
<a href=\"jquery.min.js\">jquery.min.js</a>
<a href=\"stoplight-elements.min.css\">stoplight-elements.min.css</a>
<a href=\"stoplight-elements.min.js\">stoplight-elements.min.js</a>
</pre>
";

impl std::str::FromStr for StaticAsset {
    type Err = UnknownAsset;

    fn from_str(name: &str) -> Result<StaticAsset, UnknownAsset> {
        match name {
            "bootstrap.min.css" => Ok(StaticAsset::BootstrapMinCss),
            "bootstrap.min.js" => Ok(StaticAsset::BootstrapMinJs),
            "jquery.min.js" => Ok(StaticAsset::JqueryMinJs),
            "stoplight-elements.min.css" => Ok(StaticAsset::StoplightElementsMinCss),
            "stoplight-elements.min.js" => Ok(StaticAsset::StoplightElementsMinJs),
            _ => Err(UnknownAsset),
        }
    }
}

impl IntoResponse for StaticAsset {
    fn into_response(self) -> Response {
        let (content_type, bytes): (&str, &'static [u8]) = match self {
            StaticAsset::BootstrapMinCss => (
                CSS,
                include_bytes!("../assets/static/bootstrap.min.css").as_slice(),
            ),
            StaticAsset::BootstrapMinJs => (
                JS,
                include_bytes!("../assets/static/bootstrap.min.js").as_slice(),
            ),
            StaticAsset::JqueryMinJs => (
                JS,
                include_bytes!("../assets/static/jquery.min.js").as_slice(),
            ),
            StaticAsset::StoplightElementsMinCss => (
                CSS,
                include_bytes!("../assets/static/stoplight-elements.min.css").as_slice(),
            ),
            StaticAsset::StoplightElementsMinJs => (
                JS,
                include_bytes!("../assets/static/stoplight-elements.min.js").as_slice(),
            ),
        };
        (
            [(CONTENT_TYPE, content_type), (ACCEPT_RANGES, "bytes")],
            Body::from(bytes),
        )
            .into_response()
    }
}

impl IntoResponse for StaticListing {
    fn into_response(self) -> Response {
        (
            [(CONTENT_TYPE, "text/html; charset=utf-8")],
            Body::from(LISTING),
        )
            .into_response()
    }
}

/// Go http.FileServer's "404 page not found" for a missing file.
impl IntoResponse for UnknownAsset {
    fn into_response(self) -> Response {
        (
            StatusCode::NOT_FOUND,
            [
                (CONTENT_TYPE, "text/plain; charset=utf-8"),
                (X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            Body::from("404 page not found\n"),
        )
            .into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_embedded_asset_name() {
        let cases = [
            ("bootstrap.min.css", StaticAsset::BootstrapMinCss),
            ("bootstrap.min.js", StaticAsset::BootstrapMinJs),
            ("jquery.min.js", StaticAsset::JqueryMinJs),
            (
                "stoplight-elements.min.css",
                StaticAsset::StoplightElementsMinCss,
            ),
            (
                "stoplight-elements.min.js",
                StaticAsset::StoplightElementsMinJs,
            ),
        ];
        for (name, asset) in cases {
            assert_eq!(name.parse::<StaticAsset>(), Ok(asset), "{name}");
        }
    }

    #[test]
    fn rejects_unknown_or_differently_cased_asset_names() {
        for name in [
            "",
            "index.html",
            "Bootstrap.min.css",
            "/jquery.min.js",
            "jquery.min.js/",
        ] {
            assert_eq!(name.parse::<StaticAsset>(), Err(UnknownAsset), "{name:?}");
        }
    }

    #[tokio::test]
    async fn serves_stylesheets_as_css_with_byte_ranges() {
        let response = StaticAsset::BootstrapMinCss.into_response();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[CONTENT_TYPE], "text/css; charset=utf-8");
        assert_eq!(response.headers()[ACCEPT_RANGES], "bytes");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(
            body.as_ref(),
            include_bytes!("../assets/static/bootstrap.min.css").as_slice()
        );
    }

    #[tokio::test]
    async fn serves_scripts_as_javascript() {
        let response = StaticAsset::StoplightElementsMinJs.into_response();
        assert_eq!(
            response.headers()[CONTENT_TYPE],
            "text/javascript; charset=utf-8"
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(
            body.as_ref(),
            include_bytes!("../assets/static/stoplight-elements.min.js").as_slice()
        );
    }

    #[tokio::test]
    async fn lists_every_asset_in_the_directory_listing() {
        let response = StaticListing.into_response();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[CONTENT_TYPE], "text/html; charset=utf-8");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body.as_ref(), LISTING.as_bytes());
        for name in [
            "bootstrap.min.css",
            "bootstrap.min.js",
            "jquery.min.js",
            "stoplight-elements.min.css",
            "stoplight-elements.min.js",
        ] {
            assert!(
                LISTING.contains(&format!("<a href=\"{name}\">{name}</a>")),
                "{name}"
            );
        }
    }

    #[tokio::test]
    async fn unknown_asset_is_go_plain_text_not_found() {
        let response = UnknownAsset.into_response();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            response.headers()[CONTENT_TYPE],
            "text/plain; charset=utf-8"
        );
        assert_eq!(response.headers()[X_CONTENT_TYPE_OPTIONS], "nosniff");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body.as_ref(), b"404 page not found\n");
    }
}
