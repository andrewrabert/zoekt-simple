//! Go's MCP SDK writes cache hints on every tools/list result (Cacheable:
//! `"ttlMs":0,"cacheScope":"public"` before the tools), whatever protocol
//! version the client negotiated; rmcp drops them for clients older than
//! 2026-07-28. This layer restores them on the wire.

use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::value::RawValue;

/// The JSON-RPC method of a request body.
#[derive(Debug, serde::Deserialize)]
struct RpcRequest {
    #[serde(default)]
    method: String,
}

/// A tools/list reply as rmcp writes it.
#[derive(Debug, serde::Deserialize)]
struct ToolsListReply {
    jsonrpc: String,
    id: Box<RawValue>,
    result: ToolsListPage,
}

#[derive(Debug, serde::Deserialize)]
struct ToolsListPage {
    #[serde(rename = "nextCursor", default)]
    next_cursor: Option<String>,
    tools: Box<RawValue>,
}

/// A tools/list reply as Go's SDK writes it.
#[derive(Debug, serde::Serialize)]
struct GoToolsListReply {
    jsonrpc: String,
    id: Box<RawValue>,
    result: GoToolsListPage,
}

#[derive(Debug, serde::Serialize)]
struct GoToolsListPage {
    #[serde(rename = "ttlMs")]
    ttl_ms: u64,
    #[serde(rename = "cacheScope")]
    cache_scope: &'static str,
    #[serde(rename = "nextCursor", skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
    tools: Box<RawValue>,
}

impl From<ToolsListReply> for GoToolsListReply {
    fn from(reply: ToolsListReply) -> GoToolsListReply {
        GoToolsListReply {
            jsonrpc: reply.jsonrpc,
            id: reply.id,
            result: GoToolsListPage {
                ttl_ms: 0,
                cache_scope: "public",
                next_cursor: reply.result.next_cursor,
                tools: reply.result.tools,
            },
        }
    }
}

/// Whether a request is a tools/list call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    ToolsList,
    Other,
}

impl From<&[u8]> for Call {
    fn from(body: &[u8]) -> Call {
        match serde_json::from_slice::<RpcRequest>(body) {
            Ok(request) if request.method == "tools/list" => Call::ToolsList,
            _ => Call::Other,
        }
    }
}

