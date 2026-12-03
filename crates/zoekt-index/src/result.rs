//! The result of a search (Go `zoekt.SearchResult`).

use crate::file_match::FileMatch;
use crate::go_vec::GoVec;
use crate::repository::{FileUrlTemplate, LineFragmentTemplate, RepoName};
use crate::stats::Stats;

#[derive(Debug, Clone, Default)]
pub struct SearchResult {
    pub stats: Stats,
    pub files: GoVec<FileMatch>,
    pub repo_urls: std::collections::BTreeMap<RepoName, FileUrlTemplate>,
    pub line_fragments: std::collections::BTreeMap<RepoName, LineFragmentTemplate>,
}
