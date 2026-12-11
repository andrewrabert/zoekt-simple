use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use zoekt_index::SearchError;

use crate::error_chain::ErrorChain;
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
        (status, axum::Json(reply)).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zoekt_index::ContextError;

    async fn reply(err: ApiError) -> (StatusCode, serde_json::Value) {
        let response = err.into_response();
        let status = response.status();
        assert_eq!(
            response.headers()[axum::http::header::CONTENT_TYPE],
            "application/json"
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    #[tokio::test]
    async fn non_post_is_method_not_allowed() {
        assert_eq!(
            reply(ApiError::MethodNotAllowed).await,
            (
                StatusCode::METHOD_NOT_ALLOWED,
                serde_json::json!({"Error": "only POST is supported"})
            )
        );
    }

    #[tokio::test]
    async fn undecodable_body_is_bad_request() {
        let decode = serde_json::from_str::<serde_json::Value>("{").unwrap_err();
        let message = decode.to_string();
        assert_eq!(
            reply(ApiError::Decode(decode)).await,
            (
                StatusCode::BAD_REQUEST,
                serde_json::json!({ "Error": message })
            )
        );
    }

    #[tokio::test]
    async fn missing_query_is_bad_request() {
        assert_eq!(
            reply(ApiError::MissingQuery).await,
            (
                StatusCode::BAD_REQUEST,
                serde_json::json!({"Error": "missing query"})
            )
        );
    }

    #[tokio::test]
    async fn unparsable_query_is_bad_request() {
        let parse = "(".parse::<zoekt_query::Q>().unwrap_err();
        let message = parse.to_string();
        assert_eq!(
            reply(ApiError::from(parse)).await,
            (
                StatusCode::BAD_REQUEST,
                serde_json::json!({ "Error": message })
            )
        );
    }

    #[tokio::test]
    async fn overloaded_search_is_service_unavailable() {
        assert_eq!(
            reply(ApiError::from(SearchError::Overloaded)).await,
            (
                StatusCode::SERVICE_UNAVAILABLE,
                serde_json::json!({"Error": "search rejected because the server is overloaded"})
            )
        );
    }

    #[tokio::test]
    async fn other_search_failures_are_internal_errors() {
        assert_eq!(
            reply(ApiError::from(SearchError::Context(
                ContextError::DeadlineExceeded
            )))
            .await,
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                serde_json::json!({"Error": "deadline exceeded"})
            )
        );
    }
}
