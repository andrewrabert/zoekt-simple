use axum::body::Body;
use axum::http::StatusCode;
use axum::http::header::{CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::response::{IntoResponse, Response};
use zoekt_http::ErrorChain;

use crate::bare_repo::{BareRepoError, RepoFilePath};
use crate::indexer::queue::QueueFull;
use crate::repos_dir::RepoPath;
use crate::tasks::{Task, TaskStatus};

/// The POST /api/reindex body.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default)]
struct ReindexBody {
    repo: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReindexRequest {
    pub(crate) repo: RepoPath,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileRequest {
    pub(crate) repo: RepoPath,
    pub(crate) path: RepoFilePath,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum RestError {
    #[error("invalid JSON body")]
    InvalidJson,
    #[error("missing 'repo' field")]
    MissingRepo,
    #[error(transparent)]
    QueueFull(#[from] QueueFull),
    #[error("task not found")]
    TaskNotFound,
    #[error("missing 'repo' and/or 'path' query params")]
    MissingFileParams,
    #[error(transparent)]
    File(#[from] BareRepoError),
}

#[derive(Debug, serde::Serialize)]
struct ErrorBody {
    error: String,
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct TaskJson {
    id: String,
    repo: String,
    status: TaskStatusJson,
    error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum TaskStatusJson {
    Pending,
    Running,
    Completed,
    Failed,
}

/// Go decodes the body with json.Decoder.Decode: only the first JSON value
/// is read and anything after it is ignored.
impl TryFrom<&[u8]> for ReindexRequest {
    type Error = RestError;

    fn try_from(body: &[u8]) -> Result<ReindexRequest, RestError> {
        let body: ReindexBody = serde_json::from_slice(body).map_err(|_| RestError::InvalidJson)?;
        if body.repo.is_empty() {
            return Err(RestError::MissingRepo);
        }
        Ok(ReindexRequest {
            repo: RepoPath::from(body.repo),
        })
    }
}

/// Go `r.URL.Query().Get("repo")` and `Get("path")`.
impl TryFrom<&axum::http::Uri> for FileRequest {
    type Error = RestError;

    fn try_from(uri: &axum::http::Uri) -> Result<FileRequest, RestError> {
        let values = zoekt_index::QueryValues::from(uri.query().unwrap_or(""));
        let (repo, path) = (values.get("repo"), values.get("path"));
        if repo.is_empty() || path.is_empty() {
            return Err(RestError::MissingFileParams);
        }
        Ok(FileRequest {
            repo: RepoPath::from(repo.to_owned()),
            path: RepoFilePath::from(path.to_owned()),
        })
    }
}

impl IntoResponse for RestError {
    fn into_response(self) -> Response {
        let status = match &self {
            RestError::InvalidJson | RestError::MissingRepo | RestError::MissingFileParams => {
                StatusCode::BAD_REQUEST
            }
            RestError::QueueFull(_) => StatusCode::SERVICE_UNAVAILABLE,
            RestError::TaskNotFound => StatusCode::NOT_FOUND,
            RestError::File(err) => {
                // Go http.Error(w, err.Error(), 404).
                return (
                    StatusCode::NOT_FOUND,
                    [
                        (CONTENT_TYPE, "text/plain; charset=utf-8"),
                        (X_CONTENT_TYPE_OPTIONS, "nosniff"),
                    ],
                    Body::from(format!("{}\n", ErrorChain(err))),
                )
                    .into_response();
            }
        };
        json(status, &ErrorBody::from(&self))
    }
}

impl IntoResponse for TaskJson {
    fn into_response(self) -> Response {
        json(StatusCode::OK, &self)
    }
}

/// A JSON response.
fn json<T: serde::Serialize>(status: StatusCode, value: &T) -> Response {
    (status, axum::Json(value)).into_response()
}

impl From<&RestError> for ErrorBody {
    fn from(err: &RestError) -> ErrorBody {
        ErrorBody {
            error: ErrorChain(err).to_string(),
        }
    }
}

impl From<&Task> for TaskJson {
    fn from(task: &Task) -> TaskJson {
        let error = match &task.status {
            TaskStatus::Failed(message) => Some(message.clone()),
            TaskStatus::Pending | TaskStatus::Running | TaskStatus::Completed => None,
        };
        TaskJson {
            id: task.id.as_str().to_owned(),
            repo: task.repo.as_str().to_owned(),
            status: TaskStatusJson::from(&task.status),
            error,
        }
    }
}

impl From<&TaskStatus> for TaskStatusJson {
    fn from(status: &TaskStatus) -> TaskStatusJson {
        match status {
            TaskStatus::Pending => TaskStatusJson::Pending,
            TaskStatus::Running => TaskStatusJson::Running,
            TaskStatus::Completed => TaskStatusJson::Completed,
            TaskStatus::Failed(_) => TaskStatusJson::Failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::TaskId;

    async fn body_of(response: Response) -> (StatusCode, Option<String>, String) {
        let status = response.status();
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .map(|value| value.to_str().unwrap().to_owned());
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            content_type,
            String::from_utf8(body.to_vec()).unwrap(),
        )
    }

    fn file_request(uri: &str) -> Result<FileRequest, RestError> {
        FileRequest::try_from(&uri.parse::<axum::http::Uri>().unwrap())
    }

    #[test]
    fn reindex_body_names_the_repository() {
        let request = ReindexRequest::try_from(&br#"{"repo":"github.com/o/r"}"#[..]).unwrap();
        assert_eq!(request.repo, RepoPath::from("github.com/o/r".to_owned()));
    }

    #[test]
    fn reindex_body_ignores_unknown_fields_and_whitespace() {
        let request =
            ReindexRequest::try_from(&b" {\"force\": true, \"repo\": \"h/o/r\"}\n"[..]).unwrap();
        assert_eq!(request.repo, RepoPath::from("h/o/r".to_owned()));
    }

    #[test]
    fn reindex_body_without_a_repo_is_rejected() {
        for body in [&br#"{}"#[..], br#"{"repo":""}"#, br#"{"Repo":"h/o/r"}"#] {
            let err = ReindexRequest::try_from(body).unwrap_err();
            assert!(matches!(err, RestError::MissingRepo), "{err:?}");
        }
    }

    #[test]
    fn malformed_reindex_bodies_are_invalid_json() {
        for body in [
            &b""[..],
            b"not json",
            br#"{"repo":5}"#,
            b"null",
            br#""h/o/r""#,
        ] {
            let err = ReindexRequest::try_from(body).unwrap_err();
            assert!(matches!(err, RestError::InvalidJson), "{body:?}: {err:?}");
        }
    }

    #[test]
    fn file_request_reads_decoded_query_values() {
        let request =
            file_request("/api/file?repo=github.com%2Fo%2Fr&path=docs/a+b%25.md").unwrap();
        assert_eq!(request.repo, RepoPath::from("github.com/o/r".to_owned()));
        assert_eq!(request.path, RepoFilePath::from("docs/a b%.md".to_owned()));
    }

    #[test]
    fn file_request_uses_the_first_value_of_each_parameter() {
        let request = file_request("/api/file?path=a&repo=r1&repo=r2&path=b").unwrap();
        assert_eq!(request.repo, RepoPath::from("r1".to_owned()));
        assert_eq!(request.path, RepoFilePath::from("a".to_owned()));
    }

    #[test]
    fn file_request_needs_both_repo_and_path() {
        for uri in [
            "/api/file",
            "/api/file?repo=r",
            "/api/file?path=p",
            "/api/file?repo=&path=p",
            "/api/file?repo=r&path=",
        ] {
            let err = file_request(uri).unwrap_err();
            assert!(
                matches!(err, RestError::MissingFileParams),
                "{uri}: {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn client_errors_are_json_bad_requests() {
        let cases = [
            (RestError::InvalidJson, r#"{"error":"invalid JSON body"}"#),
            (
                RestError::MissingRepo,
                r#"{"error":"missing 'repo' field"}"#,
            ),
            (
                RestError::MissingFileParams,
                r#"{"error":"missing 'repo' and/or 'path' query params"}"#,
            ),
        ];
        for (err, json) in cases {
            let (status, content_type, body) = body_of(err.into_response()).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(content_type.as_deref(), Some("application/json"));
            assert_eq!(body, json);
        }
    }

    #[tokio::test]
    async fn a_full_queue_is_service_unavailable() {
        let (status, _, body) = body_of(RestError::from(QueueFull).into_response()).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body, r#"{"error":"index queue full"}"#);
    }

    #[tokio::test]
    async fn an_unknown_task_is_not_found() {
        let (status, _, body) = body_of(RestError::TaskNotFound.into_response()).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, r#"{"error":"task not found"}"#);
    }

    #[tokio::test]
    async fn file_errors_are_plain_text_not_found() {
        let err = RestError::from(BareRepoError::FileNotFound(RepoFilePath::from(
            "a.go".to_owned(),
        )));
        let response = err.into_response();
        assert_eq!(response.headers()[X_CONTENT_TYPE_OPTIONS], "nosniff");
        let (status, content_type, body) = body_of(response).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(content_type.as_deref(), Some("text/plain; charset=utf-8"));
        assert_eq!(body, "file a.go not found\n");
    }

    #[tokio::test]
    async fn file_errors_include_their_causes() {
        let err = RestError::from(BareRepoError::Tree(Box::new(std::io::Error::other(
            "object missing",
        ))));
        let (_, _, body) = body_of(err.into_response()).await;
        assert_eq!(body, "read tree: object missing\n");
    }

    #[tokio::test]
    async fn a_pending_task_has_a_null_error() {
        let task = Task {
            id: TaskId::from("t-1".to_owned()),
            repo: RepoPath::from("h/o/r".to_owned()),
            status: TaskStatus::Pending,
        };
        let (status, content_type, body) = body_of(TaskJson::from(&task).into_response()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(content_type.as_deref(), Some("application/json"));
        assert_eq!(
            body,
            r#"{"id":"t-1","repo":"h/o/r","status":"pending","error":null}"#
        );
    }

    #[test]
    fn task_statuses_are_lowercase_and_failures_carry_their_message() {
        let json = |status: TaskStatus| {
            let task = Task {
                id: TaskId::from("t".to_owned()),
                repo: RepoPath::from("r".to_owned()),
                status,
            };
            serde_json::to_string(&TaskJson::from(&task)).unwrap()
        };
        assert_eq!(
            json(TaskStatus::Running),
            r#"{"id":"t","repo":"r","status":"running","error":null}"#
        );
        assert_eq!(
            json(TaskStatus::Completed),
            r#"{"id":"t","repo":"r","status":"completed","error":null}"#
        );
        assert_eq!(
            json(TaskStatus::Failed("clone failed".to_owned())),
            r#"{"id":"t","repo":"r","status":"failed","error":"clone failed"}"#
        );
    }
}
