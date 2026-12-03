use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use zoekt_index::SearchError;

use crate::error_chain::ErrorChain;
use crate::go_json_reply::GoJson;
use crate::json::reply::ErrorReply;

/// Why a JSON API request failed; answered as `{"Error": ...}` (Go jsonError).
#[derive(Debug, thiserror::Error)]
pub(crate) enum ApiError {
    #[error("only POST is supported")]
    MethodNotAllowed,
    #[error(transparent)]
    Decode(serde_json::Error),
    #[error("missing query")]
    MissingQuery,
    #[error(transparent)]
    Parse(#[from] zoekt_query::ParseError),
    #[error(transparent)]
    Search(#[from] SearchError),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self {
            ApiError::MethodNotAllowed => StatusCode::METHOD_NOT_ALLOWED,
            ApiError::Decode(_) | ApiError::MissingQuery | ApiError::Parse(_) => {
                StatusCode::BAD_REQUEST
            }
            ApiError::Search(SearchError::Overloaded) => StatusCode::SERVICE_UNAVAILABLE,
            ApiError::Search(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let reply = ErrorReply {
            error: ErrorChain(&self).to_string(),
        };
        (status, GoJson(reply)).into_response()
    }
}
