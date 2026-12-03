//! The order of documents in a shard (Go index rank / sortDocuments).

use std::cmp::Ordering;

use crate::document::{DocumentContent, ShardDocument};

/// Index-time rank of a document: smaller sorts earlier. Earlier documents
/// get a boost at query time and are searched first.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DocRank([f64; 9]);

impl DocRank {
    /// Skipped documents last, then generated, vendored and test files, then
    /// short names, many symbols, short content, many branches, and finally
    /// the original order.
    pub(crate) fn of(document: &ShardDocument, original_index: usize) -> DocRank {
        // Maps [0, inf) to [0, 1) monotonically.
        let squash = |count: usize| {
            let x = count as f64;
            x / (1.0 + x)
        };
        let flag = |set: bool| if set { 1.0 } else { 0.0 };
        let (skipped, content_len) = match &document.document.content {
            DocumentContent::Bytes(bytes) => (0.0, bytes.len()),
            DocumentContent::Skipped(_) => (1.0, 0),
        };
        DocRank([
            skipped,
            flag(document.origin == zoekt_lang::CodeOrigin::Generated),
            flag(document.traits.vendoring() == zoekt_lang::Vendoring::Vendored),
            flag(document.traits.test() == zoekt_lang::TestFile::Test),
            squash(document.document.name.as_bytes().len()),
            1.0 - squash(document.symbols.len()),
            squash(content_len),
            1.0 - squash(document.document.branches.len()),
            squash(original_index),
        ])
    }
}

impl PartialEq for DocRank {
    fn eq(&self, other: &DocRank) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for DocRank {}

impl PartialOrd for DocRank {
    fn partial_cmp(&self, other: &DocRank) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for DocRank {
    /// Lexicographic with Go's < and > on each component.
    fn cmp(&self, other: &DocRank) -> Ordering {
        for (left, right) in self.0.iter().zip(other.0.iter()) {
            if left < right {
                return Ordering::Less;
            }
            if left > right {
                return Ordering::Greater;
            }
        }
        Ordering::Equal
    }
}
