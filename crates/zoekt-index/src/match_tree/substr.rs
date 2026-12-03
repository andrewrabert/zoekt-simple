//! Go substrMatchTree (index/matchtree.go) with its ngramIterationResults
//! iterator (index/indexdata.go).

use std::sync::Arc;

use crate::corpus::DocId;
use crate::eval::candidate::{CandidateMatch, SubstrAt, SubstrPattern};
use crate::eval::content::ContentProvider;
use crate::file_match::MatchSite;
use crate::hits::ngram_docs::NgramDocIterator;
use crate::match_tree::cursor::NextDoc;
use crate::match_tree::evaluation::Verification;
use crate::match_tree::no_match::NoMatchTree;
use crate::match_tree::{Cost, MatchState};
use crate::stats::Stats;

/// The ngram iterator of a substring, or a no-match tree when one of its
/// ngrams does not occur in the shard.
#[derive(Debug)]
pub(crate) enum NgramMatches<'s> {
    Absent(NoMatchTree),
    Present(NgramDocIterator<'s>),
}

/// The outcome of pruning a substring tree.
#[derive(Debug)]
pub(crate) enum SubstrPossibility<'s> {
    Possible(SubstrMatchTree<'s>),
    Impossible,
}

#[derive(Debug)]
pub(crate) struct SubstrMatchTree<'s> {
    pattern: Arc<SubstrPattern>,
    corpus: MatchSite,
    ngrams: NgramMatches<'s>,
    current: Vec<CandidateMatch>,
    verification: Verification,
}

impl<'s> SubstrMatchTree<'s> {
    pub(crate) fn new(
        pattern: Arc<SubstrPattern>,
        corpus: MatchSite,
        ngrams: NgramMatches<'s>,
    ) -> SubstrMatchTree<'s> {
        SubstrMatchTree {
            pattern,
            corpus,
            ngrams,
            current: Vec::new(),
            verification: Verification::default(),
        }
    }

    pub(crate) fn pattern(&self) -> &SubstrPattern {
        &self.pattern
    }

    pub(crate) fn corpus(&self) -> MatchSite {
        self.corpus
    }

    pub(crate) fn current(&self) -> &[CandidateMatch] {
        &self.current
    }

    pub(crate) fn current_mut(&mut self) -> &mut Vec<CandidateMatch> {
        &mut self.current
    }

    pub(crate) fn next_doc(&mut self) -> NextDoc {
        match &mut self.ngrams {
            NgramMatches::Absent(_) => NextDoc::End,
            NgramMatches::Present(iter) => iter.next_doc(),
        }
    }

    /// Collect the ngram candidates of doc; they are verified by matches.
    pub(crate) fn prepare(&mut self, doc: DocId) {
        self.current = match &mut self.ngrams {
            NgramMatches::Absent(_) => Vec::new(),
            NgramMatches::Present(iter) => {
                iter.prepare(doc);
                iter.candidates(&self.pattern, self.corpus)
            }
        };
        self.verification = Verification::Pending;
    }

    /// Verify the candidates against the document: file names from
    /// Memory cost on, contents from Content cost on.
    pub(crate) fn matches(&mut self, content: &mut ContentProvider<'s>, cost: Cost) -> MatchState {
        if self.verification == Verification::Done {
            return MatchState::from_found(&self.current);
        }
        if self.current.is_empty() {
            return MatchState::NotFound;
        }
        let needed = match self.corpus {
            MatchSite::FileName => Cost::Memory,
            MatchSite::Content => Cost::Content,
        };
        if cost < needed {
            return MatchState::NeedsHigherCost;
        }

        let candidates = std::mem::take(&mut self.current);
        for mut candidate in candidates {
            if candidate.byte_offset.0 == 0 && candidate.rune_offset.0 > 0 {
                candidate.byte_offset =
                    content.find_offset(candidate.corpus, candidate.rune_offset);
            }
            let data = content.data(candidate.corpus);
            match self
                .pattern
                .match_at(data, candidate.byte_offset, candidate.corpus)
            {
                Ok(SubstrAt::Match(len)) => {
                    candidate.len = len;
                    self.current.push(candidate);
                }
                Ok(SubstrAt::Mismatch) => {}
                Err(kind) => content.corrupt(kind),
            }
        }
        self.verification = Verification::Done;
        MatchState::from_found(&self.current)
    }

    pub(crate) fn update_stats(&mut self, stats: &mut Stats) {
        match &mut self.ngrams {
            NgramMatches::Absent(no_match) => no_match.update_stats(stats),
            NgramMatches::Present(iter) => iter.update_stats(stats),
        }
    }

    /// Go pruneMatchTree: a substring with an absent ngram can never match.
    pub(crate) fn into_possible(self) -> SubstrPossibility<'s> {
        match self.ngrams {
            NgramMatches::Absent(_) => SubstrPossibility::Impossible,
            NgramMatches::Present(_) => SubstrPossibility::Possible(self),
        }
    }
}
