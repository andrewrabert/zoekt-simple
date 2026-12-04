//! Branch filters (Go `query.Branch`).

use std::fmt::{self, Display, Formatter};

use crate::quote::GoQuoted;

/// Limits search to branches matching the pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    pub pattern: String,
    pub matching: BranchMatch,
}

/// How the pattern is compared with branch names (Go `Branch.Exact`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchMatch {
    /// The branch name contains the pattern.
    Substring,
    /// The branch name equals the pattern.
    Exact,
}

impl Display for Branch {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self.matching {
            BranchMatch::Exact => write!(f, "branch={}", GoQuoted(&self.pattern)),
            BranchMatch::Substring => write!(f, "branch:{}", GoQuoted(&self.pattern)),
        }
    }
}
