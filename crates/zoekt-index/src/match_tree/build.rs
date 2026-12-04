//! Go newMatchTree, newSubstringMatchTree, newSymbolRegexpMatchTree and
//! regexpToMatchTreeRecursive (index/matchtree.go, index/eval.go).

use std::sync::Arc;

use zoekt_query::{
    Case, Const, FlagState, Flags, Q, RegexpQuery, ResultType, Scope, Substring, TextQuery,
    TypeChild,
};

use crate::eval::candidate::SubstrPattern;
use crate::eval::error::{EvalError, MatchTreeError};
use crate::eval::simplify::RepoSelection;
use crate::file_match::MatchSite;
use crate::match_tree::branch::BranchMatchTree;
use crate::match_tree::cursor::DocCursor;
use crate::match_tree::language::LanguageMatchTree;
use crate::match_tree::no_match::NoMatchTree;
use crate::match_tree::regexp::RegexpMatchTree;
use crate::match_tree::repo::RepoMatchTree;
use crate::match_tree::substr::SubstrMatchTree;
use crate::match_tree::symbol::{SymbolPattern, SymbolRegexpMatchTree, SymbolSubstrMatchTree};
use crate::match_tree::word::{WordForm, WordMatchTree};
use crate::match_tree::{MatchTree, Node, NodeId};
use crate::repository::RepoMetadata;
use crate::shard::data::{Shard, ShardRepo};
use crate::shard::repo_flags::FlagMatch;

/// Patterns shorter than an ngram cannot use the ngram index.
const NGRAM_SIZE: usize = 3;

/// Whether an approximation matches exactly what the regexp matches, or a
/// superset of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Equivalence {
    Exact,
    Superset,
}

/// Whether all terms of an approximation match on a single line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineSpan {
    Single,
    Multi,
}

/// Go regexpToMatchTreeRecursive's (mt, isEqual, singleLine).
#[derive(Debug)]
pub(crate) struct RegexpApprox<'s> {
    tree: MatchTree<'s>,
    equivalence: Equivalence,
    span: LineSpan,
}

/// Builds the match tree of a query for one shard, giving every node its
/// identity.
#[derive(Debug)]
pub(crate) struct MatchTreeBuilder<'s> {
    shard: &'s Shard,
    next_id: NodeId,
}

