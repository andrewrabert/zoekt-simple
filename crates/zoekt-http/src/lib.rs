//! Zoekt's HTTP surface: the HTML search UI, the JSON API under `/api` and
//! the health checks (Go `web` and `internal/json`).

mod api_result;
mod error_chain;
mod escape;
mod go_json_reply;
mod health;
mod human_unit;
mod json;
mod last_input;
mod page_error;
mod plain_error;
mod print;
mod repo_list;
mod repo_order;
mod request;
mod request_context;
mod results;
mod search_box;
mod search_request;
mod server;
mod snippet;
mod stats_cache;
mod templates;

pub use error_chain::ErrorChain;
pub use json::args::{ListArgsJson, ListOptionsJson, SearchArgsJson, SearchOptionsJson};
pub use json::reply::{
    Base64Bytes, ChunkMatchJson, FileMatchJson, IndexMetadataJson, LineFragmentMatchJson,
    LineMatchJson, ListReply, LocationJson, MinimalRepoListEntryJson, RangeJson, ReplyError,
    RepoListEntryJson, RepoListJson, RepoStatsJson, RepositoryBranchJson, RepositoryJson,
    SearchReply, SearchResultJson, SkippedFileCountJson, SkippedFilesJson, StatsJson, SymbolJson,
};
pub use server::Server;
pub use templates::HEAD_HTML;
