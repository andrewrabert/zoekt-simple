use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{tool, tool_handler, tool_router};
use zoekt_http::ErrorChain;

use super::search_tool::{OutputMode, SearchPlan};
use crate::bare_repo::{BareRepo, BareRepoError, RepoFilePath};
use crate::file_content::LineWindow;
use crate::instructions::McpInstructions;
use crate::query_shape::QueryShape;
use crate::repos_dir::{RepoPath, ReposDir};
use crate::result_page::ResultPage;
use crate::result_page::json::{JsonText, ResultPageJson};

/// One index's MCP server (Go internal/server): the search and get_file tools.
#[derive(Clone)]
pub(crate) struct ZoektMcp {
    searcher: Arc<zoekt_index::DirectorySearcher>,
    repos_dir: ReposDir,
    instructions: Arc<str>,
    tool_router: ToolRouter<ZoektMcp>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SearchToolArgs {
    query: String,
    max_results: zoekt_index::DocLimit,
    output_mode: super::search_tool::OutputMode,
    context_lines: zoekt_index::ContextLines,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GetFileToolArgs {
    hostname: String,
    repo: String,
    path: RepoFilePath,
    window: LineWindow,
}

/// The search tool's arguments as Go's SDK accepts them: ints and strings
/// that default to zero when absent, and no other properties.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SearchToolInput {
    query: String,
    #[serde(default)]
    max_results: i64,
    #[serde(default)]
    output_mode: String,
    #[serde(default)]
    context_lines: i64,
}

/// The get_file tool's arguments as Go's SDK accepts them.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GetFileToolInput {
    hostname: String,
    repo: String,
    path: String,
    #[serde(default)]
    offset: i64,
    #[serde(default)]
    limit: i64,
}

/// The input schema Go's SDK infers from its struct tags.
impl schemars::JsonSchema for SearchToolInput {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "SearchToolInput".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Zoekt query string with optional filters (r: f: lang: sym: case:yes)"
                },
                "max_results": {
                    "type": "integer",
                    "description": "Maximum number of file matches to return (default: 50)"
                },
                "output_mode": {
                    "type": "string",
                    "description": "Output format: lines (default), files, repos, or repos_detail"
                },
                "context_lines": {
                    "type": "integer",
                    "description": "Number of context lines around matches (default: 0)"
                }
            },
            "required": ["query"],
            "additionalProperties": false
        })
    }
}

