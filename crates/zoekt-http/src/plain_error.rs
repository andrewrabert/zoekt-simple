use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::error_chain::ErrorChain;
use crate::health::HealthError;
use crate::page_error::PageError;

/// A Go `http.Error` response: plain text, `nosniff`, the message and a newline.
#[derive(Debug)]
pub(crate) struct PlainError {
    status: StatusCode,
    message: String,
}

impl PlainError {
    pub(crate) fn new(status: StatusCode, message: String) -> PlainError {
        PlainError { status, message }
    }
}

impl IntoResponse for PlainError {
    fn into_response(self) -> Response {
        (
            self.status,
            [
                (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            format!("{}\n", self.message),
        )
            .into_response()
    }
}

/// The HTML handlers report every failure as 418 (Go `http.StatusTeapot`).
impl From<PageError> for PlainError {
    fn from(err: PageError) -> PlainError {
        PlainError::new(StatusCode::IM_A_TEAPOT, ErrorChain(&err).to_string())
    }
}

impl From<HealthError> for PlainError {
    fn from(err: HealthError) -> PlainError {
        PlainError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            ErrorChain(&err).to_string(),
        )
    }
}
