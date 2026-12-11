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

#[cfg(test)]
mod tests {
    use super::*;

    use zoekt_query::Case;

    use crate::match_tree::tests::{document, shard};
    use crate::position::{ByteLen, ByteOffset};

    #[test]
    fn substring_with_an_absent_ngram_is_impossible() {
        let (_dir, shard) = shard(vec![document("a.txt", "hello\n", &["main"])]);
        let pattern = Arc::new(SubstrPattern::new("ZZZ", Case::Sensitive));
        let ngrams = shard.ngram_matches(&pattern, MatchSite::Content).unwrap();
        let mut tree = SubstrMatchTree::new(pattern, MatchSite::Content, ngrams);
        assert_eq!(tree.next_doc(), NextDoc::End);
        let mut stats = Stats::default();
        tree.update_stats(&mut stats);
        assert_eq!(stats.ngram_lookups, 1);
        assert!(matches!(
            tree.into_possible(),
            SubstrPossibility::Impossible
        ));
    }

    #[test]
    fn substring_with_present_ngrams_is_possible() {
        let (_dir, shard) = shard(vec![document("a.txt", "hello\n", &["main"])]);
        let pattern = Arc::new(SubstrPattern::new("hello", Case::Sensitive));
        let ngrams = shard.ngram_matches(&pattern, MatchSite::Content).unwrap();
        let tree = SubstrMatchTree::new(pattern, MatchSite::Content, ngrams);
        let SubstrPossibility::Possible(tree) = tree.into_possible() else {
            panic!("every ngram of hello is present");
        };
        assert_eq!(tree.pattern().bytes(), b"hello");
    }

    #[test]
    fn walks_the_documents_holding_the_ngrams() {
        let (_dir, shard) = shard(vec![
            document("a.txt", "goodbye\n", &["main"]),
            document("b.txt", "hello\n", &["main"]),
            document("c.txt", "nothing\n", &["main"]),
            document("d.txt", "say hello\n", &["main"]),
        ]);
        let pattern = Arc::new(SubstrPattern::new("hello", Case::Sensitive));
        let ngrams = shard.ngram_matches(&pattern, MatchSite::Content).unwrap();
        let mut tree = SubstrMatchTree::new(pattern, MatchSite::Content, ngrams);
        assert_eq!(tree.next_doc(), NextDoc::At(DocId(1)));
        tree.prepare(DocId(1));
        assert_eq!(tree.next_doc(), NextDoc::At(DocId(3)));
        tree.prepare(DocId(3));
        assert_eq!(tree.next_doc(), NextDoc::End);
    }

    #[test]
    fn verifies_candidates_against_content_at_content_cost() {
        let (_dir, shard) = shard(vec![document("a.txt", "Hello hello HELLO\n", &["main"])]);
        let pattern = Arc::new(SubstrPattern::new("hello", Case::Insensitive));
        let ngrams = shard.ngram_matches(&pattern, MatchSite::Content).unwrap();
        let mut tree = SubstrMatchTree::new(pattern, MatchSite::Content, ngrams);
        let mut content = ContentProvider::new(&shard);
        tree.prepare(DocId(0));
        content.set_document(DocId(0));
        assert_eq!(tree.current().len(), 3);
        assert_eq!(
            tree.matches(&mut content, Cost::Memory),
            MatchState::NeedsHigherCost
        );
        assert_eq!(tree.matches(&mut content, Cost::Content), MatchState::Found);
        assert_eq!(
            tree.current()
                .iter()
                .map(|c| (c.byte_offset, c.len))
                .collect::<Vec<_>>(),
            vec![
                (ByteOffset(0), ByteLen(5)),
                (ByteOffset(6), ByteLen(5)),
                (ByteOffset(12), ByteLen(5)),
            ]
        );
    }

    #[test]
    fn case_sensitive_verification_drops_other_cases() {
        let (_dir, shard) = shard(vec![document("a.txt", "Hello hello HELLO\n", &["main"])]);
        let pattern = Arc::new(SubstrPattern::new("hello", Case::Sensitive));
        let ngrams = shard.ngram_matches(&pattern, MatchSite::Content).unwrap();
        let mut tree = SubstrMatchTree::new(pattern, MatchSite::Content, ngrams);
        let mut content = ContentProvider::new(&shard);
        tree.prepare(DocId(0));
        content.set_document(DocId(0));
        assert_eq!(tree.matches(&mut content, Cost::Content), MatchState::Found);
        assert_eq!(
            tree.current()
                .iter()
                .map(|c| c.byte_offset)
                .collect::<Vec<_>>(),
            vec![ByteOffset(6)]
        );
        // Verified once: later costs answer from the kept candidates.
        assert_eq!(tree.matches(&mut content, Cost::Const), MatchState::Found);
    }

    #[test]
    fn file_name_candidates_are_verified_at_memory_cost() {
        let (_dir, shard) = shard(vec![document("src/main.go", "package x\n", &["main"])]);
        let pattern = Arc::new(SubstrPattern::new("main", Case::Sensitive));
        let ngrams = shard.ngram_matches(&pattern, MatchSite::FileName).unwrap();
        let mut tree = SubstrMatchTree::new(pattern, MatchSite::FileName, ngrams);
        let mut content = ContentProvider::new(&shard);
        tree.prepare(DocId(0));
        content.set_document(DocId(0));
        assert_eq!(
            tree.matches(&mut content, Cost::Const),
            MatchState::NeedsHigherCost
        );
        assert_eq!(tree.matches(&mut content, Cost::Memory), MatchState::Found);
        assert_eq!(
            tree.current()
                .iter()
                .map(|c| (c.corpus, c.byte_offset))
                .collect::<Vec<_>>(),
            vec![(MatchSite::FileName, ByteOffset(4))]
        );
        assert_eq!(content.into_stats().files_loaded, 0);
    }

    #[test]
    fn document_without_candidates_is_not_found_at_any_cost() {
        let (_dir, shard) = shard(vec![
            document("a.txt", "hello\n", &["main"]),
            document("b.txt", "goodbye\n", &["main"]),
        ]);
        let pattern = Arc::new(SubstrPattern::new("hello", Case::Sensitive));
        let ngrams = shard.ngram_matches(&pattern, MatchSite::Content).unwrap();
        let mut tree = SubstrMatchTree::new(pattern, MatchSite::Content, ngrams);
        let mut content = ContentProvider::new(&shard);
        tree.prepare(DocId(1));
        content.set_document(DocId(1));
        assert!(tree.current().is_empty());
        assert_eq!(
            tree.matches(&mut content, Cost::Const),
            MatchState::NotFound
        );
    }

    #[test]
    fn document_holding_every_ngram_but_not_the_pattern_is_not_found() {
        // abc, bcd and cda all occur, but never as "abcda".
        let (_dir, shard) = shard(vec![document("a.txt", "abcd bcda\n", &["main"])]);
        let pattern = Arc::new(SubstrPattern::new("abcda", Case::Sensitive));
        let ngrams = shard.ngram_matches(&pattern, MatchSite::Content).unwrap();
        let mut tree = SubstrMatchTree::new(pattern, MatchSite::Content, ngrams);
        let mut content = ContentProvider::new(&shard);
        tree.prepare(DocId(0));
        content.set_document(DocId(0));
        assert_eq!(
            tree.matches(&mut content, Cost::Content),
            MatchState::NotFound
        );
        assert!(tree.current().is_empty());
    }
}
