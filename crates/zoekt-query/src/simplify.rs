//! Go `query.Simplify` and `query.ExpandFileContent`.

use regex_syntax::hir::HirKind;

use crate::q::{Const, Q};
use crate::result_type::{Type, TypeChild};
use crate::text::{RegexpQuery, Scope, Substring};

/// Whether a rewrite pass changed the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rewrite {
    Changed,
    Unchanged,
}

impl Q {
    /// Go `query.Simplify`: folds constants, then flattens nested and/or until nothing changes.
    pub fn simplify(self) -> Q {
        let mut q = self.eval_constants();
        loop {
            let (flat, rewrite) = q.flatten();
            q = flat;
            if rewrite == Rewrite::Unchanged {
                return q;
            }
        }
    }

    /// Go `query.ExpandFileContent`: a text atom matching file names and content becomes
    /// (or file_atom content_atom). Use as `q.map(&mut Q::expand_file_content)`.
    pub fn expand_file_content(self) -> Q {
        match self {
            Q::Substring(substring) if substring.scope == Scope::Any => Q::Or(vec![
                Q::Substring(Substring {
                    scope: Scope::FileName,
                    ..substring.clone()
                }),
                Q::Substring(Substring {
                    scope: Scope::Content,
                    ..substring
                }),
            ]),
            Q::Regexp(regexp) if regexp.scope == Scope::Any => Q::Or(vec![
                Q::Regexp(RegexpQuery {
                    scope: Scope::FileName,
                    ..regexp.clone()
                }),
                Q::Regexp(RegexpQuery {
                    scope: Scope::Content,
                    ..regexp
                }),
            ]),
            q => q,
        }
    }

    /// Go `evalConstants`.
    fn eval_constants(self) -> Q {
        match self {
            Q::And(children) => Q::eval_and_or(children, Const::MatchAll),
            Q::Or(children) => Q::eval_and_or(children, Const::MatchNothing),
            Q::Not(child) => match child.eval_constants() {
                Q::Const(Const::MatchAll) => Q::Const(Const::MatchNothing),
                Q::Const(Const::MatchNothing) => Q::Const(Const::MatchAll),
                child => Q::Not(Box::new(child)),
            },
            Q::Type(Type {
                kind,
                child: TypeChild::Bound(child),
            }) => match child.eval_constants() {
                // A constant child changes the result type when this is the root query; Go accepts
                // that so the constant folding applies everywhere else.
                Q::Const(constant) => Q::Const(constant),
                child => Q::Type(Type {
                    kind,
                    child: TypeChild::Bound(Box::new(child)),
                }),
            },
            Q::Substring(substring) if substring.pattern.is_empty() => Q::Const(Const::MatchAll),
            Q::Regexp(regexp) if matches!(regexp.regexp.to_hir().kind(), HirKind::Empty) => {
                Q::Const(Const::MatchAll)
            }
            Q::Branch(branch) if branch.pattern.is_empty() => Q::Const(Const::MatchAll),
            Q::RepoIds(ids) if ids.len() == 0 => Q::Const(Const::MatchNothing),
            Q::RepoSet(set) if set.len() == 0 => Q::Const(Const::MatchNothing),
            q => q,
        }
    }

    /// Go `evalAndOrConstants`: `neutral` is the constant that drops out (true for and, false for or);
    /// the other one decides the whole list.
    fn eval_and_or(children: Vec<Q>, neutral: Const) -> Q {
        let mut kept = Vec::with_capacity(children.len());
        for child in children {
            match child.map(&mut Q::eval_constants) {
                Q::Const(constant) if constant == neutral => {}
                Q::Const(constant) => return Q::Const(constant),
                child => kept.push(child),
            }
        }
        match (kept.is_empty(), neutral) {
            (true, _) => Q::Const(neutral),
            (false, Const::MatchAll) => Q::And(kept),
            (false, Const::MatchNothing) => Q::Or(kept),
        }
    }

    /// Go `flatten`: (and (and x y) z) => (and x y z), the same for or; a one-element list is its element.
    fn flatten(self) -> (Q, Rewrite) {
        match self {
            Q::And(children) => match <[Q; 1]>::try_from(children) {
                Ok([only]) => (only, Rewrite::Changed),
                Err(children) => {
                    let (flat, rewrite) = Q::flatten_list(children, |q| match q {
                        Q::And(children) => Ok(children),
                        q => Err(q),
                    });
                    (Q::And(flat), rewrite)
                }
            },
            Q::Or(children) => match <[Q; 1]>::try_from(children) {
                Ok([only]) => (only, Rewrite::Changed),
                Err(children) => {
                    let (flat, rewrite) = Q::flatten_list(children, |q| match q {
                        Q::Or(children) => Ok(children),
                        q => Err(q),
                    });
                    (Q::Or(flat), rewrite)
                }
            },
            Q::Not(child) => {
                let (child, rewrite) = child.flatten();
                (Q::Not(Box::new(child)), rewrite)
            }
            Q::Type(Type {
                kind,
                child: TypeChild::Bound(child),
            }) => {
                let (child, rewrite) = child.flatten();
                (
                    Q::Type(Type {
                        kind,
                        child: TypeChild::Bound(Box::new(child)),
                    }),
                    rewrite,
                )
            }
            q => (q, Rewrite::Unchanged),
        }
    }

    /// Go `flattenAndOr`: flattens each child, splicing in the children of those of the same
    /// kind (`same` returns them, or gives the query back).
    fn flatten_list(children: Vec<Q>, same: fn(Q) -> Result<Vec<Q>, Q>) -> (Vec<Q>, Rewrite) {
        let mut flat = Vec::with_capacity(children.len());
        let mut rewrite = Rewrite::Unchanged;
        for child in children {
            let (child, child_rewrite) = child.flatten();
            if child_rewrite == Rewrite::Changed {
                rewrite = Rewrite::Changed;
            }
            match same(child) {
                Ok(grandchildren) => {
                    rewrite = Rewrite::Changed;
                    flat.extend(grandchildren);
                }
                Err(child) => flat.push(child),
            }
        }
        (flat, rewrite)
    }
}
