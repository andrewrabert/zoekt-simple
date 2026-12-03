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
