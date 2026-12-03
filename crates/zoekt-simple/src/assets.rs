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
