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

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(include: &str, exclude: &str) -> Filter {
        Filter::new(include, exclude).expect("valid patterns")
    }

    #[test]
    fn unset_patterns_admit_every_name() {
        let filter = filter("", "");
        assert_eq!(filter.include("anything"), Admission::Admitted);
        assert_eq!(filter.include(""), Admission::Admitted);
    }

    #[test]
    fn include_pattern_admits_only_matching_names() {
        let filter = filter("^acme/", "");
        assert_eq!(filter.include("acme/widget"), Admission::Admitted);
        assert_eq!(filter.include("other/acme/widget"), Admission::Rejected);
    }

    #[test]
    fn include_pattern_matches_anywhere_unless_anchored() {
        let filter = filter("wid", "");
        assert_eq!(filter.include("acme/widget"), Admission::Admitted);
    }

    #[test]
    fn exclude_pattern_rejects_matching_names() {
        let filter = filter("", "-archive$");
        assert_eq!(filter.include("acme/old-archive"), Admission::Rejected);
        assert_eq!(filter.include("acme/archive-tool"), Admission::Admitted);
    }

    #[test]
    fn exclude_wins_over_include() {
        let filter = filter("^acme/", "secret");
        assert_eq!(filter.include("acme/secret-sauce"), Admission::Rejected);
        assert_eq!(filter.include("acme/public"), Admission::Admitted);
        assert_eq!(filter.include("other/public"), Admission::Rejected);
    }

    #[test]
    fn invalid_include_pattern_is_an_include_error() {
        assert!(matches!(
            Filter::new("(unclosed", ""),
            Err(FilterError::Include(_))
        ));
    }

    #[test]
    fn invalid_exclude_pattern_is_an_exclude_error() {
        assert!(matches!(
            Filter::new("ok", "[z-a]"),
            Err(FilterError::Exclude(_))
        ));
    }
}