impl<'s> MatchTreeBuilder<'s> {
    pub(crate) fn new(shard: &'s Shard) -> MatchTreeBuilder<'s> {
        MatchTreeBuilder {
            shard,
            next_id: NodeId::default(),
        }
    }

    /// Go newMatchTree.
    pub(crate) fn build(&mut self, q: &Q) -> Result<MatchTree<'s>, EvalError> {
        match q {
            Q::Regexp(s) => {
                // An approximation equivalent to the regexp replaces it.
                // Otherwise it prefilters documents for the regexp (or the
                // faster word matcher for \bLITERAL\b).
                let approx = self.approximate(&s.regexp, MatchSite::from(s.scope), s.case)?;
                if approx.equivalence == Equivalence::Exact {
                    return Ok(approx.tree);
                }
                let matcher = match WordMatchTree::from_regexp(s) {
                    WordForm::Word(word) => self.node(Node::Word(word)),
                    WordForm::NotWord => {
                        let regexp = RegexpMatchTree::new(s)?;
                        self.node(Node::Regexp(regexp))
                    }
                };
                let prefilter = self.node(Node::NoVisit(Box::new(approx.tree)));
                Ok(self.node(Node::And(vec![matcher, prefilter])))
            }
            Q::And(children) => {
                let mut trees = Vec::with_capacity(children.len());
                for child in children {
                    trees.push(self.build(child)?);
                }
                Ok(self.node(Node::And(trees)))
            }
            Q::Or(children) => {
                let mut trees = Vec::with_capacity(children.len());
                for child in children {
                    trees.push(self.build(child)?);
                }
                Ok(self.node(Node::Or(trees)))
            }
            Q::Not(child) => {
                let child = self.build(child)?;
                Ok(self.node(Node::Not(Box::new(child))))
            }
            Q::Type(t) => match t.kind {
                // File matches are what a shard search returns anyway.
                ResultType::FileMatch => match &t.child {
                    TypeChild::Bound(child) => self.build(child),
                    TypeChild::Unbound => Err(MatchTreeError::NilQuery.into()),
                },
                ResultType::FileName => {
                    let child = match &t.child {
                        TypeChild::Bound(child) => self.build(child)?,
                        TypeChild::Unbound => return Err(MatchTreeError::NilQuery.into()),
                    };
                    Ok(self.node(Node::FileName(Box::new(child))))
                }
                ResultType::Repo => Err(MatchTreeError::UnresolvedTypeRepo.into()),
            },
            Q::Substring(s) => self.substring(s),
            Q::Branch(branch) => {
                let tree = BranchMatchTree::new(self.shard, branch);
                Ok(self.node(Node::Branch(tree)))
            }
            Q::Const(Const::MatchAll) => Ok(self.node(Node::BruteForce(DocCursor::default()))),
            Q::Const(Const::MatchNothing) => Ok(self.node(Node::NoMatch(NoMatchTree::new(0)))),
            Q::Language(language) => {
                if self
                    .shard
                    .metadata()
                    .language_map
                    .contains_key(language.as_str())
                {
                    let tree = LanguageMatchTree::new(self.shard, language.clone());
                    Ok(self.node(Node::Language(tree)))
                } else {
                    Ok(self.node(Node::NoMatch(NoMatchTree::new(0))))
                }
            }
            Q::Symbol(text) => self.symbol(text),
            // Repository filters: Go's docMatchTree over the repositories
            // of the shard that are wanted.
            Q::Repo(repo) => Ok(self.repo_tree(|r| {
                match repo.regex.is_match(r.repository().name.0.as_bytes()) {
                    zoekt_query::MatchOutcome::Matched => RepoSelection::Selected,
                    zoekt_query::MatchOutcome::Unmatched => RepoSelection::Rejected,
                }
            })),
            Q::RepoIds(ids) => Ok(self.repo_tree(|r| match ids.contains(r.repository().id) {
                zoekt_query::Membership::Member => RepoSelection::Selected,
                zoekt_query::Membership::NonMember => RepoSelection::Rejected,
            })),
            Q::RepoSet(set) => Ok(
                self.repo_tree(|r| match set.contains(&r.repository().name.0) {
                    zoekt_query::Membership::Member => RepoSelection::Selected,
                    zoekt_query::Membership::NonMember => RepoSelection::Rejected,
                }),
            ),
            Q::RawConfig(config) => Ok(self.repo_tree(|r| match r.flags().satisfies(*config) {
                FlagMatch::Satisfied => RepoSelection::Selected,
                FlagMatch::Unsatisfied => RepoSelection::Rejected,
            })),
            Q::Meta(meta) => Ok(self.repo_tree(|r| match &r.repository().metadata {
                RepoMetadata::Entries(entries) => match entries.get(&meta.field) {
                    Some(value) => match meta.value.is_match(value.as_bytes()) {
                        zoekt_query::MatchOutcome::Matched => RepoSelection::Selected,
                        zoekt_query::MatchOutcome::Unmatched => RepoSelection::Rejected,
                    },
                    None => RepoSelection::Rejected,
                },
                RepoMetadata::Unset => RepoSelection::Rejected,
            })),
            Q::Case(_) => Err(MatchTreeError::UnsupportedQuery {
                go_type: "*query.caseQ",
            }
            .into()),
            Q::CaseScope(_) => Err(MatchTreeError::UnsupportedQuery {
                go_type: "*query.caseScope",
            }
            .into()),
            Q::OrOperator => Err(MatchTreeError::UnsupportedQuery {
                go_type: "*query.orOperator",
            }
            .into()),
        }
    }

