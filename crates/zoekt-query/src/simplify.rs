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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::branch::{Branch, BranchMatch};
    use crate::repo::{RepoIds, RepoSet};
    use crate::result_type::ResultType;
    use crate::text::{Case, TextQuery};

    fn substring(pattern: &str) -> Q {
        Q::Substring(Substring {
            pattern: pattern.to_owned(),
            case: Case::Insensitive,
            scope: Scope::Any,
        })
    }

    #[test]
    fn drops_match_all_from_and() {
        let q = Q::And(vec![
            Q::Const(Const::MatchAll),
            substring("a"),
            substring("b"),
        ]);
        assert_eq!(q.simplify().to_string(), r#"(and substr:"a" substr:"b")"#);
    }

    #[test]
    fn match_nothing_decides_and() {
        let q = Q::And(vec![substring("a"), Q::Const(Const::MatchNothing)]);
        assert_eq!(q.simplify().to_string(), "FALSE");
    }

    #[test]
    fn drops_match_nothing_from_or() {
        let q = Q::Or(vec![
            Q::Const(Const::MatchNothing),
            substring("a"),
            substring("b"),
        ]);
        assert_eq!(q.simplify().to_string(), r#"(or substr:"a" substr:"b")"#);
    }

    #[test]
    fn match_all_decides_or() {
        let q = Q::Or(vec![substring("a"), Q::Const(Const::MatchAll)]);
        assert_eq!(q.simplify().to_string(), "TRUE");
    }

    #[test]
    fn empty_lists_become_their_neutral_constant() {
        assert_eq!(Q::And(vec![]).simplify().to_string(), "TRUE");
        assert_eq!(Q::Or(vec![]).simplify().to_string(), "FALSE");
        assert_eq!(
            Q::And(vec![Q::Const(Const::MatchAll)])
                .simplify()
                .to_string(),
            "TRUE"
        );
    }

    #[test]
    fn negates_constants() {
        assert_eq!(
            Q::Not(Box::new(Q::Const(Const::MatchAll)))
                .simplify()
                .to_string(),
            "FALSE"
        );
        assert_eq!(
            Q::Not(Box::new(Q::Or(vec![]))).simplify().to_string(),
            "TRUE"
        );
    }

    #[test]
    fn folds_constants_deep_in_the_tree() {
        let q = Q::And(vec![
            substring("a"),
            Q::Or(vec![substring("b"), Q::Not(Box::new(Q::And(vec![])))]),
        ]);
        assert_eq!(q.simplify().to_string(), r#"(and substr:"a" substr:"b")"#);
    }

    #[test]
    fn empty_atoms_fold_to_constants() {
        assert_eq!(substring("").simplify().to_string(), "TRUE");
        assert_eq!(
            Q::Branch(Branch {
                pattern: String::new(),
                matching: BranchMatch::Exact,
            })
            .simplify()
            .to_string(),
            "TRUE"
        );
        let empty_ids: RepoIds = std::iter::empty().collect();
        assert_eq!(Q::RepoIds(empty_ids).simplify().to_string(), "FALSE");
        assert_eq!(
            Q::RepoSet(RepoSet::default()).simplify().to_string(),
            "FALSE"
        );
    }

    #[test]
    fn empty_regexp_folds_to_match_all() {
        let TextQuery::Regexp(regexp) = TextQuery::parse("(?:)", Scope::Any).unwrap() else {
            panic!("(?:) is not a literal");
        };
        assert_eq!(Q::Regexp(regexp).simplify().to_string(), "TRUE");
    }

    #[test]
    fn type_over_constant_becomes_the_constant() {
        let q = Q::Type(Type {
            kind: ResultType::Repo,
            child: TypeChild::Bound(Box::new(Q::Or(vec![]))),
        });
        assert_eq!(q.simplify().to_string(), "FALSE");
    }

    #[test]
    fn unbound_type_is_left_alone() {
        let q = Q::Type(Type {
            kind: ResultType::Repo,
            child: TypeChild::Unbound,
        });
        assert_eq!(q.simplify().to_string(), "(type:repo %!s(<nil>))");
    }

    #[test]
    fn flattens_nested_lists_of_same_kind() {
        let q = Q::And(vec![
            Q::And(vec![
                substring("a"),
                Q::And(vec![substring("b"), substring("c")]),
            ]),
            substring("d"),
        ]);
        assert_eq!(
            q.simplify().to_string(),
            r#"(and substr:"a" substr:"b" substr:"c" substr:"d")"#
        );
        let q = Q::Or(vec![
            Q::Or(vec![substring("a"), substring("b")]),
            substring("c"),
        ]);
        assert_eq!(
            q.simplify().to_string(),
            r#"(or substr:"a" substr:"b" substr:"c")"#
        );
    }

    #[test]
    fn keeps_lists_of_different_kinds_nested() {
        let q = Q::And(vec![
            Q::Or(vec![substring("a"), substring("b")]),
            substring("c"),
        ]);
        assert_eq!(
            q.simplify().to_string(),
            r#"(and (or substr:"a" substr:"b") substr:"c")"#
        );
    }

    #[test]
    fn unwraps_single_element_lists() {
        let q = Q::Or(vec![Q::And(vec![Q::Not(Box::new(Q::Or(vec![
            substring("a"),
        ])))])]);
        assert_eq!(q.simplify().to_string(), r#"(not substr:"a")"#);
    }

    #[test]
    fn flattens_inside_type() {
        let q = Q::Type(Type {
            kind: ResultType::FileName,
            child: TypeChild::Bound(Box::new(Q::Or(vec![Q::And(vec![substring("a")])]))),
        });
        assert_eq!(q.simplify().to_string(), r#"(type:filename substr:"a")"#);
    }

    #[test]
    fn single_element_list_flatten_unwraps_once_and_reports_change() {
        let (q, rewrite) = Q::And(vec![Q::And(vec![substring("a")])]).flatten();
        assert_eq!(rewrite, Rewrite::Changed);
        assert_eq!(q.to_string(), r#"(and substr:"a")"#);
        let (_, rewrite) = substring("a").flatten();
        assert_eq!(rewrite, Rewrite::Unchanged);
    }

    #[test]
    fn expands_any_scope_substring_into_file_or_content() {
        assert_eq!(
            substring("x").expand_file_content().to_string(),
            r#"(or file_substr:"x" content_substr:"x")"#
        );
    }

    #[test]
    fn expands_any_scope_regexp_into_file_or_content() {
        let TextQuery::Regexp(regexp) = TextQuery::parse("a+", Scope::Any).unwrap() else {
            panic!("a+ is not a literal");
        };
        assert_eq!(
            Q::Regexp(regexp).expand_file_content().to_string(),
            r#"(or file_regex:"a+" regex:"a+")"#
        );
    }

    #[test]
    fn leaves_scoped_atoms_unexpanded() {
        let q = Q::Substring(Substring {
            pattern: "x".to_owned(),
            case: Case::Sensitive,
            scope: Scope::FileName,
        });
        assert_eq!(
            q.expand_file_content().to_string(),
            r#"case_file_substr:"x""#
        );
        assert_eq!(
            Q::Const(Const::MatchAll).expand_file_content().to_string(),
            "TRUE"
        );
    }

    #[test]
    fn expands_every_atom_when_mapped_over_a_tree() {
        let q = Q::Not(Box::new(substring("x")));
        assert_eq!(
            q.map(&mut Q::expand_file_content).to_string(),
            r#"(not (or file_substr:"x" content_substr:"x"))"#
        );
    }
}
