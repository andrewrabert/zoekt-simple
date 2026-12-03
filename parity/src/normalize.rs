//! Masks the values that legitimately change from run to run (timings, index
//! times, shard IDs, build versions) and leaves every other byte untouched.

use std::path::Path;
use std::sync::LazyLock;

use regex::bytes::Regex;

/// JSON members whose values are per-run: shard and API metadata, and search timings.
static JSON_VOLATILE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#""(IndexTime|ZoektVersion|ID|index_time|IndexTimeUnix|Duration|Wait|MatchTreeConstruction|MatchTreeSearch)":"#,
        r#"("(?:[^"\\]|\\.)*"|-?[0-9][0-9.eE+-]*)"#,
    ))
    .expect("valid regex")
});

/// The same members inside a JSON string, as MCP tool results carry them.
static ESCAPED_JSON_VOLATILE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\\"(index_time|IndexTime)\\":\\"(?:[^"\\]|\\[^"])*\\""#).expect("valid regex")
});

/// Rendered durations in HTML and text output, e.g. `took 1.23ms` or an
/// uptime of `2m43.5s`.
static DURATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:[0-9]+h)?(?:[0-9]+m)?[0-9]+(?:\.[0-9]+)?(?:ns|µs|us|ms|s)\b")
        .expect("valid regex")
});

fn json_bytes(bytes: &[u8]) -> Vec<u8> {
    JSON_VOLATILE
        .replace_all(bytes, |caps: &regex::bytes::Captures<'_>| {
            let key = &caps[1];
            // Repository IDs are numbers and stable; only the string shard ID is per-run.
            if key == b"ID" && !caps[2].starts_with(b"\"") {
                return caps[0].to_vec();
            }
            let mut masked = b"\"".to_vec();
            masked.extend_from_slice(key);
            masked.extend_from_slice(b"\":\"<per-run>\"");
            masked
        })
        .into_owned()
}

/// " (queued: <duration>)": shown only when a search waited long enough.
static QUEUED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r" \(queued: <duration>\)").expect("valid regex"));

/// Index times in the HTML repository list, e.g. `Dec 02, 2026 21:45`. Fixture
/// commit dates are in 2020 and stay visible.
static HTML_TIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[A-Z][a-z]{2} [0-9]{2}, ([0-9]{4}) [0-9]{2}:[0-9]{2}").expect("valid regex")
});

/// Shard metadata JSON: per-run values and the side's directory masked, and
/// compared as its parsed value, since Go escapes HTML characters that
/// serde_json writes as they are.
pub fn shard_json(bytes: &[u8], side_root: &Path) -> Vec<u8> {
    let masked = mask_root(&json_bytes(bytes), side_root);
    canonical_json(&masked).unwrap_or(masked)
}

/// A probe's response body with everything that varies from run to run, or
/// between two runs of the same build, masked or put in a fixed order:
/// - per-run values, the side's own directory (`<root>`) and durations;
/// - whether a search was queued long enough to say so;
/// - index times in the HTML repository list;
/// - /api/list repositories, which Go merges through a map, sorted by name;
/// - /healthz, whose early-stopping search scans a timing-dependent number
///   of shards, reduced to whether it answered;
/// - JSON bodies re-serialized from their parsed values, since the servers'
///   JSON encoders differ in escaping, number formatting and a trailing newline.
pub fn probe_body(probe: &str, status: u16, bytes: &[u8], side_root: &Path) -> Vec<u8> {
    if status >= 400 {
        return error_body(bytes);
    }
    let masked = body(bytes, side_root);
    let masked = QUEUED.replace_all(&masked, &b""[..]).into_owned();
    let masked = HTML_TIME
        .replace_all(&masked, |caps: &regex::bytes::Captures<'_>| {
            match &caps[1] {
                b"2020" => caps[0].to_vec(),
                _ => b"<index-time>".to_vec(),
            }
        })
        .into_owned();
    if probe.ends_with("_healthz") {
        return b"<healthz search>".to_vec();
    }
    if probe.contains("mcp-") {
        return mcp_payload(&masked).unwrap_or(masked);
    }
    let masked = match probe.contains("-api-list-") {
        true => sorted_list(&masked).unwrap_or(masked),
        false => masked,
    };
    canonical_json(&masked).unwrap_or(masked)
}

/// A JSON body as serde_json writes its parsed value; anything that does not
/// parse is left as it is.
fn canonical_json(body: &[u8]) -> Option<Vec<u8>> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    serde_json::to_vec(&integral_floats(value)).ok()
}