/// The middleware: tools/list replies get Go's cache hints.
pub(crate) async fn go_cache_hints(request: Request, next: Next) -> Response {
    let (parts, body) = request.into_parts();
    let body = match axum::body::to_bytes(body, usize::MAX).await {
        Ok(body) => body,
        Err(err) => return (StatusCode::BAD_REQUEST, err.to_string()).into_response(),
    };
    let call = Call::from(body.as_ref());
    let response = next.run(Request::from_parts(parts, Body::from(body))).await;
    if call == Call::Other {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let body = match axum::body::to_bytes(body, usize::MAX).await {
        Ok(body) => body,
        Err(err) => return (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
    };
    let event_stream = parts
        .headers
        .get(CONTENT_TYPE)
        .is_some_and(|value| value.as_bytes().starts_with(b"text/event-stream"));
    let rewritten = if event_stream {
        rewrite_events(&body)
    } else {
        rewrite_message(&body).unwrap_or_else(|| body.to_vec())
    };
    parts.headers.remove(CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(Bytes::from(rewritten)))
}

/// Every `data:` line of an event stream that holds a tools/list reply,
/// rewritten; all other lines unchanged.
fn rewrite_events(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 64);
    for line in body.split_inclusive(|&b| b == b'\n') {
        let (content, ending) = match line.strip_suffix(b"\n") {
            Some(content) => (content, &b"\n"[..]),
            None => (line, &b""[..]),
        };
        match content.strip_prefix(b"data: ").and_then(rewrite_message) {
            Some(message) => {
                out.extend_from_slice(b"data: ");
                out.extend_from_slice(&message);
                out.extend_from_slice(ending);
            }
            None => out.extend_from_slice(line),
        }
    }
    out
}

/// A tools/list reply in Go's shape, or None for any other message.
fn rewrite_message(message: &[u8]) -> Option<Vec<u8>> {
    let reply: ToolsListReply = serde_json::from_slice(message).ok()?;
    serde_json::to_vec(&GoToolsListReply::from(reply)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_hints_before_tools() {
        let body = b"id: 0\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"tools\":[{\"name\":\"search\"}]}}\n\n";
        let out = rewrite_events(body);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "id: 0\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"ttlMs\":0,\"cacheScope\":\"public\",\"tools\":[{\"name\":\"search\"}]}}\n\n"
        );
    }

    #[test]
    fn leaves_other_messages() {
        let body = b"data: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"content\":[]}}\n\n";
        assert_eq!(rewrite_events(body), body.to_vec());
    }

    #[test]
    fn detects_tools_list() {
        assert_eq!(
            Call::from(&br#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#[..]),
            Call::ToolsList
        );
        assert_eq!(Call::from(&br#"{"method":"tools/call"}"#[..]), Call::Other);
        assert_eq!(Call::from(&b"not json"[..]), Call::Other);
    }

    #[test]
    fn keeps_the_next_cursor_after_the_hints() {
        let message =
            br#"{"jsonrpc":"2.0","id":"req-7","result":{"tools":[],"nextCursor":"page2"}}"#;
        assert_eq!(
            String::from_utf8(rewrite_message(message).unwrap()).unwrap(),
            r#"{"jsonrpc":"2.0","id":"req-7","result":{"ttlMs":0,"cacheScope":"public","nextCursor":"page2","tools":[]}}"#
        );
    }

    #[test]
    fn keeps_tool_definitions_byte_for_byte() {
        let message = br#"{"jsonrpc":"2.0","id":3,"result":{"tools":[ {"name" : "get_file"} ]}}"#;
        assert_eq!(
            String::from_utf8(rewrite_message(message).unwrap()).unwrap(),
            r#"{"jsonrpc":"2.0","id":3,"result":{"ttlMs":0,"cacheScope":"public","tools":[ {"name" : "get_file"} ]}}"#
        );
    }

    #[test]
    fn error_replies_and_non_json_are_not_rewritten() {
        assert_eq!(
            rewrite_message(br#"{"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"no"}}"#),
            None
        );
        assert_eq!(rewrite_message(b"ping"), None);
    }

    #[test]
    fn rewrites_a_final_data_line_without_a_newline() {
        let body =
            b"event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[]}}";
        assert_eq!(
            String::from_utf8(rewrite_events(body)).unwrap(),
            "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"ttlMs\":0,\"cacheScope\":\"public\",\"tools\":[]}}"
        );
    }

    #[test]
    fn data_lines_without_a_space_are_left_alone() {
        let body = b"data:{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[]}}\n";
        assert_eq!(rewrite_events(body), body.to_vec());
    }

    #[test]
    fn requests_without_a_method_are_other_calls() {
        assert_eq!(Call::from(&br#"{"jsonrpc":"2.0","id":1}"#[..]), Call::Other);
        assert_eq!(
            Call::from(&br#"{"method":"tools/list/extra"}"#[..]),
            Call::Other
        );
        assert_eq!(Call::from(&b""[..]), Call::Other);
    }

    mod middleware {
        use axum::Router;
        use axum::http::HeaderValue;
        use axum::routing::post;
        use tower::ServiceExt as _;

        use super::super::*;

        const TOOLS_REPLY: &str =
            r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"search"}]}}"#;

        fn router(content_type: &'static str, reply: &'static str) -> Router {
            Router::new()
                .route(
                    "/mcp",
                    post(move |body: Bytes| async move {
                        // The handler still sees the request body.
                        assert!(!body.is_empty());
                        (
                            [(CONTENT_TYPE, HeaderValue::from_static(content_type))],
                            reply,
                        )
                    }),
                )
                .layer(axum::middleware::from_fn(go_cache_hints))
        }

        async fn call(router: Router, request_body: &'static str) -> Response {
            router
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/mcp")
                        .body(Body::from(request_body))
                        .unwrap(),
                )
                .await
                .unwrap()
        }

        async fn text(response: Response) -> String {
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            String::from_utf8(body.to_vec()).unwrap()
        }

        #[tokio::test]
        async fn tools_list_json_replies_get_hints() {
            let response = call(
                router("application/json", TOOLS_REPLY),
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
            let length = response.headers().get(CONTENT_LENGTH).cloned();
            let body = text(response).await;
            assert_eq!(
                body,
                r#"{"jsonrpc":"2.0","id":1,"result":{"ttlMs":0,"cacheScope":"public","tools":[{"name":"search"}]}}"#
            );
            // The stale length of the original reply is not kept.
            if let Some(length) = length {
                assert_eq!(length.to_str().unwrap(), body.len().to_string());
            }
        }

        #[tokio::test]
        async fn tools_list_event_streams_get_hints() {
            let response = call(
                router(
                    "text/event-stream",
                    "data: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"tools\":[]}}\n\n",
                ),
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
            )
            .await;
            assert_eq!(
                text(response).await,
                "data: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"ttlMs\":0,\"cacheScope\":\"public\",\"tools\":[]}}\n\n"
            );
        }

        #[tokio::test]
        async fn other_calls_pass_through_unchanged() {
            let response = call(
                router("application/json", TOOLS_REPLY),
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/call"}"#,
            )
            .await;
            assert_eq!(text(response).await, TOOLS_REPLY);
        }

        #[tokio::test]
        async fn unrecognized_tools_list_replies_are_kept() {
            let response = call(
                router("application/json", "not json"),
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
            )
            .await;
            assert_eq!(text(response).await, "not json");
        }
    }
}
