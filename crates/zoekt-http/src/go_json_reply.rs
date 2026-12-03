//! JSON responses written as Go's json.NewEncoder(w).Encode writes them.

use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;

/// A JSON response body encoded like Go's json.Encoder (HTML characters
/// escaped, Go float formatting, a trailing newline).
#[derive(Debug, Clone)]
pub(crate) struct GoJson<T>(pub(crate) T);

impl<T: Serialize> IntoResponse for GoJson<T> {
    fn into_response(self) -> Response {
        match zoekt_index::go_json::encode_line(&self.0) {
            Ok(body) => ([(header::CONTENT_TYPE, "application/json")], body).into_response(),
            Err(err) => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
        }
    }
}