/// Floats with no fraction as integers: Go writes 501.0 as `501`, serde_json
/// as `501.0`.
fn integral_floats(value: serde_json::Value) -> serde_json::Value {
    const EXACT: f64 = 9_007_199_254_740_992.0; // 2^53
    match value {
        serde_json::Value::Number(number) => match number.as_f64() {
            Some(float) if number.is_f64() && float.fract() == 0.0 && float.abs() < EXACT => {
                serde_json::Value::from(float as i64)
            }
            _ => serde_json::Value::Number(number),
        },
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(integral_floats).collect())
        }
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.into_iter()
                .map(|(key, value)| (key, integral_floats(value)))
                .collect(),
        ),
        other => other,
    }
}

/// An MCP response reduced to its JSON-RPC payload: the transport framing
/// (SSE event names, ids, a JSON body or an event stream) is the SDK's and
/// need not match. Tool text that is JSON is compared as JSON, every object
/// with sorted keys.
fn mcp_payload(body: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(body).ok()?;
    let json = match text.lines().find_map(|line| line.strip_prefix("data: ")) {
        Some(data) => data.to_owned(),
        None => text.to_owned(),
    };
    let mut value: serde_json::Value = serde_json::from_str(&json).ok()?;
    // An absent isError means false; one SDK writes it, the other omits it.
    if let Some(result) = value
        .get_mut("result")
        .and_then(serde_json::Value::as_object_mut)
        && result.get("isError") == Some(&serde_json::Value::Bool(false))
    {
        result.remove("isError");
    }
    // Error text need not match Go's, only that it is an error.
    let is_tool_error = value.pointer("/result/isError") == Some(&serde_json::Value::Bool(true));
    if let Some(message) = value.pointer_mut("/error/message") {
        *message = serde_json::Value::String("<error text>".to_owned());
    }
    if let Some(content) = value
        .pointer_mut("/result/content")
        .and_then(serde_json::Value::as_array_mut)
        && is_tool_error
    {
        for item in content.iter_mut() {
            item["text"] = serde_json::Value::String("<error text>".to_owned());
        }
    }
    if let Some(content) = value
        .pointer_mut("/result/content")
        .and_then(serde_json::Value::as_array_mut)
    {
        for item in content {
            let parsed = item
                .get("text")
                .and_then(serde_json::Value::as_str)
                .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok());
            if let Some(parsed) = parsed {
                item["text"] = parsed;
            }
        }
    }
    let mut out = serde_json::to_vec_pretty(&sorted_keys(value)).ok()?;
    out.push(b'\n');
    Some(out)
}

fn sorted_keys(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut entries: Vec<(String, serde_json::Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            serde_json::Value::Object(
                entries
                    .into_iter()
                    .map(|(key, value)| (key, sorted_keys(value)))
                    .collect(),
            )
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(sorted_keys).collect())
        }
        other => other,
    }
}

/// An error response: only its shape is compared, since error text is the
/// implementation's own. A JSON `{"Error": ...}` keeps its key.
fn error_body(bytes: &[u8]) -> Vec<u8> {
    match serde_json::from_slice::<serde_json::Value>(bytes) {
        Ok(serde_json::Value::Object(map)) if map.contains_key("Error") => {
            b"{\"Error\":\"<error text>\"}\n".to_vec()
        }
        _ => b"<error text>".to_vec(),
    }
}

/// Re-serializes a /api/list response with `List.Repos` sorted by repository
/// name; anything that does not parse is left as it is.
fn sorted_list(body: &[u8]) -> Option<Vec<u8>> {
    let mut value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let repos = value.get_mut("List")?.get_mut("Repos")?.as_array_mut()?;
    repos.sort_by_cached_key(|repo| {
        repo.pointer("/Repository/Name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    });
    serde_json::to_vec(&value).ok()
}

fn mask_root(bytes: &[u8], side_root: &Path) -> Vec<u8> {
    let root = side_root.as_os_str().as_encoded_bytes();
    match root.is_empty() {
        true => bytes.to_vec(),
        false => replace_all(bytes, root, b"<root>"),
    }
}

/// Masks per-run values, and the side's own directory (repository sources
/// live under it) as `<root>`.
fn body(bytes: &[u8], side_root: &Path) -> Vec<u8> {
    let json = json_bytes(bytes);
    let json = ESCAPED_JSON_VOLATILE.replace_all(&json, |caps: &regex::bytes::Captures<'_>| {
        let mut masked = br#"\""#.to_vec();
        masked.extend_from_slice(&caps[1]);
        masked.extend_from_slice(br#"\":\"<per-run>\""#);
        masked
    });
    let rooted = mask_root(&json, side_root);
    DURATION
        .replace_all(&rooted, &b"<duration>"[..])
        .into_owned()
}

fn replace_all(haystack: &[u8], needle: &[u8], with: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(haystack.len());
    let mut rest = haystack;
    while let Some(at) = memchr::memmem::find(rest, needle) {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(with);
        rest = &rest[at + needle.len()..];
    }
    out.extend_from_slice(rest);
    out
}
