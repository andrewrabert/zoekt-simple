//! Branch bit masks and sub-repository indices (Go branchIDs / branchNames).

use std::collections::HashMap;

use crate::repository::{BranchName, RepositoryBranch};

/// The branches a document is on, one bit per branch of the repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct BranchMask(pub(crate) u64);

/// A position in the sorted sub-repository paths of a shard ("" first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(crate) struct SubRepoIndex(pub(crate) u32);

/// The branches of a repository by name and by mask.
#[derive(Debug, Clone, Default)]
pub(crate) struct RepoBranches {
    by_name: HashMap<BranchName, BranchMask>,
    by_mask: HashMap<BranchMask, BranchName>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BranchNameLookup<'a> {
    Known(&'a BranchName),
    Unknown,
}

impl RepoBranches {
    pub(crate) fn name(&self, mask: BranchMask) -> BranchNameLookup<'_> {
        self.by_mask
            .get(&mask)
            .map_or(BranchNameLookup::Unknown, BranchNameLookup::Known)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&BranchName, BranchMask)> {
        self.by_name.iter().map(|(name, &mask)| (name, mask))
    }
}

impl From<&[RepositoryBranch]> for RepoBranches {
    /// Branch j gets bit j; Go's shift gives 0 past bit 63.
    fn from(branches: &[RepositoryBranch]) -> RepoBranches {
        let mut by_name = HashMap::with_capacity(branches.len());
        let mut by_mask = HashMap::with_capacity(branches.len());
        for (index, branch) in branches.iter().enumerate() {
            let mask = BranchMask(
                u32::try_from(index)
                    .ok()
                    .and_then(|shift| 1u64.checked_shl(shift))
                    .unwrap_or(0),
            );
            by_name.insert(branch.name.clone(), mask);
            by_mask.insert(mask, branch.name.clone());
        }
        RepoBranches { by_name, by_mask }
    }
}