    /// Go newSubstringMatchTree: patterns shorter than an ngram become a
    /// literal regexp.
    fn substring(&mut self, q: &Substring) -> Result<MatchTree<'s>, EvalError> {
        if q.pattern.chars().count() < NGRAM_SIZE {
            let regexp = RegexpMatchTree::new(&RegexpQuery::from(q))?;
            return Ok(self.node(Node::Regexp(regexp)));
        }
        let corpus = MatchSite::from(q.scope);
        let pattern = Arc::new(SubstrPattern::new(&q.pattern, q.case));
        let ngrams = self
            .shard
            .ngram_matches(&pattern, corpus)
            .map_err(MatchTreeError::from)?;
        Ok(self.node(Node::Substr(SubstrMatchTree::new(pattern, corpus, ngrams))))
    }

    /// Go's query.Symbol case: a substring of at least an ngram restricted to
    /// symbol sections, else a symbol regexp.
    fn symbol(&mut self, q: &TextQuery) -> Result<MatchTree<'s>, EvalError> {
        match q {
            TextQuery::Regexp(regexp) => self.symbol_regexp(regexp),
            TextQuery::Substring(s) => {
                if s.pattern.chars().count() < NGRAM_SIZE {
                    return self.symbol_regexp(&RegexpQuery::from(s));
                }
                let corpus = MatchSite::from(s.scope);
                let pattern = Arc::new(SubstrPattern::new(&s.pattern, s.case));
                let ngrams = self
                    .shard
                    .ngram_matches(&pattern, corpus)
                    .map_err(MatchTreeError::from)?;
                let substr = SubstrMatchTree::new(pattern, corpus, ngrams);
                Ok(self.node(Node::SymbolSubstr(SymbolSubstrMatchTree::new(
                    substr, self.shard,
                ))))
            }
        }
    }

    /// Go newSymbolRegexpMatchTree: the regexp's approximation picks the
    /// documents, the regexp runs over each symbol section.
    fn symbol_regexp(&mut self, q: &RegexpQuery) -> Result<MatchTree<'s>, EvalError> {
        let approx = self.approximate(&q.regexp, MatchSite::from(q.scope), q.case)?;
        let pattern = SymbolPattern::new(q)?;
        Ok(self.node(Node::SymbolRegexp(SymbolRegexpMatchTree::new(
            approx.tree,
            pattern,
        ))))
    }

    /// Go regexpToMatchTreeRecursive: a match tree matching a superset of the
    /// regexp, built from its literals of at least an ngram.
    fn approximate(
        &mut self,
        re: &zoekt_query::Regexp,
        corpus: MatchSite,
        case: Case,
    ) -> Result<RegexpApprox<'s>, EvalError> {
        use zoekt_query::Node as R;

        match &re.node {
            R::Literal(literal) => {
                let text = String::from(literal);
                if text.chars().count() >= NGRAM_SIZE {
                    let folded = re.flags.state(Flags::FOLD_CASE) == FlagState::Set;
                    let case = match (folded, case) {
                        (false, Case::Sensitive) => Case::Sensitive,
                        _ => Case::Insensitive,
                    };
                    let scope = match corpus {
                        MatchSite::FileName => Scope::FileName,
                        MatchSite::Content => Scope::Content,
                    };
                    let span = if text.contains('\n') {
                        LineSpan::Multi
                    } else {
                        LineSpan::Single
                    };
                    let tree = self.substring(&Substring {
                        pattern: text,
                        case,
                        scope,
                    })?;
                    return Ok(RegexpApprox {
                        tree,
                        equivalence: Equivalence::Exact,
                        span,
                    });
                }
            }
            R::Capture { sub, .. } | R::Plus(sub) => return self.approximate(sub, corpus, case),
            R::Repeat { sub, min, max } => {
                if *min == 1 {
                    // Like Plus for {1} and {1,}. A bounded {1,n} cannot
                    // cover a run of more than n with one match.
                    let approx = self.approximate(sub, corpus, case)?;
                    let exact_max = matches!(
                        max,
                        zoekt_query::RepeatMax::Bounded(1) | zoekt_query::RepeatMax::Unbounded
                    );
                    let equivalence = if approx.equivalence == Equivalence::Exact && exact_max {
                        Equivalence::Exact
                    } else {
                        Equivalence::Superset
                    };
                    return Ok(RegexpApprox {
                        equivalence,
                        ..approx
                    });
                } else if *min > 1 {
                    // {2,} cannot be expressed exactly.
                    let approx = self.approximate(sub, corpus, case)?;
                    return Ok(RegexpApprox {
                        equivalence: Equivalence::Superset,
                        ..approx
                    });
                }
            }
            R::Concat(subs) | R::Alternate(subs) => {
                let mut trees = Vec::with_capacity(subs.len());
                let mut equivalence = Equivalence::Exact;
                let mut span = LineSpan::Single;
                for sub in subs {
                    // Go skips a part whose conversion failed (it yields a
                    // nil tree) and drops its error.
                    if let Ok(approx) = self.approximate(sub, corpus, case) {
                        if approx.equivalence == Equivalence::Superset {
                            equivalence = Equivalence::Superset;
                        }
                        if approx.span == LineSpan::Multi {
                            span = LineSpan::Multi;
                        }
                        trees.push(approx.tree);
                    }
                }

                if let R::Concat(_) = &re.node {
                    if trees.len() > 1 {
                        equivalence = Equivalence::Superset;
                    }
                    let mut trees: Vec<MatchTree<'s>> = trees
                        .into_iter()
                        .filter(|tree| !matches!(tree.node, Node::BruteForce(_)))
                        .collect();
                    let tree = match trees.len() {
                        0 => self.node(Node::BruteForce(DocCursor::default())),
                        1 => trees.remove(0),
                        _ => match span {
                            LineSpan::Single => {
                                let and = self.next_id;
                                self.next_id = and.next();
                                self.node(Node::AndLine {
                                    and,
                                    children: trees,
                                })
                            }
                            LineSpan::Multi => self.node(Node::And(trees)),
                        },
                    };
                    return Ok(RegexpApprox {
                        tree,
                        equivalence,
                        span,
                    });
                }

                if let Some(position) = trees
                    .iter()
                    .position(|tree| matches!(tree.node, Node::BruteForce(_)))
                {
                    let tree = trees.swap_remove(position);
                    return Ok(RegexpApprox {
                        tree,
                        equivalence,
                        span: LineSpan::Multi,
                    });
                }
                let tree = if trees.is_empty() {
                    self.node(Node::NoMatch(NoMatchTree::new(0)))
                } else {
                    self.node(Node::Or(trees))
                };
                return Ok(RegexpApprox {
                    tree,
                    equivalence,
                    span: LineSpan::Multi,
                });
            }
            R::Star(sub) if matches!(sub.node, R::AnyCharNotNl) => {
                let tree = self.node(Node::BruteForce(DocCursor::default()));
                return Ok(RegexpApprox {
                    tree,
                    equivalence: Equivalence::Superset,
                    span: LineSpan::Single,
                });
            }
            _ => {}
        }

        let tree = self.node(Node::BruteForce(DocCursor::default()));
        Ok(RegexpApprox {
            tree,
            equivalence: Equivalence::Superset,
            span: LineSpan::Multi,
        })
    }

    fn node(&mut self, node: Node<'s>) -> MatchTree<'s> {
        let id = self.next_id;
        self.next_id = id.next();
        MatchTree::new(id, node)
    }

    /// Go's repository docMatchTree: the documents of the wanted
    /// repositories.
    fn repo_tree(&mut self, wanted: impl Fn(&ShardRepo) -> RepoSelection) -> MatchTree<'s> {
        let wanted = self.shard.repos().iter().map(wanted).collect();
        let tree = RepoMatchTree::new(self.shard, wanted);
        self.node(Node::Repo(tree))
    }
}

/// Go's FileName/Content flags: a search that is not file-name only
/// searches content.
impl From<Scope> for MatchSite {
    fn from(scope: Scope) -> MatchSite {
        match scope {
            Scope::FileName => MatchSite::FileName,
            Scope::Any | Scope::Content => MatchSite::Content,
        }
    }
}
