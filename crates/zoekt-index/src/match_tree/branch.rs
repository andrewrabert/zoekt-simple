//! Go branchQueryMatchTree: documents on a branch matching the query.

use crate::corpus::DocId;
use crate::match_tree::MatchState;
use crate::match_tree::cursor::{DocCursor, NextDoc};
use crate::match_tree::known::Decision;
use crate::shard::branches::BranchMask;
use crate::shard::data::Shard;

#[derive(Debug)]
pub(crate) struct BranchMatchTree<'s> {
    shard: &'s Shard,
    /// The wanted branches of each repository of the shard.
    masks: Vec<BranchMask>,
    cursor: DocCursor,
}

impl<'s> BranchMatchTree<'s> {
    /// "HEAD" is the first branch of every repository. Otherwise every
    /// branch whose name contains the pattern (or equals it, for an exact
    /// match).
    pub(crate) fn new(shard: &'s Shard, branch: &zoekt_query::Branch) -> BranchMatchTree<'s> {
        let masks = shard
            .repos()
            .iter()
            .map(|repo| {
                if branch.pattern == "HEAD" {
                    return BranchMask(1);
                }
                let bits = repo
                    .branches()
                    .iter()
                    .filter(|(name, _)| match branch.matching {
                        zoekt_query::BranchMatch::Exact => name.0 == branch.pattern,
                        zoekt_query::BranchMatch::Substring => {
                            name.0.contains(branch.pattern.as_str())
                        }
                    })
                    .fold(0u64, |bits, (_, mask)| bits | mask.0);
                BranchMask(bits)
            })
            .collect();
        BranchMatchTree {
            shard,
            masks,
            cursor: DocCursor::default(),
        }
    }

    pub(crate) fn next_doc(&self) -> NextDoc {
        self.cursor.scan(self.shard.num_docs(), |doc| {
            if self.mask_of(doc).0 != 0 {
                Decision::Found
            } else {
                Decision::NotFound
            }
        })
    }

    pub(crate) fn prepare(&mut self, doc: DocId) {
        self.cursor = DocCursor::At(doc);
    }

    /// The prepared document's branches that match the query.
    pub(crate) fn current_mask(&self) -> BranchMask {
        self.mask_of(self.cursor.current())
    }

    pub(crate) fn matches(&self) -> MatchState {
        if self.current_mask().0 != 0 {
            MatchState::Found
        } else {
            MatchState::NotFound
        }
    }

    /// The document's branches that its repository wants; Go indexes the
    /// masks unchecked.
    fn mask_of(&self, doc: DocId) -> BranchMask {
        let wanted = self.masks[usize::from(self.shard.doc_repo_index(doc).0)];
        BranchMask(self.shard.branch_mask(doc).0 & wanted.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use zoekt_query::{Branch, BranchMatch};

    use crate::match_tree::tests::{document, shard};

    /// Documents on main only, on main and dev, and on dev only; main is
    /// the first branch (bit 1), dev the second (bit 2).
    fn branched() -> (tempfile::TempDir, Shard) {
        shard(vec![
            document("a.txt", "on main\n", &["main"]),
            document("b.txt", "on both\n", &["main", "dev"]),
            document("c.txt", "on dev\n", &["dev"]),
        ])
    }

    fn branch(pattern: &str, matching: BranchMatch) -> Branch {
        Branch {
            pattern: pattern.to_owned(),
            matching,
        }
    }

    #[test]
    fn walks_the_documents_on_the_branch() {
        let (_dir, shard) = branched();
        let mut tree = BranchMatchTree::new(&shard, &branch("dev", BranchMatch::Exact));
        assert_eq!(tree.next_doc(), NextDoc::At(DocId(1)));
        tree.prepare(DocId(1));
        assert_eq!(tree.next_doc(), NextDoc::At(DocId(2)));
        tree.prepare(DocId(2));
        assert_eq!(tree.next_doc(), NextDoc::End);
    }

    #[test]
    fn exact_branch_requires_the_whole_name() {
        let (_dir, shard) = branched();
        let mut tree = BranchMatchTree::new(&shard, &branch("ma", BranchMatch::Exact));
        assert_eq!(tree.next_doc(), NextDoc::End);
        tree.prepare(DocId(0));
        assert_eq!(tree.matches(), MatchState::NotFound);
    }

    #[test]
    fn substring_branch_matches_names_containing_it() {
        let (_dir, shard) = branched();
        let mut tree = BranchMatchTree::new(&shard, &branch("ma", BranchMatch::Substring));
        tree.prepare(DocId(1));
        assert_eq!(tree.matches(), MatchState::Found);
        assert_eq!(tree.current_mask(), BranchMask(0b01));
        tree.prepare(DocId(2));
        assert_eq!(tree.matches(), MatchState::NotFound);
        assert_eq!(tree.current_mask(), BranchMask(0));
    }

    #[test]
    fn mask_holds_every_matching_branch_of_the_document() {
        let (_dir, shard) = branched();
        let mut tree = BranchMatchTree::new(&shard, &branch("", BranchMatch::Substring));
        tree.prepare(DocId(1));
        assert_eq!(tree.current_mask(), BranchMask(0b11));
        tree.prepare(DocId(2));
        assert_eq!(tree.current_mask(), BranchMask(0b10));
    }

    #[test]
    fn head_is_the_first_branch_of_the_repository() {
        let (_dir, shard) = branched();
        let mut tree = BranchMatchTree::new(&shard, &branch("HEAD", BranchMatch::Exact));
        assert_eq!(tree.next_doc(), NextDoc::At(DocId(0)));
        tree.prepare(DocId(1));
        assert_eq!(tree.current_mask(), BranchMask(0b01));
        assert_eq!(tree.next_doc(), NextDoc::End);
        tree.prepare(DocId(2));
        assert_eq!(tree.matches(), MatchState::NotFound);
    }

    #[test]
    fn unprepared_tree_reports_the_first_document() {
        let (_dir, shard) = branched();
        let tree = BranchMatchTree::new(&shard, &branch("main", BranchMatch::Exact));
        assert_eq!(tree.current_mask(), BranchMask(0b01));
    }
}
