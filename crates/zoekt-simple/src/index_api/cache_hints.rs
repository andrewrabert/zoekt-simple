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
}
