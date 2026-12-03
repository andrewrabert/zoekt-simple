//! The code search index: documents, the shard format, query evaluation and
//! scoring, the live shard set, results and metadata.
//!
//! A port of Zoekt's root package and its `index` and `search` packages.

mod build;
mod category;
mod context;
mod corpus;
mod ctags;
mod doc_section;
mod document;
mod duration;
mod eval;
mod file_match;
mod file_order;
pub mod go_json;
mod go_sort;
mod go_url;
mod go_utf8;
mod go_vec;
mod hits;
mod match_tree;
mod metadata;
mod ngram;
mod options;
mod position;
mod repo_list;
mod repository;
mod result;
mod search;
mod shard;
mod stats;
mod time;
mod truncate;
mod url_template;

pub use crate::build::BuildError;
pub use crate::build::builder::Builder;
pub use crate::build::index_state::IndexState;
pub use crate::build::options::{BuildOptions, IndexDir, Parallelism};
pub use crate::context::{ContextError, Deadline, SearchContext};
pub use crate::ctags::CtagsError;
pub use crate::ctags::command::{CtagsBinaryError, CtagsCommand, CtagsLocation};
pub use crate::document::{Document, DocumentContent, Indexability, SkipReason};
pub use crate::duration::{NanoDuration, ParseDurationError};
pub use crate::eval::error::MatchTreeError;
pub use crate::file_match::{
    Checksum, ChunkContent, ChunkMatch, ChunkSymbolInfo, FileContent, FileMatch, FileName,
    FileVersion, LineFragmentMatch, LineMatch, MatchSite, Matches, SubRepository, SurroundingLines,
    Symbol, SymbolInfo,
};
pub use crate::go_sort::GoSort;
pub use crate::go_url::{
    GoUrl, GoUrlError, GoUrlErrorKind, Password, QueryValues, UrlUser, UserInfo,
};
pub use crate::go_utf8::GoRunes;
pub use crate::go_vec::GoVec;
pub use crate::metadata::{
    ContentCharset, FeatureVersion, FormatVersion, IndexMetadata, LanguageCode, ShardId,
    ZoektVersion,
};
pub use crate::options::{
    Bm25FileLength, ContextLines, DebugScore, DocLimit, ListFieldError, ListOptions, MatchLayout,
    MatchLimit, RepoListField, ResultKind, SchedulingClass, Scoring, SearchOptions, WholeFile,
};
pub use crate::position::{ByteLen, ByteOffset, Column, LineNumber, LineOffset, Location, Range};
pub use crate::repo_list::{
    ListedRepos, ListedReposMap, MinimalRepoListEntry, RepoList, RepoListEntry, RepoStats, ReposMap,
};
pub use crate::repository::{
    BranchName, CommitId, CommitUrlTemplate, FileUrlTemplate, IndexOptionsHash,
    LineFragmentTemplate, ParseRepoIdError, Rank, RepoMetadata, RepoName, RepoSource, RepoUrl,
    Repository, RepositoryBranch, SkippedFileCount, SkippedFiles, SubRepoPath, SymbolIndex,
    TenantId, Tombstone,
};
pub use crate::result::SearchResult;
pub use crate::search::directory::DirectorySearcher;
pub use crate::search::error::SearchError;
pub use crate::shard::deltas::CorruptVarint;
pub use crate::shard::file::ReadError;
pub use crate::shard::json::JsonTimeError;
pub use crate::shard::load::LoadError;
pub use crate::shard::metadata::ShardMetadata;
pub use crate::shard::path::ShardPath;
pub use crate::shard::shard_builder::ShardBuildError;
pub use crate::stats::{FlushReason, Stats};
pub use crate::time::Timestamp;
pub use crate::url_template::{TemplateData, TemplateExecError, TemplateParseError, UrlTemplate};
