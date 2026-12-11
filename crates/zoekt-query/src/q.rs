//! The query tree (Go `query.Q` and its implementations).

use std::fmt::{self, Display, Formatter};

use crate::branch::Branch;
use crate::case::CaseMode;
use crate::repo::{Meta, RawConfig, Repo, RepoIds, RepoSet};
use crate::result_type::{Type, TypeChild};
use crate::text::{RegexpQuery, Substring, TextQuery};

/// A possibly hierarchical search query.
#[derive(Clone, Debug)]
pub enum Q {
    Const(Const),
    Substring(Substring),
    Regexp(RegexpQuery),
    Symbol(TextQuery),
    Language(zoekt_lang::Language),
    Repo(Repo),
    RepoIds(RepoIds),
    RepoSet(RepoSet),
    Branch(Branch),
    RawConfig(RawConfig),
    Meta(Meta),
    Type(Type),
    Case(CaseMode),
    /// Parse-time only: shields an explicitly cased list from an outer `case:`; `map` does not descend into it, and `FromStr for Q` strips it.
    CaseScope(Box<Q>),
    OrOperator,
    And(Vec<Q>),
    Or(Vec<Q>),
    Not(Box<Q>),
}

/// Go `query.Const`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Const {
    MatchAll,
    MatchNothing,
}

/// What `Q::visit_atoms` visits: an atom, or the absent child of an unbound `type:` (Go's nil).
#[derive(Clone, Copy, Debug)]
pub enum Atom<'q> {
    Query(&'q Q),
    UnboundTypeChild,
}

impl Q {
    /// Go `query.Map`: rebuilds the tree bottom-up, applying `f` to every node after its children.
    /// `f` is not called for the absent child of an unbound `type:` (Go passes it nil).
    pub fn map(self, f: &mut impl FnMut(Q) -> Q) -> Q {
        let q = match self {
            Q::And(children) => Q::And(
                children
                    .into_iter()
                    .map(|child| child.map(&mut *f))
                    .collect(),
            ),
            Q::Or(children) => Q::Or(
                children
                    .into_iter()
                    .map(|child| child.map(&mut *f))
                    .collect(),
            ),
            Q::Not(child) => Q::Not(Box::new(child.map(f))),
            Q::Type(Type {
                kind,
                child: TypeChild::Bound(child),
            }) => Q::Type(Type {
                kind,
                child: TypeChild::Bound(Box::new(child.map(f))),
            }),
            q => q,
        };
        f(q)
    }

    /// `Q::map` with a fallible `f`; stops at the first error.
    pub fn try_map<E>(self, f: &mut impl FnMut(Q) -> Result<Q, E>) -> Result<Q, E> {
        let q = match self {
            Q::And(children) => Q::And(
                children
                    .into_iter()
                    .map(|child| child.try_map(&mut *f))
                    .collect::<Result<_, E>>()?,
            ),
            Q::Or(children) => Q::Or(
                children
                    .into_iter()
                    .map(|child| child.try_map(&mut *f))
                    .collect::<Result<_, E>>()?,
            ),
            Q::Not(child) => Q::Not(Box::new(child.try_map(f)?)),
            Q::Type(Type {
                kind,
                child: TypeChild::Bound(child),
            }) => Q::Type(Type {
                kind,
                child: TypeChild::Bound(Box::new(child.try_map(f)?)),
            }),
            q => q,
        };
        f(q)
    }

    /// Go `query.VisitAtoms`: visits every atom (any node other than and, or, not and type), in order.
    pub fn visit_atoms(&self, visit: &mut impl FnMut(Atom<'_>)) {
        match self {
            Q::And(children) | Q::Or(children) => {
                for child in children {
                    child.visit_atoms(visit);
                }
            }
            Q::Not(child) => child.visit_atoms(visit),
            Q::Type(Type {
                child: TypeChild::Bound(child),
                ..
            }) => child.visit_atoms(visit),
            Q::Type(Type {
                child: TypeChild::Unbound,
                ..
            }) => visit(Atom::UnboundTypeChild),
            atom => visit(Atom::Query(atom)),
        }
    }
}

impl From<TextQuery> for Q {
    fn from(text: TextQuery) -> Q {
        match text {
            TextQuery::Substring(substring) => Q::Substring(substring),
            TextQuery::Regexp(regexp) => Q::Regexp(regexp),
        }
    }
}

impl Display for Q {
    /// Go `Q.String()`.
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Q::Const(Const::MatchAll) => f.write_str("TRUE"),
            Q::Const(Const::MatchNothing) => f.write_str("FALSE"),
            Q::Substring(substring) => substring.fmt(f),
            Q::Regexp(regexp) => regexp.fmt(f),
            Q::Symbol(text) => write!(f, "sym:{text}"),
            Q::Language(language) => write!(f, "lang:{}", language.as_str()),
            Q::Repo(repo) => repo.fmt(f),
            Q::RepoIds(ids) => ids.fmt(f),
            Q::RepoSet(set) => set.fmt(f),
            Q::Branch(branch) => branch.fmt(f),
            Q::RawConfig(config) => config.fmt(f),
            Q::Meta(meta) => meta.fmt(f),
            Q::Type(typ) => typ.fmt(f),
            Q::Case(mode) => write!(f, "case:{mode}"),
            Q::CaseScope(child) => child.fmt(f),
            Q::OrOperator => f.write_str("orOp"),
            Q::And(children) => Q::write_list(f, "and", children),
            Q::Or(children) => Q::write_list(f, "or", children),
            Q::Not(child) => write!(f, "(not {child})"),
        }
    }
}

