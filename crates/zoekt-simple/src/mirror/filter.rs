//! Go gitindex.Filter: include/exclude regexps over repository names.

use zoekt_query::{GoRegex, MatchOutcome, SyntaxError};

#[derive(Debug, Clone)]
pub(crate) struct Filter {
    include: NamePattern,
    exclude: NamePattern,
}

#[derive(Debug, Clone)]
pub(crate) enum NamePattern {
    Regex(GoRegex),
    Unset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Admission {
    Admitted,
    Rejected,
}

#[derive(Debug, thiserror::Error)]
pub enum FilterError {
    #[error(transparent)]
    Include(SyntaxError),
    #[error(transparent)]
    Exclude(SyntaxError),
}

impl Filter {
    /// An empty pattern is unset (matches nothing for exclude, everything
    /// for include).
    pub(crate) fn new(include: &str, exclude: &str) -> Result<Filter, FilterError> {
        let include = if include.is_empty() {
            NamePattern::Unset
        } else {
            NamePattern::Regex(include.parse().map_err(FilterError::Include)?)
        };
        let exclude = if exclude.is_empty() {
            NamePattern::Unset
        } else {
            NamePattern::Regex(exclude.parse().map_err(FilterError::Exclude)?)
        };
        Ok(Filter { include, exclude })
    }

    /// Admitted when the name matches the include pattern (if set) and does
    /// not match the exclude pattern (if set).
    pub(crate) fn include(&self, name: &str) -> Admission {
        if let NamePattern::Regex(include) = &self.include
            && include.is_match(name.as_bytes()) == MatchOutcome::Unmatched
        {
            return Admission::Rejected;
        }
        if let NamePattern::Regex(exclude) = &self.exclude
            && exclude.is_match(name.as_bytes()) == MatchOutcome::Matched
        {
            return Admission::Rejected;
        }
        Admission::Admitted
    }
}
