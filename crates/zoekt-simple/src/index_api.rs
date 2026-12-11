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

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::extract::Request as HttpRequest;
    use tower::ServiceExt as _;

    use super::*;
    use crate::clean_path::CleanPath;
    use crate::indexer::queue::{Dequeued, QueueReceiver};
    use crate::repos_dir::RepoPath;

    /// An index API over an empty index whose web UI echoes the request.
    fn api(repos: &std::path::Path, queue: ReindexQueue) -> (IndexApi, Router) {
        let searcher = Arc::new(zoekt_index::DirectorySearcher::new(
            zoekt_index::IndexDir::from(repos.join("index")),
        ));
        let repos_dir =
            ReposDir::from(std::iter::once(repos.to_str().unwrap()).collect::<CleanPath>());
        let api = IndexApi::new(searcher, repos_dir, &McpInstructions::Base, queue);
        let web = Router::new().fallback(|request: HttpRequest| async move {
            format!("web {} {}", request.method(), request.uri())
        });
        let router = api.router(web);
        (api, router)
    }

    fn attached(repos: &std::path::Path) -> (IndexApi, Router, QueueReceiver) {
        let (sender, receiver) = QueueSender::channel();
        let (api, router) = api(repos, ReindexQueue::Attached(sender));
        (api, router, receiver)
    }

    async fn send(
        router: &Router,
        method: &str,
        uri: &str,
        body: &'static str,
    ) -> (StatusCode, axum::http::HeaderMap, String) {
        let response = router
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method(method)
                    .uri(uri)
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, headers, String::from_utf8_lossy(&body).into_owned())
    }

    #[tokio::test]
    async fn accepted_reindex_redirects_to_a_pending_task() {
        let temp = tempfile::tempdir().unwrap();
        let (api, router, mut requests) = attached(temp.path());
        let (status, headers, body) = send(
            &router,
            "POST",
            "/api/reindex",
            r#"{"repo":"github.com/o/r"}"#,
        )
        .await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(body, "");
        let location = headers[LOCATION].to_str().unwrap().to_owned();
        let task_id = location.strip_prefix("/api/reindex/").unwrap().to_owned();

        let task = TaskId::from(task_id.clone());
        assert!(matches!(api.tasks().get(&task), TaskLookup::Found(_)));
        let shutdown = tokio_util::sync::CancellationToken::new();
        assert_eq!(
            requests.next(&shutdown).await,
            Dequeued::Request(Request::Reindex {
                repo: RepoPath::from("github.com/o/r".to_owned()),
                dir: zoekt_git::GitDir::from(temp.path().join("github.com/o/r.git")),
                task,
            })
        );

        let (status, headers, body) = send(&router, "GET", &location, "").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[CONTENT_TYPE], "application/json");
        assert_eq!(
            body,
            format!(
                r#"{{"id":"{task_id}","repo":"github.com/o/r","status":"pending","error":null}}"#
            )
        );
    }

    #[tokio::test]
    async fn reindex_reports_task_progress() {
        let temp = tempfile::tempdir().unwrap();
        let (api, router, _requests) = attached(temp.path());
        let (_, headers, _) = send(&router, "POST", "/api/reindex", r#"{"repo":"h/o/r"}"#).await;
        let location = headers[LOCATION].to_str().unwrap().to_owned();
        let task = TaskId::from(location.trim_start_matches("/api/reindex/").to_owned());
        api.tasks().update(
            &task,
            crate::tasks::TaskStatus::Failed("clone failed".to_owned()),
        );
        let (_, _, body) = send(&router, "GET", &location, "").await;
        assert!(
            body.ends_with(r#""status":"failed","error":"clone failed"}"#),
            "{body}"
        );
    }

    #[tokio::test]
    async fn invalid_reindex_bodies_are_bad_requests() {
        let temp = tempfile::tempdir().unwrap();
        let (_api, router, _requests) = attached(temp.path());
        let (status, _, body) = send(&router, "POST", "/api/reindex", "{").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, r#"{"error":"invalid JSON body"}"#);
        let (status, _, body) = send(&router, "POST", "/api/reindex", "{}").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, r#"{"error":"missing 'repo' field"}"#);
    }

    #[tokio::test]
    async fn a_full_queue_rejects_reindex_requests() {
        let temp = tempfile::tempdir().unwrap();
        let (sender, _receiver) = QueueSender::channel();
        while sender
            .push_high(Request::Refresh(zoekt_git::GitDir::from(
                temp.path().to_path_buf(),
            )))
            .is_ok()
        {}
        let (_api, router) = api(temp.path(), ReindexQueue::Attached(sender));
        let (status, _, body) = send(&router, "POST", "/api/reindex", r#"{"repo":"h/o/r"}"#).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body, r#"{"error":"index queue full"}"#);
    }

    #[tokio::test]
    async fn an_unknown_task_is_not_found() {
        let temp = tempfile::tempdir().unwrap();
        let (_api, router, _requests) = attached(temp.path());
        let (status, _, body) = send(&router, "GET", "/api/reindex/nope", "").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, r#"{"error":"task not found"}"#);
    }

    #[tokio::test]
    async fn other_methods_and_paths_fall_through_to_the_web_ui() {
        let temp = tempfile::tempdir().unwrap();
        let (_api, router) = api(temp.path(), ReindexQueue::Detached);
        let cases = [
            ("GET", "/api/reindex", "web GET /api/reindex"),
            ("DELETE", "/api/reindex/abc", "web DELETE /api/reindex/abc"),
            (
                "POST",
                "/api/file?repo=r&path=p",
                "web POST /api/file?repo=r&path=p",
            ),
            ("GET", "/search?q=x", "web GET /search?q=x"),
            ("GET", "/", "web GET /"),
        ];
        for (method, uri, echoed) in cases {
            let (status, _, body) = send(&router, method, uri, "").await;
            assert_eq!(
                (status, body.as_str()),
                (StatusCode::OK, echoed),
                "{method} {uri}"
            );
        }
    }

    #[tokio::test]
    async fn task_lookups_work_without_a_queue() {
        let temp = tempfile::tempdir().unwrap();
        let (api, router) = api(temp.path(), ReindexQueue::Detached);
        let task = api.tasks().create(RepoPath::from("h/o/r".to_owned()));
        let (status, _, body) = send(&router, "GET", &format!("/api/reindex/{task}"), "").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains(r#""status":"pending""#), "{body}");
    }

    #[tokio::test]
    async fn file_requests_need_repo_and_path() {
        let temp = tempfile::tempdir().unwrap();
        let (_api, router) = api(temp.path(), ReindexQueue::Detached);
        let (status, _, body) = send(&router, "GET", "/api/file?repo=h/o/r", "").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            body,
            r#"{"error":"missing 'repo' and/or 'path' query params"}"#
        );
    }

    #[tokio::test]
    async fn files_of_a_missing_repository_are_not_found() {
        let temp = tempfile::tempdir().unwrap();
        let (_api, router) = api(temp.path(), ReindexQueue::Detached);
        let (status, headers, body) =
            send(&router, "GET", "/api/file?repo=h/o/r&path=README.md", "").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(headers[CONTENT_TYPE], "text/plain; charset=utf-8");
        assert_eq!(
            body,
            format!(
                "repository {}/h/o/r.git does not exist\n",
                temp.path().display()
            )
        );
    }

    #[tokio::test]
    async fn serves_raw_file_bytes_from_head() {
        let temp = tempfile::tempdir().unwrap();
        let repo = gix::init_bare(temp.path().join("h/o/r.git")).unwrap();
        let blob = repo.write_blob(b"bin\x00ary\n").unwrap().detach();
        let tree = repo
            .write_object(gix::objs::Tree {
                entries: vec![gix::objs::tree::Entry {
                    mode: gix::objs::tree::EntryKind::Blob.into(),
                    filename: "data.bin".into(),
                    oid: blob,
                }],
            })
            .unwrap()
            .detach();
        let signature = gix::actor::SignatureRef {
            name: "t".into(),
            email: "t@example.com".into(),
            time: "0 +0000",
        };
        repo.commit_as(
            signature,
            signature,
            "HEAD",
            "c",
            tree,
            Vec::<gix::ObjectId>::new(),
        )
        .unwrap();

        let (_api, router) = api(temp.path(), ReindexQueue::Detached);
        let (status, headers, body) =
            send(&router, "GET", "/api/file?repo=h%2Fo%2Fr&path=data.bin", "").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[CONTENT_TYPE], "text/plain; charset=utf-8");
        assert_eq!(headers[X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(body, "bin\0ary\n");
    }

    #[tokio::test]
    async fn mcp_tools_list_carries_go_cache_hints() {
        let temp = tempfile::tempdir().unwrap();
        let (_api, router) = api(temp.path(), ReindexQueue::Detached);
        let response = router
            .oneshot(
                HttpRequest::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header("host", "localhost")
                    .header(CONTENT_TYPE, "application/json")
                    .header("accept", "application/json, text/event-stream")
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8_lossy(&body);
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(
            body.contains(r#""result":{"ttlMs":0,"cacheScope":"public","tools":["#),
            "{body}"
        );
    }
}
