//! Go's match trees (index/matchtree.go): boolean combinations of leaf
//! matchers, evaluated document by document at increasing cost.

pub(crate) mod branch;
pub(crate) mod build;
pub(crate) mod cursor;
pub(crate) mod evaluation;
pub(crate) mod known;
pub(crate) mod language;
pub(crate) mod no_match;
pub(crate) mod regexp;
pub(crate) mod repo;
pub(crate) mod substr;
pub(crate) mod symbol;
pub(crate) mod word;

use crate::corpus::DocId;
use crate::eval::candidate::CandidateMatch;
use crate::eval::content::ContentProvider;
use crate::eval::newlines::LineIndex;
use crate::file_match::MatchSite;
use crate::match_tree::branch::BranchMatchTree;
use crate::match_tree::cursor::{DocCursor, NextDoc};
use crate::match_tree::known::{Decision, Known, Verdict};
use crate::match_tree::language::LanguageMatchTree;
use crate::match_tree::no_match::NoMatchTree;
use crate::match_tree::regexp::RegexpMatchTree;
use crate::match_tree::repo::RepoMatchTree;
use crate::match_tree::substr::{SubstrMatchTree, SubstrPossibility};
use crate::match_tree::symbol::{SymbolRegexpMatchTree, SymbolSubstrMatchTree};
use crate::match_tree::word::WordMatchTree;
use crate::position::ByteOffset;
use crate::shard::branches::BranchMask;
use crate::stats::Stats;

/// The identity of a node, standing in for Go's pointer identity as the key
/// of the known map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct NodeId(u32);

/// The work a node may do in one evaluation pass, in increasing order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Cost {
    Const,
    Memory,
    Content,
    Regexp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MatchState {
    NeedsHigherCost,
    Found,
    NotFound,
}

/// The result of pruning: a tree, or nothing when the tree cannot match.
#[derive(Debug)]
pub(crate) enum Pruned<'s> {
    Tree(MatchTree<'s>),
    NoMatch,
}

#[derive(Debug)]
pub(crate) struct MatchTree<'s> {
    id: NodeId,
    node: Node<'s>,
}

