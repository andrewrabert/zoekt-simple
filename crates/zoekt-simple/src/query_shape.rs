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
