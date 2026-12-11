use zoekt_query::{Atom, Q};

/// Whether a parsed query only filters repositories (Go isRepoOnlyQuery).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueryShape {
    RepoOnly,
    General,
}

impl From<&Q> for QueryShape {
    fn from(q: &Q) -> QueryShape {
        let mut shape = QueryShape::RepoOnly;
        q.visit_atoms(&mut |atom| {
            if !matches!(atom, Atom::Query(Q::Repo(_))) {
                shape = QueryShape::General;
            }
        });
        shape
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(query: &str) -> QueryShape {
        QueryShape::from(&query.parse::<Q>().unwrap())
    }

    #[test]
    fn repo_filters_alone_are_repo_only() {
        for query in ["r:core", "repo:github.com/org/", "r:a or r:b", "r:a r:b"] {
            assert_eq!(shape(query), QueryShape::RepoOnly, "{query}");
        }
    }

    #[test]
    fn any_content_or_file_filter_is_general() {
        for query in [
            "needle",
            "r:core needle",
            "r:core f:main.go",
            "r:core lang:go",
            "sym:Foo",
        ] {
            assert_eq!(shape(query), QueryShape::General, "{query}");
        }
    }

    #[test]
    fn a_negated_repo_filter_is_still_repo_only() {
        assert_eq!(shape("-r:vendor"), QueryShape::RepoOnly);
    }
}
