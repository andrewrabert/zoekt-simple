use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::header::{CONTENT_TYPE, LOCATION, X_CONTENT_TYPE_OPTIONS};
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};

use crate::bare_repo::BareRepo;
use crate::indexer::queue::{QueueSender, Request};
use crate::instructions::McpInstructions;
use crate::repos_dir::ReposDir;
use crate::tasks::{TaskId, TaskLookup, TaskTracker};

pub(crate) mod cache_hints;
pub(crate) mod mcp;
pub(crate) mod rest;
pub(crate) mod search_tool;

use rest::{FileRequest, ReindexRequest, RestError, TaskJson};

/// One index's MCP server and REST API (Go internal/server Server + app).
#[derive(Clone)]
pub(crate) struct IndexApi {
    mcp: mcp::ZoektMcp,
    repos_dir: ReposDir,
    tasks: TaskTracker,
    queue: ReindexQueue,
}

/// Only the default index's API can queue reindex requests; the others have
/// Go's nil *Queue.
#[derive(Debug, Clone)]
pub(crate) enum ReindexQueue {
    Attached(QueueSender),
    Detached,
}

impl IndexApi {
    pub(crate) fn new(
        searcher: Arc<zoekt_index::DirectorySearcher>,
        repos_dir: ReposDir,
        instructions: &McpInstructions,
        queue: ReindexQueue,
    ) -> IndexApi {
        IndexApi {
            mcp: mcp::ZoektMcp::new(searcher, repos_dir.clone(), instructions),
            repos_dir,
            tasks: TaskTracker::default(),
            queue,
        }
    }

    pub(crate) fn tasks(&self) -> &TaskTracker {
        &self.tasks
    }

    /// Go RegisterHandlers plus the web UI at "/": /mcp and /mcp/ for MCP,
    /// POST /api/reindex, GET /api/reindex/{taskID} and GET /api/file. Any
    /// other method on those paths falls through to the web UI, as Go's
    /// ServeMux falls through to its "/" pattern.
    pub(crate) fn router(&self, web: Router) -> Router {
        Router::new()
            .nest_service(
                "/mcp",
                tower::ServiceBuilder::new()
                    .layer(axum::middleware::from_fn(cache_hints::go_cache_hints))
                    .service(self.mcp.service()),
            )
            .route(
                "/api/reindex",
                post(Self::post_reindex).fallback_service(web.clone()),
            )
            .route(
                "/api/reindex/{task_id}",
                get(Self::get_reindex).fallback_service(web.clone()),
            )
            .route(
                "/api/file",
                get(Self::get_file).fallback_service(web.clone()),
            )
            .fallback_service(web)
            .with_state(self.clone())
    }

    async fn post_reindex(api: State<IndexApi>, body: Bytes) -> Response {
        let request = match ReindexRequest::try_from(body.as_ref()) {
            Ok(request) => request,
            Err(err) => return err.into_response(),
        };
        let dir = api.repos_dir.bare_dir(&request.repo);
        let task = api.tasks.create(request.repo.clone());
        let ReindexQueue::Attached(queue) = &api.queue else {
            // Go calls PushHigh on a nil *Queue, which panics; net/http then
            // aborts the connection without a response.
            panic!(
                "reindex request for {} on an index without a queue",
                request.repo
            );
        };
        let pushed = queue.push_high(Request::Reindex {
            repo: request.repo.clone(),
            dir,
            task: task.clone(),
        });
        if let Err(full) = pushed {
            return RestError::from(full).into_response();
        }
        tracing::info!(repo = %request.repo, task_id = %task, "POST /api/reindex: accepted");
        // Go http.Redirect for a POST: 303 with only a Location header.
        (
            StatusCode::SEE_OTHER,
            [(LOCATION, format!("/api/reindex/{task}"))],
        )
            .into_response()
    }

    async fn get_reindex(api: State<IndexApi>, task_id: Path<String>) -> Response {
        match api.tasks.get(&TaskId::from(task_id.0)) {
            TaskLookup::Found(task) => TaskJson::from(&task).into_response(),
            TaskLookup::Unknown => RestError::TaskNotFound.into_response(),
        }
    }

    async fn get_file(api: State<IndexApi>, uri: Uri) -> Response {
        let request = match FileRequest::try_from(&uri) {
            Ok(request) => request,
            Err(err) => return err.into_response(),
        };
        let repo = BareRepo::at(api.repos_dir.bare_dir(&request.repo));
        let read = tokio::task::spawn_blocking(move || repo.head_file(&request.path)).await;
        let content = match read {
            Ok(Ok(content)) => content,
            Ok(Err(err)) => return RestError::from(err).into_response(),
            Err(join) => std::panic::resume_unwind(join.into_panic()),
        };
        (
            StatusCode::OK,
            [
                (CONTENT_TYPE, "text/plain; charset=utf-8"),
                (X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            content.as_bytes().to_vec(),
        )
            .into_response()
    }
}
