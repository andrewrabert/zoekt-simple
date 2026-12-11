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
                match repo.regex.is_match(r.repository().name.as_str().as_bytes()) {
                    zoekt_query::MatchOutcome::Matched => RepoSelection::Selected,
                    zoekt_query::MatchOutcome::Unmatched => RepoSelection::Rejected,
                }
            })),
            Q::RepoIds(ids) => Ok(self.repo_tree(|r| match ids.contains(r.repository().id) {
                zoekt_query::Membership::Member => RepoSelection::Selected,
                zoekt_query::Membership::NonMember => RepoSelection::Rejected,
            })),
            Q::RepoSet(set) => {
                Ok(
                    self.repo_tree(|r| match set.contains(r.repository().name.as_str()) {
                        zoekt_query::Membership::Member => RepoSelection::Selected,
                        zoekt_query::Membership::NonMember => RepoSelection::Rejected,
                    }),
                )
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    use zoekt_query::{CaseMode, Regexp, ResultType, Type};

    use crate::match_tree::tests::{document, shard};

    /// The tree as text: node kinds with their children, and substrings
    /// with their corpus, pattern and (/i) case folding.
    fn shape(tree: &MatchTree<'_>) -> String {
        let list = |kind: &str, children: &[MatchTree<'_>]| {
            let children: Vec<String> = children.iter().map(shape).collect();
            format!("{kind}({})", children.join(", "))
        };
        match &tree.node {
            Node::BruteForce(_) => "all".to_owned(),
            Node::NoMatch(_) => "none".to_owned(),
            Node::Language(_) => "lang".to_owned(),
            Node::Repo(_) => "repo".to_owned(),
            Node::Branch(_) => "branch".to_owned(),
            Node::Substr(substr) => format!(
                "{}:{}{}",
                substr.corpus(),
                String::from_utf8_lossy(substr.pattern().bytes()),
                match substr.pattern().case() {
                    Case::Sensitive => "",
                    Case::Insensitive => "/i",
                }
            ),
            Node::Regexp(_) => "regexp".to_owned(),
            Node::Word(_) => "word".to_owned(),
            Node::SymbolSubstr(symbol) => format!(
                "sym({})",
                String::from_utf8_lossy(symbol.substr().pattern().bytes())
            ),
            Node::SymbolRegexp(_) => "sym-regexp".to_owned(),
            Node::And(children) => list("and", children),
            Node::AndLine { children, .. } => list("and-line", children),
            Node::Or(children) => list("or", children),
            Node::Not(child) => format!("not({})", shape(child)),
            Node::FileName(child) => format!("file-name({})", shape(child)),
            Node::NoVisit(child) => format!("no-visit({})", shape(child)),
        }
    }

    fn built(shard: &Shard, query: &str) -> String {
        let q: Q = query.parse().unwrap();
        shape(&MatchTreeBuilder::new(shard).build(&q).unwrap())
    }

    fn regexp(pattern: &str, case: Case) -> Q {
        Q::Regexp(RegexpQuery {
            regexp: Regexp::parse(pattern, Flags::PERL).unwrap(),
            case,
            scope: Scope::Content,
        })
    }

    fn sample() -> (tempfile::TempDir, Shard) {
        shard(vec![
            document("main.go", "package main\nfunc hello() {}\n", &["main"]),
            document("README", "hello world\n", &["main", "dev"]),
        ])
    }

    #[test]
    fn builds_substring_of_an_ngram_or_more_as_ngram_substring() {
        let (_dir, shard) = sample();
        assert_eq!(built(&shard, "hello"), "content:hello/i");
        assert_eq!(built(&shard, "Hello"), "content:Hello");
        assert_eq!(built(&shard, "file:main"), "filename:main/i");
    }

    #[test]
    fn builds_substring_shorter_than_an_ngram_as_regexp() {
        let (_dir, shard) = sample();
        assert_eq!(built(&shard, "he"), "regexp");
        assert_eq!(built(&shard, "file:go"), "regexp");
    }

    #[test]
    fn builds_boolean_operators_around_their_children() {
        let (_dir, shard) = sample();
        assert_eq!(
            built(&shard, "hello or world"),
            "or(content:hello/i, content:world/i)"
        );
        assert_eq!(
            built(&shard, "hello -world"),
            "and(content:hello/i, not(content:world/i))"
        );
    }

    #[test]
    fn assigns_node_ids_to_children_before_their_parent() {
        let (_dir, shard) = sample();
        let q: Q = "hello world".parse().unwrap();
        let tree = MatchTreeBuilder::new(&shard).build(&q).unwrap();
        let Node::And(children) = &tree.node else {
            panic!("expected a conjunction, got {:?}", tree.node);
        };
        let ids: Vec<NodeId> = children.iter().map(|child| child.id).collect();
        assert_eq!(ids, vec![NodeId(0), NodeId(1)]);
        assert_eq!(tree.id, NodeId(2));
    }

    #[test]
    fn single_line_conjunction_reserves_an_id_for_its_embedded_and() {
        let (_dir, shard) = sample();
        let mut builder = MatchTreeBuilder::new(&shard);
        let approx = builder
            .approximate(
                &Regexp::parse("hello.*world", Flags::PERL).unwrap(),
                MatchSite::Content,
                Case::Sensitive,
            )
            .unwrap();
        let Node::AndLine { and, children } = &approx.tree.node else {
            panic!(
                "expected a single-line conjunction, got {:?}",
                approx.tree.node
            );
        };
        assert_eq!(
            children.iter().map(|child| child.id).collect::<Vec<_>>(),
            vec![NodeId(0), NodeId(2)]
        );
        assert_eq!(*and, NodeId(3));
        assert_eq!(approx.tree.id, NodeId(4));
        assert_eq!(approx.equivalence, Equivalence::Superset);
        assert_eq!(approx.span, LineSpan::Single);
    }

    #[test]
    fn literal_regexp_is_replaced_by_its_exact_substring() {
        let (_dir, shard) = sample();
        let mut builder = MatchTreeBuilder::new(&shard);
        let tree = builder.build(&regexp("hello", Case::Sensitive)).unwrap();
        assert_eq!(shape(&tree), "content:hello");
    }

    #[test]
    fn case_folded_literal_regexp_becomes_case_insensitive_substring() {
        let (_dir, shard) = sample();
        let mut builder = MatchTreeBuilder::new(&shard);
        let tree = builder
            .build(&regexp("(?i)hello", Case::Sensitive))
            .unwrap();
        // Like Go's parser, a folded literal holds the minimum fold of each
        // rune, which is upper case for ASCII letters.
        assert_eq!(shape(&tree), "content:HELLO/i");
    }

    #[test]
    fn alternation_of_literals_is_an_exact_disjunction() {
        let (_dir, shard) = sample();
        let mut builder = MatchTreeBuilder::new(&shard);
        let tree = builder
            .build(&regexp("hello|world", Case::Sensitive))
            .unwrap();
        assert_eq!(shape(&tree), "or(content:hello, content:world)");
    }

    #[test]
    fn alternation_with_an_unindexable_branch_prefilters_nothing() {
        let (_dir, shard) = sample();
        let mut builder = MatchTreeBuilder::new(&shard);
        let tree = builder.build(&regexp("hello|x+", Case::Sensitive)).unwrap();
        assert_eq!(shape(&tree), "and(regexp, no-visit(all))");
    }

    #[test]
    fn regexp_with_literal_prefix_is_prefiltered_by_its_substring() {
        let (_dir, shard) = sample();
        assert_eq!(
            built(&shard, "hello+"),
            "and(regexp, no-visit(content:hell/i))"
        );
        // "he" is shorter than an ngram, so nothing prefilters.
        assert_eq!(built(&shard, "hel+o"), "and(regexp, no-visit(all))");
        assert_eq!(
            built(&shard, "hello[0-9]"),
            "and(regexp, no-visit(content:hello/i))"
        );
    }

    #[test]
    fn single_line_regexp_is_prefiltered_by_a_line_conjunction() {
        let (_dir, shard) = sample();
        assert_eq!(
            built(&shard, "hello.*world"),
            "and(regexp, no-visit(and-line(content:hello/i, content:world/i)))"
        );
    }

    #[test]
    fn multi_line_regexp_is_prefiltered_by_a_plain_conjunction() {
        let (_dir, shard) = sample();
        let mut builder = MatchTreeBuilder::new(&shard);
        let tree = builder
            .build(&regexp("hello\\nworld[0-9]", Case::Sensitive))
            .unwrap();
        assert_eq!(shape(&tree), "and(regexp, no-visit(content:hello\nworld))");
        let tree = builder
            .build(&regexp("hello(?s:.)*world", Case::Sensitive))
            .unwrap();
        assert_eq!(
            shape(&tree),
            "and(regexp, no-visit(and(content:hello, content:world)))"
        );
    }

    #[test]
    fn regexp_without_indexable_literals_scans_every_document() {
        let (_dir, shard) = sample();
        assert_eq!(built(&shard, "[a-z]+"), "and(regexp, no-visit(all))");
        let mut builder = MatchTreeBuilder::new(&shard);
        let tree = builder.build(&regexp(".*", Case::Sensitive)).unwrap();
        assert_eq!(shape(&tree), "and(regexp, no-visit(all))");
    }

    #[test]
    fn repetition_of_at_least_one_keeps_exactness_only_when_unbounded() {
        let (_dir, shard) = sample();
        let mut builder = MatchTreeBuilder::new(&shard);
        for (pattern, expected) in [
            ("(hello)+", "content:hello"),
            ("(hello){1,}", "content:hello"),
            ("(hello){1}", "content:hello"),
            ("(hello){1,3}", "and(regexp, no-visit(content:hello))"),
            ("(hello){2,}", "and(regexp, no-visit(content:hello))"),
            ("(hello){2}", "and(regexp, no-visit(content:hello))"),
            ("(hello)*", "and(regexp, no-visit(all))"),
            ("(hello)?", "and(regexp, no-visit(all))"),
        ] {
            let tree = builder.build(&regexp(pattern, Case::Sensitive)).unwrap();
            assert_eq!(shape(&tree), expected, "{pattern}");
        }
    }

    #[test]
    fn case_sensitive_word_boundary_literal_uses_the_word_matcher() {
        let (_dir, shard) = sample();
        assert_eq!(
            built(&shard, "\\bHello\\b"),
            "and(word, no-visit(content:Hello))"
        );
        assert_eq!(
            built(&shard, "case:yes \\bhello\\b"),
            "and(word, no-visit(content:hello))"
        );
    }

    #[test]
    fn case_insensitive_word_boundary_literal_uses_the_regexp_matcher() {
        let (_dir, shard) = sample();
        assert_eq!(
            built(&shard, "\\bhello\\b"),
            "and(regexp, no-visit(content:hello/i))"
        );
    }

    #[test]
    fn constants_build_match_all_and_match_nothing() {
        let (_dir, shard) = sample();
        let mut builder = MatchTreeBuilder::new(&shard);
        let all = builder.build(&Q::Const(Const::MatchAll)).unwrap();
        let nothing = builder.build(&Q::Const(Const::MatchNothing)).unwrap();
        assert_eq!(
            (shape(&all), shape(&nothing)),
            ("all".to_owned(), "none".to_owned())
        );
    }

    #[test]
    fn language_known_to_the_shard_builds_language_filter() {
        let (_dir, shard) = sample();
        assert_eq!(built(&shard, "lang:go"), "lang");
    }

    #[test]
    fn language_absent_from_the_shard_matches_nothing() {
        let (_dir, shard) = sample();
        assert_eq!(built(&shard, "lang:python"), "none");
    }

    #[test]
    fn repository_and_branch_filters_build_document_filters() {
        let (_dir, shard) = sample();
        assert_eq!(built(&shard, "repo:repo"), "repo");
        assert_eq!(built(&shard, "repo:other"), "repo");
        assert_eq!(built(&shard, "branch:dev"), "branch");
        assert_eq!(built(&shard, "fork:no"), "repo");
        let mut builder = MatchTreeBuilder::new(&shard);
        let ids = builder
            .build(&Q::RepoIds(
                [zoekt_query::RepoId::from(7)].into_iter().collect(),
            ))
            .unwrap();
        let set = builder
            .build(&Q::RepoSet(["repo".to_owned()].into_iter().collect()))
            .unwrap();
        assert_eq!(
            (shape(&ids), shape(&set)),
            ("repo".to_owned(), "repo".to_owned())
        );
    }

    #[test]
    fn symbol_substring_of_an_ngram_or_more_is_restricted_to_symbols() {
        let (_dir, shard) = sample();
        assert_eq!(built(&shard, "sym:hello"), "sym(hello)");
    }

    #[test]
    fn short_or_regexp_symbol_query_runs_a_symbol_regexp() {
        let (_dir, shard) = sample();
        assert_eq!(built(&shard, "sym:he"), "sym-regexp");
        assert_eq!(built(&shard, "sym:hel+o"), "sym-regexp");
    }

    #[test]
    fn file_name_result_type_wraps_its_child() {
        let (_dir, shard) = sample();
        assert_eq!(
            built(&shard, "type:file hello"),
            "file-name(content:hello/i)"
        );
    }

    #[test]
    fn file_match_result_type_is_its_child() {
        let (_dir, shard) = sample();
        let q = Q::Type(Type {
            kind: ResultType::FileMatch,
            child: TypeChild::Bound(Box::new("hello".parse().unwrap())),
        });
        let tree = MatchTreeBuilder::new(&shard).build(&q).unwrap();
        assert_eq!(shape(&tree), "content:hello/i");
    }

    #[test]
    fn unbound_result_type_is_a_missing_subquery() {
        let (_dir, shard) = sample();
        for kind in [ResultType::FileMatch, ResultType::FileName] {
            let q = Q::Type(Type {
                kind,
                child: TypeChild::Unbound,
            });
            let err = MatchTreeBuilder::new(&shard).build(&q).unwrap_err();
            assert!(
                matches!(err, EvalError::MatchTree(MatchTreeError::NilQuery)),
                "{err:?}"
            );
        }
    }

    #[test]
    fn repository_result_type_must_be_resolved_first() {
        let (_dir, shard) = sample();
        let q: Q = "type:repo hello".parse().unwrap();
        let err = MatchTreeBuilder::new(&shard).build(&q).unwrap_err();
        assert!(
            matches!(
                err,
                EvalError::MatchTree(MatchTreeError::UnresolvedTypeRepo)
            ),
            "{err:?}"
        );
    }

    #[test]
    fn parse_time_queries_are_unsupported() {
        let (_dir, shard) = sample();
        for (q, expected) in [
            (Q::Case(CaseMode::Yes), "*query.caseQ"),
            (
                Q::CaseScope(Box::new(Q::Const(Const::MatchAll))),
                "*query.caseScope",
            ),
            (Q::OrOperator, "*query.orOperator"),
        ] {
            let err = MatchTreeBuilder::new(&shard).build(&q).unwrap_err();
            let EvalError::MatchTree(MatchTreeError::UnsupportedQuery { go_type }) = err else {
                panic!("expected an unsupported query, got {err:?}");
            };
            assert_eq!(go_type, expected);
        }
    }

    #[test]
    fn child_errors_fail_the_whole_tree() {
        let (_dir, shard) = sample();
        for q in [
            Q::And(vec![Q::Const(Const::MatchAll), Q::OrOperator]),
            Q::Or(vec![Q::OrOperator, Q::Const(Const::MatchAll)]),
            Q::Not(Box::new(Q::OrOperator)),
        ] {
            let err = MatchTreeBuilder::new(&shard).build(&q).unwrap_err();
            assert!(
                matches!(
                    err,
                    EvalError::MatchTree(MatchTreeError::UnsupportedQuery { .. })
                ),
                "{err:?}"
            );
        }
    }

    #[test]
    fn scope_other_than_file_name_searches_content() {
        assert_eq!(MatchSite::from(Scope::FileName), MatchSite::FileName);
        assert_eq!(MatchSite::from(Scope::Content), MatchSite::Content);
        assert_eq!(MatchSite::from(Scope::Any), MatchSite::Content);
    }
}
