//! Every request sent to both servers. Each probe's response is compared byte
//! for byte after normalization.

/// How a probe reaches the server.
#[derive(Debug, Clone)]
pub enum Request {
    Get(String),
    PostJson { path: &'static str, body: String },
    Mcp { path: &'static str, body: String },
}

#[derive(Debug, Clone)]
pub struct Probe {
    pub name: String,
    pub request: Request,
}

const QUERIES: &[&str] = &[
    "needle",
    "Needle",
    "case:yes Needle",
    "case:no NEEDLE",
    "case:auto nEeDlE",
    "\"needle in a\"",
    "needle haystack",
    "needle or devneedle",
    "needle -haystack",
    "-file:\\.go$ needle",
    "file:\\.go$ needle",
    "f:README",
    "f:^src/ needle",
    "lang:go needle",
    "lang:python needle",
    "lang:rust Haystack",
    "lang:typescript needle",
    "sym:Haystack",
    "sym:Hello",
    "sym:needle",
    "sym:find_needle",
    "r:basic needle",
    "repo:edge needle",
    "r:other",
    "repo:^github\\.com/fixtures/basic$ needle",
    "branch:dev devneedle",
    "branch:main needle",
    "branch:v1.0 mainneedle",
    "featureneedle",
    "type:file needle",
    "type:repo needle",
    "type:filematch needle",
    "/ne+dle/",
    "/needle\\s+in/",
    "/(?i)NEEDLE agaIN/",
    "content:needle",
    "content:Needle file:README",
    "straße",
    "STRASSE",
    "σίσυφος",
    "ΣΊΣΥΦΟΣ",
    "café",
    "İstanbul",
    "🦀",
    "ñeedle",
    "Answer",
    "42",
    "\"line 37\"",
    "unicode path",
    "file:deep",
    "DeepNeedle",
    "ignored needle",
    "archived:no needle",
    "fork:no needle",
    "public:yes needle",
    "needle lang:nonexistent",
    "nothingmatchesthis",
    "(needle",
    "/(/",
    "sym:",
    "",
    "func",
    "sym:NewSearcher",
    "IndexBuilder lang:go",
    "shard r:zoekt",
    "/func \\w+Search/ lang:go",
];

/// Search option sets sent with every /api/search query.
const OPTION_SETS: &[(&str, &str)] = &[
    ("default", "{}"),
    ("context", r#"{"NumContextLines":2,"ChunkMatches":true}"#),
    (
        "ranked",
        r#"{"MaxDocDisplayCount":3,"DebugScore":true,"UseBM25Scoring":false}"#,
    ),
    ("bm25", r#"{"UseBM25Scoring":true,"MaxDocDisplayCount":5}"#),
    ("whole", r#"{"Whole":true,"MaxDocDisplayCount":2}"#),
];

pub fn all() -> Vec<Probe> {
    let mut probes = Vec::new();
    let mut add = |name: String, request: Request| {
        let name = format!("{:04}-{}", probes.len(), sanitize(&name));
        probes.push(Probe { name, request });
    };

    for query in QUERIES {
        let q = serde_json::to_string(query).expect("string serializes");
        for (label, opts) in OPTION_SETS {
            add(
                format!("api-search-{label}-{query}"),
                Request::PostJson {
                    path: "/api/search",
                    body: format!(r#"{{"Q":{q},"Opts":{opts}}}"#),
                },
            );
        }
        add(
            format!("api-list-{query}"),
            Request::PostJson {
                path: "/api/list",
                body: format!(r#"{{"Q":{q}}}"#),
            },
        );
        add(
            format!("api-list-minimal-{query}"),
            Request::PostJson {
                path: "/api/list",
                body: format!(r#"{{"Q":{q},"Opts":{{"Field":2}}}}"#),
            },
        );
        let encoded = encode(query);
        add(
            format!("html-search-{query}"),
            Request::Get(format!("/search?q={encoded}&num=50")),
        );
        add(
            format!("html-search-ctx-{query}"),
            Request::Get(format!("/search?q={encoded}&num=10&ctx=2")),
        );
        add(
            format!("json-search-{query}"),
            Request::Get(format!("/search?q={encoded}&format=json")),
        );
        add(
            format!("html-index-search-{query}"),
            Request::Get(format!("/index/default/search?q={encoded}")),
        );
        for mode in ["lines", "files", "repos", "repos_detail"] {
            add(
                format!("mcp-search-{mode}-{query}"),
                mcp_call(
                    "search",
                    &format!(
                        r#"{{"query":{q},"output_mode":"{mode}","max_results":20,"context_lines":1}}"#
                    ),
                ),
            );
        }
    }

    for path in [
        "/",
        "/?q=needle",
        "/about",
        "/robots.txt",
        "/healthz",
        "/readyz",
        "/search",
        "/search?q=needle&num=0",
        "/search?q=needle&num=abc",
        "/search?q=needle&ctx=11",
        "/search?q=needle&debug=true",
        "/search?q=r:&num=100",
        "/search?q=r:&order=size",
        "/search?q=r:&order=revname",
        "/search?q=r:&order=time",
        "/search?q=r:&order=bogus",
        "/print?r=github.com/fixtures/basic&f=main.go",
        "/print?r=github.com/fixtures/basic&f=main.go&q=needle",
        "/print?r=github.com/fixtures/basic&f=main.go&format=raw",
        "/print?r=example.com/fixtures/edge&f=latin1.txt",
        "/print?r=example.com/fixtures/branches&f=dev-only.txt&b=dev",
        "/print?r=github.com/fixtures/basic&f=missing.go",
        "/index/",
        "/index/default/",
        "/index/default/about",
        "/index/nope/",
        "/docs/",
        "/docs/openapi.yaml",
        "/static/bootstrap.min.css",
        "/static/missing.css",
        "/api/file?repo=github.com/fixtures/basic&path=main.go",
        "/api/file?repo=example.com/fixtures/edge&path=latin1.txt",
        "/api/file?repo=example.com/fixtures/edge&path=link.txt",
        "/api/file?repo=github.com/fixtures/basic&path=missing.go",
        "/api/file?repo=example.com/fixtures/nope&path=main.go",
        "/api/file?repo=github.com/fixtures/basic",
        "/api/reindex/does-not-exist",
    ] {
        add(format!("get-{path}"), Request::Get(path.to_owned()));
    }

    for (label, body) in [("empty", ""), ("invalid", "{"), ("missing-repo", "{}")] {
        add(
            format!("reindex-{label}"),
            Request::PostJson {
                path: "/api/reindex",
                body: body.to_owned(),
            },
        );
    }
    for (label, body) in [
        ("invalid", "{"),
        ("no-query", "{}"),
        ("bad-query", r#"{"Q":"(("}"#),
        // Go matches keys to fields case-insensitively; the last repeat wins.
        (
            "lowercase-keys",
            r#"{"q":"func","opts":{"maxdocdisplaycount":2,"chunkmatches":true}}"#,
        ),
        ("repeated-key", r#"{"Q":"zzznotfound","q":"func"}"#),
        ("repeated-key-reversed", r#"{"q":"zzznotfound","Q":"func"}"#),
        ("null-fields", r#"{"Q":"func","Opts":null,"RepoIDs":null}"#),
        ("trailing-data", r#"{"Q":"func"} trailing"#),
    ] {
        add(
            format!("api-search-{label}"),
            Request::PostJson {
                path: "/api/search",
                body: body.to_owned(),
            },
        );
    }

    add(
        "api-list-lowercase-keys".to_owned(),
        Request::PostJson {
            path: "/api/list",
            body: r#"{"q":"r:basic"}"#.to_owned(),
        },
    );

    add("mcp-initialize".to_owned(), Request::Mcp {
        path: "/mcp",
        body: r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"parity","version":"0"}}}"#.to_owned(),
    });
    add(
        "mcp-tools-list".to_owned(),
        Request::Mcp {
            path: "/mcp",
            body: r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#.to_owned(),
        },
    );
    for (label, args) in [
        (
            "basic",
            r#"{"hostname":"github.com","repo":"fixtures/basic","path":"main.go"}"#,
        ),
        (
            "range",
            r#"{"hostname":"github.com","repo":"fixtures/basic","path":"docs/long.txt","offset":30,"limit":10}"#,
        ),
        (
            "invalid-utf8",
            r#"{"hostname":"example.com","repo":"fixtures/edge","path":"latin1.txt"}"#,
        ),
        (
            "missing",
            r#"{"hostname":"github.com","repo":"fixtures/basic","path":"nope"}"#,
        ),
        (
            "no-repo",
            r#"{"hostname":"example.com","repo":"fixtures/nope","path":"main.go"}"#,
        ),
    ] {
        add(format!("mcp-get-file-{label}"), mcp_call("get_file", args));
    }
    add(
        "mcp-search-default-args".to_owned(),
        mcp_call("search", r#"{"query":"needle"}"#),
    );
    add(
        "mcp-search-bad-query".to_owned(),
        mcp_call("search", r#"{"query":"(("}"#),
    );
    add(
        "mcp-search-big".to_owned(),
        mcp_call(
            "search",
            r#"{"query":"needle","max_results":1000,"context_lines":3}"#,
        ),
    );
    add(
        "mcp-index-tools-list".to_owned(),
        Request::Mcp {
            path: "/index/default/mcp",
            body: r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#.to_owned(),
        },
    );
    probes
}

fn mcp_call(tool: &str, arguments: &str) -> Request {
    Request::Mcp {
        path: "/mcp",
        body: format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"{tool}","arguments":{arguments}}}}}"#
        ),
    }
}

fn encode(query: &str) -> String {
    form_urlencoded::byte_serialize(query.as_bytes()).collect()
}

fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    cleaned
}
