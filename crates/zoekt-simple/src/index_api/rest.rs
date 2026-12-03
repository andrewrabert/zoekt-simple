use axum::body::Body;
use axum::http::StatusCode;
use axum::http::header::{CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::response::{IntoResponse, Response};
use zoekt_http::ErrorChain;

use crate::bare_repo::{BareRepoError, RepoFilePath};
use crate::indexer::queue::QueueFull;
use crate::repos_dir::RepoPath;
use crate::result_page::json::GoJson;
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
        let body: ReindexBody =
            zoekt_index::go_json::decode_first(body).map_err(|_| RestError::InvalidJson)?;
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
        go_json(status, &ErrorBody::from(&self))
    }
}

impl IntoResponse for TaskJson {
    fn into_response(self) -> Response {
        go_json(StatusCode::OK, &self)
    }
}

/// Go writeJSON: Content-Type application/json and json.Encoder output,
/// which is json.Marshal's followed by a newline.
fn go_json<T: serde::Serialize>(status: StatusCode, value: &T) -> Response {
    let body = format!("{}\n", GoJson(value));
    (status, [(CONTENT_TYPE, "application/json")], body).into_response()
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
