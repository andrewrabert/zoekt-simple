//! Go's repository docMatchTrees (Repo, RepoRegexp, RepoSet, RepoIDs,
//! RawConfig, Meta): documents whose repository is wanted.

use crate::corpus::DocId;
use crate::eval::simplify::RepoSelection;
use crate::match_tree::MatchState;
use crate::match_tree::cursor::{DocCursor, NextDoc};
use crate::match_tree::known::Decision;
use crate::shard::data::Shard;

#[derive(Debug)]
pub(crate) struct RepoMatchTree<'s> {
    shard: &'s Shard,
    /// Whether each repository of the shard is wanted.
    wanted: Vec<RepoSelection>,
    cursor: DocCursor,
}

impl<'s> RepoMatchTree<'s> {
    pub(crate) fn new(shard: &'s Shard, wanted: Vec<RepoSelection>) -> RepoMatchTree<'s> {
        RepoMatchTree {
            shard,
            wanted,
            cursor: DocCursor::default(),
        }
    }

    pub(crate) fn next_doc(&self) -> NextDoc {
        self.cursor
            .scan(self.shard.num_docs(), |doc| self.decide(doc))
    }

    pub(crate) fn prepare(&mut self, doc: DocId) {
        self.cursor = DocCursor::At(doc);
    }

    pub(crate) fn matches(&self, doc: DocId) -> MatchState {
        match self.decide(doc) {
            Decision::Found => MatchState::Found,
            Decision::NotFound => MatchState::NotFound,
        }
    }

    /// A repository index past the list is not wanted (Go's Meta tree; the
    /// others index unchecked).
    fn decide(&self, doc: DocId) -> Decision {
        match self
            .wanted
            .get(usize::from(self.shard.doc_repo_index(doc).0))
        {
            Some(RepoSelection::Selected) => Decision::Found,
            Some(RepoSelection::Rejected) | None => Decision::NotFound,
        }
    }
}
