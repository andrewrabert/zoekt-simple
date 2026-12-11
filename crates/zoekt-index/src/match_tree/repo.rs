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

#[cfg(test)]
mod tests {
    use super::*;

    use crate::match_tree::tests::{document, shard};

    fn two_documents() -> (tempfile::TempDir, Shard) {
        shard(vec![
            document("a.txt", "first\n", &["main"]),
            document("b.txt", "second\n", &["main"]),
        ])
    }

    #[test]
    fn selected_repository_yields_all_its_documents() {
        let (_dir, shard) = two_documents();
        let mut tree = RepoMatchTree::new(&shard, vec![RepoSelection::Selected]);
        assert_eq!(tree.next_doc(), NextDoc::At(DocId(0)));
        tree.prepare(DocId(0));
        assert_eq!(tree.next_doc(), NextDoc::At(DocId(1)));
        tree.prepare(DocId(1));
        assert_eq!(tree.next_doc(), NextDoc::End);
        assert_eq!(tree.matches(DocId(1)), MatchState::Found);
    }

    #[test]
    fn rejected_repository_yields_no_documents() {
        let (_dir, shard) = two_documents();
        let tree = RepoMatchTree::new(&shard, vec![RepoSelection::Rejected]);
        assert_eq!(tree.next_doc(), NextDoc::End);
        assert_eq!(tree.matches(DocId(0)), MatchState::NotFound);
    }

    #[test]
    fn repository_missing_from_the_selection_is_not_wanted() {
        let (_dir, shard) = two_documents();
        let tree = RepoMatchTree::new(&shard, Vec::new());
        assert_eq!(tree.next_doc(), NextDoc::End);
        assert_eq!(tree.matches(DocId(0)), MatchState::NotFound);
    }
}
