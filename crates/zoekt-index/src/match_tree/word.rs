//! Go wordMatchTree: a case-sensitive `\bLITERAL\b` matched without the
//! regexp engine.

use crate::corpus::{DocId, RuneOffset};
use crate::eval::byte_class::WordByte;
use crate::eval::candidate::{CandidateMatch, MatchSource, ScoreWeight};
use crate::eval::content::ContentProvider;
use crate::eval::sections::SectionOverlap;
use crate::file_match::MatchSite;
use crate::match_tree::cursor::{DocCursor, NextDoc};
use crate::match_tree::evaluation::Evaluation;
use crate::match_tree::known::{Decision, Verdict};
use crate::match_tree::{Cost, MatchState};
use crate::position::{ByteLen, ByteOffset};

/// Whether a regexp query is a word query.
#[derive(Debug)]
pub(crate) enum WordForm {
    Word(WordMatchTree),
    NotWord,
}

#[derive(Debug)]
pub(crate) struct WordMatchTree {
    word: Vec<u8>,
    corpus: MatchSite,
    cursor: DocCursor,
    found: Evaluation,
}

impl WordMatchTree {
    /// Go regexpToWordMatchTree: a case-sensitive Concat[\b, literal, \b]
    /// whose literal is not case-folded and starts and ends with a word
    /// character.
    pub(crate) fn from_regexp(q: &zoekt_query::RegexpQuery) -> WordForm {
        use regex_syntax::hir::{HirKind, Look};
        use zoekt_query::{Case, FlagState, Flags};

        if q.case != Case::Sensitive || q.regexp.flags.state(Flags::FOLD_CASE) == FlagState::Set {
            return WordForm::NotWord;
        }
        // The Hir has no captures and its neighbouring literals are merged, so \b(foo)\b is a
        // word too. A literal folded by an inline flag like (?i) is not a literal there.
        let hir = q.regexp.to_hir();
        let HirKind::Concat(subs) = hir.kind() else {
            return WordForm::NotWord;
        };
        let [left, literal, right] = subs.as_slice() else {
            return WordForm::NotWord;
        };
        let (
            HirKind::Look(Look::WordAscii),
            HirKind::Literal(text),
            HirKind::Look(Look::WordAscii),
        ) = (left.kind(), literal.kind(), right.kind())
        else {
            return WordForm::NotWord;
        };
        // \b means a non-word character on each side only if the literal
        // starts and ends with a word character.
        let word = text.0.to_vec();
        match (word.first(), word.last()) {
            (Some(&first), Some(&last))
                if WordByte::from(first) == WordByte::Word
                    && WordByte::from(last) == WordByte::Word => {}
            _ => return WordForm::NotWord,
        }

        WordForm::Word(WordMatchTree {
            word,
            corpus: MatchSite::from(q.scope),
            cursor: DocCursor::default(),
            found: Evaluation::default(),
        })
    }

    pub(crate) fn found(&self) -> &[CandidateMatch] {
        self.found.found()
    }

    pub(crate) fn next_doc(&self) -> NextDoc {
        self.cursor.next_doc()
    }

    pub(crate) fn prepare(&mut self, doc: DocId) {
        self.found = Evaluation::Pending;
        self.cursor = DocCursor::At(doc);
    }

    pub(crate) fn matches(&mut self, content: &mut ContentProvider<'_>, cost: Cost) -> MatchState {
        match self.found.state() {
            Verdict::Decided(Decision::Found) => return MatchState::Found,
            Verdict::Decided(Decision::NotFound) => return MatchState::NotFound,
            Verdict::Pending => {}
        }
        if cost < Cost::Regexp {
            return MatchState::NeedsHigherCost;
        }

        let data = content.data(self.corpus);
        let word_len = self.word.len();
        let mut offset = 0;
        let mut found = Vec::new();
        while let Some(idx) = memchr::memmem::find(&data[offset..], &self.word) {
            let start = offset + idx;
            let end = start + word_len;
            let start_boundary = start < data.len()
                && (start == 0 || WordByte::from(data[start - 1]) == WordByte::Other);
            let end_boundary =
                end > 0 && (end == data.len() || WordByte::from(data[end]) == WordByte::Other);
            if start_boundary && end_boundary {
                found.push(CandidateMatch {
                    source: MatchSource::Regexp,
                    corpus: self.corpus,
                    rune_offset: RuneOffset(0),
                    byte_offset: ByteOffset(start as u32),
                    len: ByteLen(word_len as u32),
                    symbol: SectionOverlap::Outside,
                    weight: ScoreWeight::One,
                });
                offset = end;
            } else {
                offset = start + 1;
            }
        }

        let state = MatchState::from_found(&found);
        self.found = Evaluation::Done(found);
        state
    }
}
