//! Git repositories as a source of content: finding repositories on disk,
//! reading their branches, trees and blobs, and feeding them to the shard
//! builder (Go: zoekt/gitindex and zoekt/ignore).

mod catfile;
mod config;
mod description;
mod git_dir;
mod hosting;
mod ignore;
mod index;
mod repo;
mod repo_cache;
mod submodule;
mod tree_path;
mod walk;

pub use catfile::{CatfileDocumentError, CatfileError, CatfileExitError, CatfileReadError};
pub use config::{InvalidConfig, InvalidTenantId};
pub use git_dir::GitDir;
pub use ignore::IgnoreParseError;
pub use ignore::glob::GlobError;
pub use index::{GitIndexOptions, IndexGitError, PrepareError};
pub use repo::{IgnoreLoadError, MalformedTree, ObjectError, OpenError, ResolveError, WalkError};
pub use repo_cache::RepoCacheDir;
pub use submodule::GitModulesError;
pub use walk::CollectError;
