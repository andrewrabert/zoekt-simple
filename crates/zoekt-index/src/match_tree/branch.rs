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