/// The input schema Go's SDK infers from its struct tags.
impl schemars::JsonSchema for GetFileToolInput {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "GetFileToolInput".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "object",
            "properties": {
                "hostname": { "type": "string", "description": "Git host" },
                "repo": { "type": "string", "description": "Org and repo (e.g. myorg/myrepo)" },
                "path": { "type": "string", "description": "File path within the repository" },
                "offset": { "type": "integer", "description": "Skip first N lines (default: 0)" },
                "limit": { "type": "integer", "description": "Return only N lines, 0 = all (default: 0)" }
            },
            "required": ["hostname", "repo", "path"],
            "additionalProperties": false
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ToolError {
    #[error("invalid query")]
    InvalidQuery(#[source] zoekt_query::ParseError),
    #[error("list repositories")]
    List(#[source] zoekt_index::SearchError),
    #[error("run search")]
    Search(#[source] zoekt_index::SearchError),
    #[error("get file")]
    GetFile(#[source] BareRepoError),
}

const BASE_INSTRUCTIONS: &str = r#"Code search across indexed repositories. Use search for finding code, get_file to retrieve file contents. Use output_mode="repos" to list repositories.

IMPORTANT: Search returns {total_matches, returned, truncated, results}. ALWAYS check if truncated=true - this means there are more results than returned. Options:
1. Refine query with filters (r:, f:, lang:)
2. Increase max_results
3. For exhaustive analysis: use output_mode="files" to get paths, then get_file each
4. For very large result sets: chunk by repo (r:orgname/) or file type (f:\.py$) and iterate

Query syntax:
- Multiple terms are AND'd: "class needle" finds files with both
- Use "or" for alternatives: "thread or needle"
- Use quotes for phrases: "class Needle"
- Use - to negate: "needle -hay", "-file:java"
- r: or repo: - filter by repo (e.g. r:myrepo)
- f: or file: - filter by path (e.g. f:README.md, f:\.py$, f:^src/.*\.ts$)
- lang: - filter by language (e.g. lang:python)
- sym: - search symbol definitions (e.g. sym:MyClass)
- case:yes - case-sensitive search"#;

/// The default number of file matches a search returns.
const DEFAULT_MAX_RESULTS: i64 = 50;

#[tool_router]
impl ZoektMcp {
    pub(crate) fn new(
        searcher: Arc<zoekt_index::DirectorySearcher>,
        repos_dir: ReposDir,
        instructions: &McpInstructions,
    ) -> ZoektMcp {
        let instructions: Arc<str> = match instructions {
            McpInstructions::Base => Arc::from(BASE_INSTRUCTIONS),
            McpInstructions::Extended(extra) => {
                Arc::from(format!("{BASE_INSTRUCTIONS}\n\n{}", extra.as_str()))
            }
        };
        let mut tool_router = Self::tool_router();
        // Go's SDK writes input schemas without a $schema dialect.
        for route in tool_router.map.values_mut() {
            Arc::make_mut(&mut route.attr.input_schema).remove("$schema");
        }
        ZoektMcp {
            searcher,
            repos_dir,
            instructions,
            tool_router,
        }
    }

    /// The streamable HTTP transport, stateless as Go's
    /// StreamableHTTPOptions{Stateless: true}.
    pub(crate) fn service(&self) -> StreamableHttpService<ZoektMcp, LocalSessionManager> {
        let server = self.clone();
        StreamableHttpService::new(
            move || Ok(server.clone()),
            Arc::new(LocalSessionManager::default()),
            StreamableHttpServerConfig::default()
                .with_legacy_session_mode(false)
                .disable_allowed_hosts(),
        )
    }

    #[tool(name = "search", description = "Search code in indexed repositories.")]
    async fn search(&self, args: Parameters<SearchToolInput>) -> CallToolResult {
        let args = SearchToolArgs::from(args.0);
        tracing::info!(
            query = %args.query,
            max_results = args.max_results.0,
            output_mode = ?args.output_mode,
            context_lines = args.context_lines.0,
            "search"
        );

        let q: zoekt_query::Q = match args.query.parse() {
            Ok(q) => q,
            Err(err) => return Self::failure(&ToolError::InvalidQuery(err)),
        };
        let shape = QueryShape::from(&q);
        let searcher = Arc::clone(&self.searcher);
        let page: ResultPage = match args.output_mode.plan(shape) {
            SearchPlan::List(listing) => {
                let listed = tokio::task::spawn_blocking(move || {
                    searcher.list(
                        &zoekt_index::SearchContext::background(),
                        &q,
                        &zoekt_index::ListOptions::default(),
                    )
                })
                .await;
                let list = match listed {
                    Ok(Ok(list)) => list,
                    Ok(Err(err)) => {
                        tracing::error!(query = %args.query, error = %ErrorChain(&err), "list failed");
                        return Self::failure(&ToolError::List(err));
                    }
                    Err(join) => std::panic::resume_unwind(join.into_panic()),
                };
                let page = listing.page(&list);
                tracing::info!(query = %args.query, output_mode = ?args.output_mode, "list complete");
                page
            }
            SearchPlan::Search(listing) => {
                let options = zoekt_index::SearchOptions {
                    max_doc_display_count: args.max_results,
                    num_context_lines: args.context_lines,
                    ..Default::default()
                };
                let searched = tokio::task::spawn_blocking(move || {
                    searcher.search(&zoekt_index::SearchContext::background(), &q, &options)
                })
                .await;
                let result = match searched {
                    Ok(Ok(result)) => result,
                    Ok(Err(err)) => {
                        tracing::error!(query = %args.query, error = %ErrorChain(&err), "search failed");
                        return Self::failure(&ToolError::Search(err));
                    }
                    Err(join) => std::panic::resume_unwind(join.into_panic()),
                };
                tracing::info!(
                    query = %args.query,
                    total = result.stats.file_count,
                    returned = result.files.len(),
                    "search complete"
                );
                listing.page(&result)
            }
        };
        let text = JsonText(&ResultPageJson::from(&page)).to_string();
        CallToolResult::success(vec![ContentBlock::text(text)])
    }

    #[tool(name = "get_file", description = "Get contents of a specific file.")]
    async fn get_file(&self, args: Parameters<GetFileToolInput>) -> CallToolResult {
        let args = GetFileToolArgs::from(args.0);
        tracing::info!(
            hostname = %args.hostname,
            repo = %args.repo,
            path = %args.path,
            "get_file"
        );

        let repo = BareRepo::at(self.repos_dir.bare_dir(&RepoPath::from(&args)));
        let path = args.path.clone();
        let read = tokio::task::spawn_blocking(move || repo.head_file(&path)).await;
        let content = match read {
            Ok(Ok(content)) => content,
            Ok(Err(err)) => {
                tracing::error!(
                    hostname = %args.hostname,
                    repo = %args.repo,
                    path = %args.path,
                    error = %ErrorChain(&err),
                    "get_file failed"
                );
                return Self::failure(&ToolError::GetFile(err));
            }
            Err(join) => std::panic::resume_unwind(join.into_panic()),
        };
        let content = content.window(args.window);
        tracing::info!(
            hostname = %args.hostname,
            repo = %args.repo,
            path = %args.path,
            bytes = content.as_bytes().len(),
            "get_file complete"
        );
        CallToolResult::success(vec![ContentBlock::text(content.to_text())])
    }

    /// go-sdk turns a handler error into a result with isError set and the
    /// error text as its only content.
    fn failure(err: &ToolError) -> CallToolResult {
        CallToolResult::error(vec![ContentBlock::text(ErrorChain(err).to_string())])
    }
}

#[tool_handler(router = self.tool_router)]
impl rmcp::ServerHandler for ZoektMcp {
    #[expect(
        deprecated,
        reason = "Go's SDK still advertises the logging capability"
    )]
    fn get_info(&self) -> ServerConfig {
        // Go's SDK advertises logging and tool list changes for every server.
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_logging()
                .enable_tools()
                .enable_tool_list_changed()
                .build(),
        )
        .with_server_info(Implementation::new("zoekt", "1.0.0"))
        .with_instructions(self.instructions.as_ref())
    }
}

/// Go's defaults: max_results 0 means 50, an empty output_mode means lines.
impl From<SearchToolInput> for SearchToolArgs {
    fn from(input: SearchToolInput) -> SearchToolArgs {
        let max_results = match input.max_results {
            0 => DEFAULT_MAX_RESULTS,
            max => max,
        };
        SearchToolArgs {
            query: input.query,
            max_results: zoekt_index::DocLimit(max_results),
            output_mode: OutputMode::from(input.output_mode.as_str()),
            context_lines: zoekt_index::ContextLines(input.context_lines),
        }
    }
}

impl From<GetFileToolInput> for GetFileToolArgs {
    fn from(input: GetFileToolInput) -> GetFileToolArgs {
        GetFileToolArgs {
            hostname: input.hostname,
            repo: input.repo,
            path: RepoFilePath::from(input.path),
            window: LineWindow::new(input.offset, input.limit),
        }
    }
}

/// Go `filepath.Join(reposDir, hostname, repo+".git")`: the repository is
/// hostname/repo under the repos directory.
impl From<&GetFileToolArgs> for RepoPath {
    fn from(args: &GetFileToolArgs) -> RepoPath {
        RepoPath::from(format!("{}/{}", args.hostname, args.repo))
    }
}

#[cfg(test)]
mod tests {
    use rmcp::ServerHandler as _;

    use super::*;
    use crate::clean_path::CleanPath;

    fn search_input(json: serde_json::Value) -> SearchToolInput {
        serde_json::from_value(json).unwrap()
    }

    fn get_file_input(json: serde_json::Value) -> GetFileToolInput {
        serde_json::from_value(json).unwrap()
    }

    /// A server over an empty index directory and the given repos directory.
    fn server(
        index: &std::path::Path,
        repos: &std::path::Path,
        instructions: &McpInstructions,
    ) -> ZoektMcp {
        let searcher = Arc::new(zoekt_index::DirectorySearcher::new(
            zoekt_index::IndexDir::from(index.to_path_buf()),
        ));
        let repos_dir =
            ReposDir::from(std::iter::once(repos.to_str().unwrap()).collect::<CleanPath>());
        ZoektMcp::new(searcher, repos_dir, instructions)
    }

    /// The single text block of a tool result and whether it is an error.
    fn outcome(result: &CallToolResult) -> (bool, String) {
        assert_eq!(result.content.len(), 1);
        let block = serde_json::to_value(&result.content[0]).unwrap();
        (
            result.is_error == Some(true),
            block["text"].as_str().unwrap().to_owned(),
        )
    }

    #[test]
    fn search_arguments_take_go_defaults() {
        let args = SearchToolArgs::from(search_input(serde_json::json!({"query": "needle"})));
        assert_eq!(
            args,
            SearchToolArgs {
                query: "needle".to_owned(),
                max_results: zoekt_index::DocLimit(50),
                output_mode: OutputMode::Lines,
                context_lines: zoekt_index::ContextLines(0),
            }
        );
    }

    #[test]
    fn explicit_search_arguments_are_kept() {
        let args = SearchToolArgs::from(search_input(serde_json::json!({
            "query": "r:core",
            "max_results": -1,
            "output_mode": "repos_detail",
            "context_lines": 3,
        })));
        assert_eq!(args.max_results, zoekt_index::DocLimit(-1));
        assert_eq!(args.output_mode, OutputMode::ReposDetail);
        assert_eq!(args.context_lines, zoekt_index::ContextLines(3));
        let unknown = SearchToolArgs::from(search_input(serde_json::json!({
            "query": "x",
            "output_mode": "table",
        })));
        assert_eq!(unknown.output_mode, OutputMode::Unrecognized);
    }

    #[test]
    fn search_input_requires_a_query_and_rejects_unknown_properties() {
        for json in [
            serde_json::json!({}),
            serde_json::json!({"query": "x", "limit": 5}),
            serde_json::json!({"query": "x", "max_results": "5"}),
        ] {
            assert!(
                serde_json::from_value::<SearchToolInput>(json.clone()).is_err(),
                "{json}"
            );
        }
    }

    #[test]
    fn get_file_arguments_name_the_repository_under_its_host() {
        let args = GetFileToolArgs::from(get_file_input(serde_json::json!({
            "hostname": "github.com",
            "repo": "org/repo",
            "path": "src/lib.rs",
            "offset": 2,
            "limit": 3,
        })));
        assert_eq!(args.path, RepoFilePath::from("src/lib.rs".to_owned()));
        assert_eq!(args.window, LineWindow::new(2, 3));
        assert_eq!(
            RepoPath::from(&args),
            RepoPath::from("github.com/org/repo".to_owned())
        );
    }

    #[test]
    fn get_file_input_requires_host_repo_and_path() {
        for json in [
            serde_json::json!({"repo": "o/r", "path": "p"}),
            serde_json::json!({"hostname": "h", "path": "p"}),
            serde_json::json!({"hostname": "h", "repo": "o/r"}),
            serde_json::json!({"hostname": "h", "repo": "o/r", "path": "p", "extra": 1}),
        ] {
            assert!(
                serde_json::from_value::<GetFileToolInput>(json.clone()).is_err(),
                "{json}"
            );
        }
    }

    #[test]
    fn advertises_go_sdk_capabilities_and_base_instructions() {
        let temp = tempfile::tempdir().unwrap();
        let mcp = server(temp.path(), temp.path(), &McpInstructions::Base);
        let info = mcp.get_info();
        assert_eq!(info.server_info.name, "zoekt");
        assert_eq!(info.server_info.version, "1.0.0");
        assert_eq!(info.instructions.as_deref(), Some(BASE_INSTRUCTIONS));
        assert!(info.capabilities.tools.is_some());
        assert!(info.capabilities.logging.is_some());
    }

    #[test]
    fn extra_instructions_follow_the_base_text() {
        let temp = tempfile::tempdir().unwrap();
        let mcp = server(
            temp.path(),
            temp.path(),
            &McpInstructions::resolve("Prefer r:core.", std::path::Path::new("")).unwrap(),
        );
        assert_eq!(
            mcp.get_info().instructions,
            Some(format!("{BASE_INSTRUCTIONS}\n\nPrefer r:core."))
        );
    }

    #[test]
    fn tool_schemas_match_go_without_a_dialect() {
        let temp = tempfile::tempdir().unwrap();
        let mcp = server(temp.path(), temp.path(), &McpInstructions::Base);
        let mut names: Vec<&str> = mcp
            .tool_router
            .map
            .keys()
            .map(|name| name.as_ref())
            .collect();
        names.sort();
        assert_eq!(names, ["get_file", "search"]);
        for route in mcp.tool_router.map.values() {
            assert!(!route.attr.input_schema.contains_key("$schema"));
            assert_eq!(route.attr.input_schema["additionalProperties"], false);
        }
        let get_file = &mcp.tool_router.map["get_file"].attr.input_schema;
        assert_eq!(
            get_file["required"],
            serde_json::json!(["hostname", "repo", "path"])
        );
        let search = &mcp.tool_router.map["search"].attr.input_schema;
        assert_eq!(search["required"], serde_json::json!(["query"]));
        assert_eq!(search["properties"]["max_results"]["type"], "integer");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_unparsable_query_is_a_tool_error() {
        let temp = tempfile::tempdir().unwrap();
        let mcp = server(temp.path(), temp.path(), &McpInstructions::Base);
        let result = mcp
            .search(Parameters(search_input(serde_json::json!({"query": "("}))))
            .await;
        let (is_error, text) = outcome(&result);
        assert!(is_error);
        assert!(text.starts_with("invalid query: "), "{text}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn searching_an_empty_index_returns_an_empty_page() {
        let temp = tempfile::tempdir().unwrap();
        let mcp = server(temp.path(), temp.path(), &McpInstructions::Base);
        let lines = mcp
            .search(Parameters(search_input(
                serde_json::json!({"query": "needle"}),
            )))
            .await;
        assert_eq!(
            outcome(&lines),
            (
                false,
                r#"{"results":{},"returned":0,"total_matches":0,"truncated":false}"#.to_owned()
            )
        );
        let files = mcp
            .search(Parameters(search_input(
                serde_json::json!({"query": "needle", "output_mode": "files"}),
            )))
            .await;
        assert_eq!(
            outcome(&files),
            (
                false,
                r#"{"results":[],"returned":0,"total_matches":0,"truncated":false}"#.to_owned()
            )
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn listing_an_empty_index_returns_no_repositories() {
        let temp = tempfile::tempdir().unwrap();
        let mcp = server(temp.path(), temp.path(), &McpInstructions::Base);
        for json in [
            serde_json::json!({"query": "r:core"}),
            serde_json::json!({"query": "needle", "output_mode": "repos"}),
            serde_json::json!({"query": "needle", "output_mode": "repos_detail"}),
        ] {
            let result = mcp.search(Parameters(search_input(json.clone()))).await;
            assert_eq!(
                outcome(&result),
                (
                    false,
                    r#"{"results":[],"returned":0,"total_matches":0,"truncated":false}"#.to_owned()
                ),
                "{json}"
            );
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn get_file_of_a_missing_repository_is_a_tool_error() {
        let temp = tempfile::tempdir().unwrap();
        let mcp = server(temp.path(), temp.path(), &McpInstructions::Base);
        let result = mcp
            .get_file(Parameters(get_file_input(serde_json::json!({
                "hostname": "github.com",
                "repo": "o/r",
                "path": "README.md",
            }))))
            .await;
        let (is_error, text) = outcome(&result);
        assert!(is_error);
        assert_eq!(
            text,
            format!(
                "get file: repository {}/github.com/o/r.git does not exist",
                temp.path().display()
            )
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn get_file_returns_the_requested_lines_as_text() {
        let temp = tempfile::tempdir().unwrap();
        let repo = gix::init_bare(temp.path().join("github.com/o/r.git")).unwrap();
        let blob = repo
            .write_blob(b"one\ntwo\xff\nthree\nfour\n")
            .unwrap()
            .detach();
        let tree = repo
            .write_object(gix::objs::Tree {
                entries: vec![gix::objs::tree::Entry {
                    mode: gix::objs::tree::EntryKind::Blob.into(),
                    filename: "notes.txt".into(),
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

        let mcp = server(temp.path(), temp.path(), &McpInstructions::Base);
        let result = mcp
            .get_file(Parameters(get_file_input(serde_json::json!({
                "hostname": "github.com",
                "repo": "o/r",
                "path": "notes.txt",
                "offset": 1,
                "limit": 2,
            }))))
            .await;
        assert_eq!(outcome(&result), (false, "two\u{FFFD}\nthree\n".to_owned()));
    }
}
