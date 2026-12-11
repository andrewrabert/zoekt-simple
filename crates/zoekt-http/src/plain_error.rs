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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page_error::PageError;

    async fn parts(response: Response) -> (StatusCode, Vec<(String, String)>, String) {
        let status = response.status();
        let headers = response
            .headers()
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_str().unwrap().to_owned()))
            .collect();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, headers, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn answers_plain_text_with_nosniff_and_trailing_newline() {
        let response =
            PlainError::new(StatusCode::NOT_FOUND, "404 page not found".to_owned()).into_response();
        let (status, headers, body) = parts(response).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(
            headers,
            vec![
                (
                    "content-type".to_owned(),
                    "text/plain; charset=utf-8".to_owned()
                ),
                ("x-content-type-options".to_owned(), "nosniff".to_owned()),
            ]
        );
        assert_eq!(body, "404 page not found\n");
    }

    #[tokio::test]
    async fn page_errors_answer_as_teapot() {
        let response = PlainError::from(PageError::NoQuery).into_response();
        let (status, _, body) = parts(response).await;
        assert_eq!(status, StatusCode::IM_A_TEAPOT);
        assert_eq!(body, "no query found\n");
    }

    #[tokio::test]
    async fn health_errors_answer_as_internal_error_with_cause() {
        let err = HealthError::from(zoekt_index::SearchError::Context(
            zoekt_index::ContextError::Canceled,
        ));
        let (status, _, body) = parts(PlainError::from(err).into_response()).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(body, "not ready: canceled\n");
    }
}