#[derive(Debug)]
pub(crate) enum Node<'s> {
    BruteForce(DocCursor),
    NoMatch(NoMatchTree),
    Language(LanguageMatchTree<'s>),
    Repo(RepoMatchTree<'s>),
    Branch(BranchMatchTree<'s>),
    Substr(SubstrMatchTree<'s>),
    Regexp(RegexpMatchTree),
    Word(WordMatchTree),
    SymbolSubstr(SymbolSubstrMatchTree<'s>),
    SymbolRegexp(SymbolRegexpMatchTree<'s>),
    And(Vec<MatchTree<'s>>),
    AndLine {
        and: NodeId,
        children: Vec<MatchTree<'s>>,
    },
    Or(Vec<MatchTree<'s>>),
    Not(Box<MatchTree<'s>>),
    FileName(Box<MatchTree<'s>>),
    NoVisit(Box<MatchTree<'s>>),
}

impl MatchState {
    /// Go matchesStateForSlice.
    fn from_found(found: &[CandidateMatch]) -> MatchState {
        if found.is_empty() {
            MatchState::NotFound
        } else {
            MatchState::Found
        }
    }

    fn from_decision(decision: Decision) -> MatchState {
        match decision {
            Decision::Found => MatchState::Found,
            Decision::NotFound => MatchState::NotFound,
        }
    }
}

impl<'s> MatchTree<'s> {
    pub(crate) fn new(id: NodeId, node: Node<'s>) -> MatchTree<'s> {
        MatchTree { id, node }
    }

    /// The next document that may match. Like Go's nextDoc, this is a peek:
    /// prepare moves the tree.
    pub(crate) fn next_doc(&mut self) -> NextDoc {
        match &mut self.node {
            Node::BruteForce(cursor) => cursor.next_doc(),
            Node::NoMatch(_) => NextDoc::End,
            Node::Language(tree) => tree.next_doc(),
            Node::Repo(tree) => tree.next_doc(),
            Node::Branch(tree) => tree.next_doc(),
            Node::Substr(tree) => tree.next_doc(),
            Node::Regexp(tree) => tree.next_doc(),
            Node::Word(tree) => tree.next_doc(),
            Node::SymbolSubstr(tree) => tree.substr_mut().next_doc(),
            Node::SymbolRegexp(tree) => tree.child_mut().next_doc(),
            Node::And(children) | Node::AndLine { children, .. } => children
                .iter_mut()
                .map(MatchTree::next_doc)
                .fold(NextDoc::At(DocId(0)), NextDoc::max),
            Node::Or(children) => children
                .iter_mut()
                .map(MatchTree::next_doc)
                .fold(NextDoc::End, NextDoc::min),
            Node::Not(_) => NextDoc::At(DocId(0)),
            Node::FileName(child) | Node::NoVisit(child) => child.next_doc(),
        }
    }

    /// Reset the per-document state and move to doc.
    pub(crate) fn prepare(&mut self, doc: DocId) {
        match &mut self.node {
            Node::BruteForce(cursor) => *cursor = DocCursor::At(doc),
            Node::NoMatch(_) => {}
            Node::Language(tree) => tree.prepare(doc),
            Node::Repo(tree) => tree.prepare(doc),
            Node::Branch(tree) => tree.prepare(doc),
            Node::Substr(tree) => tree.prepare(doc),
            Node::Regexp(tree) => tree.prepare(doc),
            Node::Word(tree) => tree.prepare(doc),
            Node::SymbolSubstr(tree) => tree.prepare(doc),
            Node::SymbolRegexp(tree) => tree.prepare(doc),
            Node::And(children) | Node::AndLine { children, .. } | Node::Or(children) => {
                for child in children {
                    child.prepare(doc);
                }
            }
            Node::Not(child) | Node::FileName(child) | Node::NoVisit(child) => child.prepare(doc),
        }
    }

    /// Go evalMatchTree: the node's state at this cost, cached in known once
    /// it is decided.
    pub(crate) fn eval(
        &mut self,
        content: &mut ContentProvider<'s>,
        cost: Cost,
        known: &mut Known,
    ) -> MatchState {
        if let Verdict::Decided(decision) = known.get(self.id) {
            return MatchState::from_decision(decision);
        }
        let state = self.matches(content, cost, known);
        known.record(self.id, state);
        state
    }

    /// Go updateMatchTreeStats: report the work of every atom, including
    /// those under negations and no-visit nodes.
    pub(crate) fn update_stats(&mut self, stats: &mut Stats) {
        match &mut self.node {
            Node::NoMatch(tree) => tree.update_stats(stats),
            Node::Substr(tree) => tree.update_stats(stats),
            Node::SymbolSubstr(tree) => tree.substr_mut().update_stats(stats),
            Node::SymbolRegexp(tree) => tree.child_mut().update_stats(stats),
            Node::And(children) | Node::AndLine { children, .. } | Node::Or(children) => {
                for child in children {
                    child.update_stats(stats);
                }
            }
            Node::Not(child) | Node::FileName(child) | Node::NoVisit(child) => {
                child.update_stats(stats)
            }
            Node::BruteForce(_)
            | Node::Language(_)
            | Node::Repo(_)
            | Node::Branch(_)
            | Node::Regexp(_)
            | Node::Word(_) => {}
        }
    }

    /// Go pruneMatchTree: drop branches that cannot match because a
    /// substring has an absent ngram.
    pub(crate) fn prune(self) -> Pruned<'s> {
        let MatchTree { id, node } = self;
        match node {
            Node::Substr(tree) => match tree.into_possible() {
                SubstrPossibility::Possible(tree) => {
                    Pruned::Tree(MatchTree::new(id, Node::Substr(tree)))
                }
                SubstrPossibility::Impossible => Pruned::NoMatch,
            },
            Node::And(children) => {
                let mut pruned = Vec::with_capacity(children.len());
                for child in children {
                    match child.prune() {
                        Pruned::Tree(child) => pruned.push(child),
                        Pruned::NoMatch => return Pruned::NoMatch,
                    }
                }
                Pruned::Tree(MatchTree::new(id, Node::And(pruned)))
            }
            Node::AndLine { and, children } => {
                let mut pruned = Vec::with_capacity(children.len());
                for child in children {
                    match child.prune() {
                        Pruned::Tree(child) => pruned.push(child),
                        Pruned::NoMatch => return Pruned::NoMatch,
                    }
                }
                Pruned::Tree(MatchTree::new(
                    id,
                    Node::AndLine {
                        and,
                        children: pruned,
                    },
                ))
            }
            Node::Or(children) => {
                let mut kept: Vec<MatchTree<'s>> = children
                    .into_iter()
                    .filter_map(|child| match child.prune() {
                        Pruned::Tree(child) => Some(child),
                        Pruned::NoMatch => None,
                    })
                    .collect();
                match kept.len() {
                    0 => Pruned::NoMatch,
                    1 => Pruned::Tree(kept.remove(0)),
                    _ => Pruned::Tree(MatchTree::new(id, Node::Or(kept))),
                }
            }
            Node::NoVisit(child) => match child.prune() {
                Pruned::Tree(child) => {
                    Pruned::Tree(MatchTree::new(id, Node::NoVisit(Box::new(child))))
                }
                Pruned::NoMatch => Pruned::NoMatch,
            },
            Node::FileName(child) => match child.prune() {
                Pruned::Tree(child) => {
                    Pruned::Tree(MatchTree::new(id, Node::FileName(Box::new(child))))
                }
                Pruned::NoMatch => Pruned::NoMatch,
            },
            // not false is true.
            Node::Not(child) => match child.prune() {
                Pruned::Tree(child) => Pruned::Tree(MatchTree::new(id, Node::Not(Box::new(child)))),
                Pruned::NoMatch => {
                    Pruned::Tree(MatchTree::new(id, Node::BruteForce(DocCursor::default())))
                }
            },
            node => Pruned::Tree(MatchTree::new(id, node)),
        }
    }

    /// Go gatherMatches' visitMatches: the candidates of every atom that
    /// contributes matches, in tree order.
    pub(crate) fn candidates(&self, known: &Known) -> Vec<CandidateMatch> {
        let mut candidates = Vec::new();
        self.visit_matches(known, &mut |tree| match &tree.node {
            Node::Substr(substr) => candidates.extend_from_slice(substr.current()),
            Node::Regexp(regexp) => candidates.extend_from_slice(regexp.found()),
            Node::Word(word) => candidates.extend_from_slice(word.found()),
            Node::SymbolRegexp(symbol) => candidates.extend_from_slice(symbol.found()),
            Node::SymbolSubstr(symbol) => candidates.extend_from_slice(symbol.substr().current()),
            _ => {}
        });
        candidates
    }

    /// Go scoreFile's atom count (visitMatchAtoms).
    pub(crate) fn atom_count(&self, known: &Known) -> usize {
        let mut count = 0;
        self.visit_matches(known, &mut |_| count += 1);
        count
    }

    /// Go matchingBranchMask's part: the union of the branches that matched
    /// branch atoms.
    pub(crate) fn branch_mask(&self, known: &Known) -> BranchMask {
        let mut mask = 0u64;
        self.visit_matches(known, &mut |tree| {
            if let Node::Branch(branch) = &tree.node {
                mask |= branch.current_mask().0;
            }
        });
        BranchMask(mask)
    }

    /// Go's matches methods. Wrappers that embed their child in Go (no-visit)
    /// delegate without caching the child.
    fn matches(
        &mut self,
        content: &mut ContentProvider<'s>,
        cost: Cost,
        known: &mut Known,
    ) -> MatchState {
        match &mut self.node {
            Node::BruteForce(_) => MatchState::Found,
            Node::NoMatch(_) => MatchState::NotFound,
            Node::Language(tree) => tree.matches(content.doc()),
            Node::Repo(tree) => tree.matches(content.doc()),
            Node::Branch(tree) => tree.matches(),
            Node::Substr(tree) => tree.matches(content, cost),
            Node::Regexp(tree) => tree.matches(content, cost),
            Node::Word(tree) => tree.matches(content, cost),
            Node::SymbolSubstr(tree) => tree.substr_mut().matches(content, cost),
            Node::SymbolRegexp(tree) => tree.matches(content, cost),
            Node::And(children) => MatchTree::and_matches(children, content, cost, known),
            Node::AndLine { and, children } => {
                // The embedded and is cached under its own identity.
                let state = match known.get(*and) {
                    Verdict::Decided(decision) => MatchState::from_decision(decision),
                    Verdict::Pending => {
                        let state = MatchTree::and_matches(children, content, cost, known);
                        known.record(*and, state);
                        state
                    }
                };
                if state != MatchState::Found {
                    return state;
                }
                MatchTree::line_matches(children, content)
            }
            Node::Or(children) => {
                // No short-circuit: the other children are ranking signals.
                let mut state = MatchState::NotFound;
                for child in children {
                    match child.eval(content, cost, known) {
                        MatchState::NeedsHigherCost => state = MatchState::NeedsHigherCost,
                        MatchState::Found => {
                            if state != MatchState::NeedsHigherCost {
                                state = MatchState::Found;
                            }
                        }
                        MatchState::NotFound => {}
                    }
                }
                state
            }
            Node::Not(child) => match child.eval(content, cost, known) {
                MatchState::NeedsHigherCost => MatchState::NeedsHigherCost,
                MatchState::Found => MatchState::NotFound,
                MatchState::NotFound => MatchState::Found,
            },
            Node::FileName(child) => child.eval(content, cost, known),
            Node::NoVisit(child) => child.matches(content, cost, known),
        }
    }

    /// Go andMatchTree.matches: Found only when every child is found; any
    /// child not found decides at once.
    fn and_matches(
        children: &mut [MatchTree<'s>],
        content: &mut ContentProvider<'s>,
        cost: Cost,
        known: &mut Known,
    ) -> MatchState {
        let mut state = MatchState::Found;
        for child in children {
            match child.eval(content, cost, known) {
                MatchState::NeedsHigherCost => state = MatchState::NeedsHigherCost,
                MatchState::Found => {}
                MatchState::NotFound => return MatchState::NotFound,
            }
        }
        state
    }

    /// Go andLineMatchTree.matches after the and matched: for content
    /// substrings, require one line holding a candidate of every child.
    fn line_matches(children: &[MatchTree<'s>], content: &mut ContentProvider<'s>) -> MatchState {
        let mut min_count = usize::MAX;
        let mut fewest = 0;
        let mut currents: Vec<&[CandidateMatch]> = Vec::with_capacity(children.len());
        for (ix, child) in children.iter().enumerate() {
            match &child.node {
                Node::Substr(substr) if substr.corpus() == MatchSite::Content => {
                    if substr.current().len() < min_count {
                        min_count = substr.current().len();
                        fewest = ix;
                    }
                    currents.push(substr.current());
                }
                _ => return MatchState::Found,
            }
        }

        let mut lines: Vec<(ByteOffset, ByteOffset)> = Vec::with_capacity(currents[fewest].len());
        let newlines = content.newlines();
        let mut prev = LineIndex(-1);
        for candidate in currents[fewest] {
            let line = LineIndex::from(newlines.at_offset(candidate.byte_offset));
            if line == prev {
                continue;
            }
            prev = line;
            lines.push((
                newlines.line_start(line),
                newlines.line_start(LineIndex(line.0 + 1)),
            ));
        }

        // The other children's candidates not yet passed.
        let mut others: Vec<&[CandidateMatch]> = currents
            .iter()
            .enumerate()
            .filter(|&(j, _)| j != fewest)
            .map(|(_, current)| *current)
            .collect();

        let mut i = 0;
        'next_line: while i < lines.len() {
            let mut hits = 1;
            'next_child: for remaining in &mut others {
                while let [candidate, rest @ ..] = *remaining {
                    let offset = content.find_offset(MatchSite::Content, candidate.rune_offset);
                    if offset < lines[i].0 {
                        *remaining = rest;
                        continue;
                    }
                    if offset < lines[i].1 {
                        hits += 1;
                        continue 'next_child;
                    }
                    // Move to the first line that ends after this candidate.
                    while i < lines.len() && offset >= lines[i].1 {
                        i += 1;
                    }
                    continue 'next_line;
                }
            }
            // Any line with matches from all children decides.
            if hits == children.len() {
                return MatchState::Found;
            }
            i += 1;
        }
        MatchState::NotFound
    }

    /// Go visitMatches: the atoms that can contribute matches. And/or
    /// children count only when found; negations, no-visit and file-name
    /// subtrees are skipped.
    fn visit_matches(&self, known: &Known, visit: &mut impl FnMut(&MatchTree<'s>)) {
        match &self.node {
            Node::And(children) | Node::AndLine { children, .. } | Node::Or(children) => {
                for child in children {
                    if known.get(child.id) == Verdict::Decided(Decision::Found) {
                        child.visit_matches(known, visit);
                    }
                }
            }
            Node::Not(_) | Node::NoVisit(_) | Node::FileName(_) => {}
            _ => visit(self),
        }
    }
}

impl NodeId {
    pub(crate) fn next(self) -> NodeId {
        NodeId(self.0 + 1)
    }
}