impl Q {
    /// Go's `(and a b)` / `(or a b)`, which is `(and )` with no children.
    fn write_list(f: &mut Formatter<'_>, op: &str, children: &[Q]) -> fmt::Result {
        write!(f, "({op} ")?;
        for (i, child) in children.iter().enumerate() {
            if i > 0 {
                f.write_str(" ")?;
            }
            child.fmt(f)?;
        }
        f.write_str(")")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::branch::BranchMatch;
    use crate::repo::{RawConfig, RepoId};
    use crate::result_type::ResultType;
    use crate::text::{Case, Scope};

    fn substring(pattern: &str) -> Q {
        Q::Substring(Substring {
            pattern: pattern.to_owned(),
            case: Case::Insensitive,
            scope: Scope::Any,
        })
    }

    #[test]
    fn displays_constants_as_go_booleans() {
        assert_eq!(Q::Const(Const::MatchAll).to_string(), "TRUE");
        assert_eq!(Q::Const(Const::MatchNothing).to_string(), "FALSE");
    }

    #[test]
    fn displays_and_or_not_lists() {
        let q = Q::And(vec![
            substring("a"),
            Q::Or(vec![substring("b"), Q::Not(Box::new(substring("c")))]),
        ]);
        assert_eq!(
            q.to_string(),
            r#"(and substr:"a" (or substr:"b" (not substr:"c")))"#
        );
    }

    #[test]
    fn displays_empty_lists_with_trailing_space() {
        assert_eq!(Q::And(vec![]).to_string(), "(and )");
        assert_eq!(Q::Or(vec![]).to_string(), "(or )");
    }

    #[test]
    fn displays_directives_and_filters() {
        assert_eq!(Q::Case(CaseMode::Yes).to_string(), "case:yes");
        assert_eq!(Q::OrOperator.to_string(), "orOp");
        assert_eq!(
            Q::RawConfig(RawConfig::NoForks).to_string(),
            "rawConfig:RcNoForks"
        );
        assert_eq!(
            Q::Branch(Branch {
                pattern: "dev".to_owned(),
                matching: BranchMatch::Exact,
            })
            .to_string(),
            r#"branch="dev""#
        );
        assert_eq!(
            Q::RepoIds([RepoId::from(7)].into_iter().collect()).to_string(),
            "(repoids repoid={7})"
        );
        assert_eq!(
            Q::RepoSet(["b".to_owned(), "a".to_owned()].into_iter().collect()).to_string(),
            "(reposet a b)"
        );
    }

    #[test]
    fn displays_symbol_with_its_text_atom() {
        let q = Q::Symbol(TextQuery::Substring(Substring {
            pattern: "Foo".to_owned(),
            case: Case::Sensitive,
            scope: Scope::Any,
        }));
        assert_eq!(q.to_string(), r#"sym:case_substr:"Foo""#);
    }

    #[test]
    fn displays_language_by_canonical_name() {
        let q: Q = "lang:go".parse().unwrap();
        assert!(matches!(q, Q::Language(_)));
        assert_eq!(q.to_string(), "lang:Go");
    }

    #[test]
    fn displays_case_scope_as_its_child() {
        assert_eq!(
            Q::CaseScope(Box::new(substring("x"))).to_string(),
            r#"substr:"x""#
        );
    }

    #[test]
    fn converts_text_query_into_matching_variant() {
        let substring_q = Q::from(TextQuery::Substring(Substring {
            pattern: "x".to_owned(),
            case: Case::Insensitive,
            scope: Scope::Content,
        }));
        assert!(
            matches!(substring_q, Q::Substring(Substring { ref pattern, scope: Scope::Content, .. }) if pattern == "x")
        );

        let TextQuery::Regexp(regexp) = TextQuery::parse("a.b", Scope::Any).unwrap() else {
            panic!("a.b is not a literal");
        };
        assert!(matches!(Q::from(TextQuery::Regexp(regexp)), Q::Regexp(_)));
    }

    #[test]
    fn map_visits_children_before_parents() {
        let q = Q::And(vec![
            substring("a"),
            Q::Not(Box::new(substring("b"))),
            Q::Type(Type {
                kind: ResultType::Repo,
                child: TypeChild::Bound(Box::new(substring("c"))),
            }),
        ]);
        let mut order = Vec::new();
        q.map(&mut |q| {
            order.push(q.to_string());
            q
        });
        assert_eq!(
            order,
            [
                r#"substr:"a""#,
                r#"substr:"b""#,
                r#"(not substr:"b")"#,
                r#"substr:"c""#,
                r#"(type:repo substr:"c")"#,
                r#"(and substr:"a" (not substr:"b") (type:repo substr:"c"))"#,
            ]
        );
    }

    #[test]
    fn map_rebuilds_tree_from_replacements() {
        let q = Q::Or(vec![substring("a"), substring("b")]);
        let mapped = q.map(&mut |q| match q {
            Q::Substring(s) if s.pattern == "a" => Q::Const(Const::MatchAll),
            q => q,
        });
        assert_eq!(mapped.to_string(), r#"(or TRUE substr:"b")"#);
    }

    #[test]
    fn map_does_not_descend_into_case_scope() {
        let q = Q::And(vec![Q::CaseScope(Box::new(substring("a")))]);
        let mut seen = Vec::new();
        q.map(&mut |q| {
            seen.push(q.to_string());
            q
        });
        assert_eq!(seen, [r#"substr:"a""#, r#"(and substr:"a")"#]);
    }

    #[test]
    fn map_calls_f_once_for_unbound_type() {
        let q = Q::Type(Type {
            kind: ResultType::FileName,
            child: TypeChild::Unbound,
        });
        let mut calls = 0;
        q.map(&mut |q| {
            calls += 1;
            q
        });
        assert_eq!(calls, 1);
    }

    #[test]
    fn try_map_applies_fallible_rewrite() {
        let q = Q::Not(Box::new(substring("a")));
        let mapped: Result<Q, ()> = q.try_map(&mut |q| match q {
            Q::Substring(_) => Ok(Q::Const(Const::MatchNothing)),
            q => Ok(q),
        });
        assert_eq!(mapped.unwrap().to_string(), "(not FALSE)");
    }

    #[test]
    fn try_map_stops_at_first_error() {
        let q = Q::And(vec![substring("a"), substring("bad"), substring("c")]);
        let mut visited = Vec::new();
        let result = q.try_map(&mut |q| match q {
            Q::Substring(s) if s.pattern == "bad" => Err("bad atom"),
            q => {
                visited.push(q.to_string());
                Ok(q)
            }
        });
        assert_eq!(result.unwrap_err(), "bad atom");
        assert_eq!(visited, [r#"substr:"a""#]);
    }

    #[test]
    fn try_map_descends_into_or_and_bound_type() {
        let q = Q::Or(vec![Q::Type(Type {
            kind: ResultType::Repo,
            child: TypeChild::Bound(Box::new(substring("bad"))),
        })]);
        let result = q.try_map(&mut |q| match q {
            Q::Substring(_) => Err(()),
            q => Ok(q),
        });
        assert!(result.is_err());
    }

    #[test]
    fn visit_atoms_visits_leaves_in_order() {
        let q = Q::And(vec![
            substring("a"),
            Q::Or(vec![
                Q::Not(Box::new(substring("b"))),
                Q::Case(CaseMode::No),
            ]),
            Q::Type(Type {
                kind: ResultType::Repo,
                child: TypeChild::Bound(Box::new(substring("c"))),
            }),
        ]);
        let mut atoms = Vec::new();
        q.visit_atoms(&mut |atom| match atom {
            Atom::Query(q) => atoms.push(q.to_string()),
            Atom::UnboundTypeChild => atoms.push("nil".to_owned()),
        });
        assert_eq!(
            atoms,
            [r#"substr:"a""#, r#"substr:"b""#, "case:no", r#"substr:"c""#]
        );
    }

    #[test]
    fn visit_atoms_reports_unbound_type_child() {
        let q = Q::Not(Box::new(Q::Type(Type {
            kind: ResultType::Repo,
            child: TypeChild::Unbound,
        })));
        let mut unbound = 0;
        q.visit_atoms(&mut |atom| {
            if let Atom::UnboundTypeChild = atom {
                unbound += 1;
            }
        });
        assert_eq!(unbound, 1);
    }

    #[test]
    fn visit_atoms_treats_case_scope_as_atom() {
        let q = Q::CaseScope(Box::new(Q::And(vec![substring("a"), substring("b")])));
        let mut atoms = 0;
        q.visit_atoms(&mut |_| atoms += 1);
        assert_eq!(atoms, 1);
    }
}
