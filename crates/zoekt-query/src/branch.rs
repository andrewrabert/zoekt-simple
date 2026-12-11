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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displays_substring_branch_with_colon() {
        let branch = Branch {
            pattern: "main".to_owned(),
            matching: BranchMatch::Substring,
        };
        assert_eq!(branch.to_string(), r#"branch:"main""#);
    }

    #[test]
    fn displays_exact_branch_with_equals() {
        let branch = Branch {
            pattern: "release/v1".to_owned(),
            matching: BranchMatch::Exact,
        };
        assert_eq!(branch.to_string(), r#"branch="release/v1""#);
    }

    #[test]
    fn quotes_special_characters_in_pattern() {
        let branch = Branch {
            pattern: "a\"b".to_owned(),
            matching: BranchMatch::Substring,
        };
        assert_eq!(branch.to_string(), r#"branch:"a\"b""#);
    }
}
