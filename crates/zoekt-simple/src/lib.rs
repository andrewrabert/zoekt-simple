//! zoekt-simple: a self-hosted code search server built on Zoekt.
//!
//! The crate holds the configuration, mirroring, indexing schedule, the REST
//! and MCP surfaces of each index, and the command-line clients. The binary
//! in `main.rs` exposes them as subcommands.

mod assets;
pub mod bare_repo;
mod clean_path;
pub mod client;
pub mod config;
mod data_dir;
mod docs;
mod file_content;
pub mod get_file;
pub mod git_clone;
mod index_api;
mod index_page;
pub mod index_set;
pub mod indexer;
pub mod instructions;
mod listen;
pub mod mirror;
mod query_shape;
pub mod repos_dir;
mod result_page;
pub mod search;
mod secret;
pub mod server;
mod site;
mod tasks;
#[cfg(test)]
mod test_support;
