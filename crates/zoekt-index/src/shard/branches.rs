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

#[cfg(test)]
mod tests {
    use super::*;

    use crate::repository::CommitId;

    fn branches(names: &[&str]) -> Vec<RepositoryBranch> {
        names
            .iter()
            .map(|name| RepositoryBranch {
                name: BranchName((*name).to_owned()),
                version: CommitId("abc".to_owned()),
            })
            .collect()
    }

    #[test]
    fn gives_branch_j_bit_j() {
        let repo = RepoBranches::from(branches(&["main", "dev", "release"]).as_slice());
        let mut by_name: Vec<(String, u64)> = repo
            .iter()
            .map(|(name, mask)| (name.0.clone(), mask.0))
            .collect();
        by_name.sort();
        assert_eq!(
            by_name,
            [
                ("dev".to_owned(), 2),
                ("main".to_owned(), 1),
                ("release".to_owned(), 4)
            ]
        );
        assert_eq!(
            repo.name(BranchMask(4)),
            BranchNameLookup::Known(&BranchName("release".to_owned()))
        );
    }

    #[test]
    fn unknown_or_combined_masks_have_no_name() {
        let repo = RepoBranches::from(branches(&["main", "dev"]).as_slice());
        assert_eq!(repo.name(BranchMask(3)), BranchNameLookup::Unknown);
        assert_eq!(repo.name(BranchMask(8)), BranchNameLookup::Unknown);
    }

    #[test]
    fn branches_past_bit_63_get_an_empty_mask() {
        let names: Vec<String> = (0..66).map(|index| format!("b{index}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let repo = RepoBranches::from(branches(&names).as_slice());
        let mask_of = |name: &str| {
            repo.iter()
                .find(|(branch, _)| branch.0 == name)
                .map(|(_, mask)| mask)
        };
        assert_eq!(mask_of("b63"), Some(BranchMask(1 << 63)));
        assert_eq!(mask_of("b64"), Some(BranchMask(0)));
        assert_eq!(mask_of("b65"), Some(BranchMask(0)));
    }

    #[test]
    fn no_branches_know_no_names() {
        let repo = RepoBranches::from(&[][..]);
        assert_eq!(repo.iter().count(), 0);
        assert_eq!(repo.name(BranchMask(1)), BranchNameLookup::Unknown);
    }
}
