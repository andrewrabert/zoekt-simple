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

#[cfg(test)]
mod tests {
    use super::*;

    use zoekt_query::{Case, Flags, Regexp, RegexpQuery, Scope};

    use crate::match_tree::tests::{document, shard};

    fn query(pattern: &str, case: Case) -> RegexpQuery {
        RegexpQuery {
            regexp: Regexp::parse(pattern, Flags::PERL).unwrap(),
            case,
            scope: Scope::Content,
        }
    }

    #[test]
    fn case_sensitive_bounded_literal_is_a_word() {
        let WordForm::Word(word) = WordMatchTree::from_regexp(&query(r"\bfoo\b", Case::Sensitive))
        else {
            panic!("expected a word");
        };
        assert_eq!(word.word, b"foo");
        assert_eq!(word.corpus, MatchSite::Content);
    }

    #[test]
    fn captured_and_spaced_literals_are_words() {
        for (pattern, expected) in [(r"\b(foo)\b", &b"foo"[..]), (r"\bfoo bar\b", b"foo bar")] {
            let WordForm::Word(word) = WordMatchTree::from_regexp(&query(pattern, Case::Sensitive))
            else {
                panic!("expected {pattern} to be a word");
            };
            assert_eq!(word.word, expected, "{pattern}");
        }
    }

    #[test]
    fn other_regexps_are_not_words() {
        for (pattern, case) in [
            (r"\bfoo\b", Case::Insensitive),
            (r"(?i)\bfoo\b", Case::Sensitive),
            (r"\b(?i:foo)\b", Case::Sensitive),
            (r"\bfoo", Case::Sensitive),
            (r"foo\b", Case::Sensitive),
            (r"\bfoo\B", Case::Sensitive),
            (r"\b-foo\b", Case::Sensitive),
            (r"\bfoo-\b", Case::Sensitive),
            (r"\bfo+\b", Case::Sensitive),
            ("foo", Case::Sensitive),
        ] {
            assert!(
                matches!(
                    WordMatchTree::from_regexp(&query(pattern, case)),
                    WordForm::NotWord
                ),
                "{pattern} {case:?}"
            );
        }
    }

    #[test]
    fn finds_only_occurrences_bounded_by_non_word_bytes() {
        let (_dir, shard) = shard(vec![document(
            "a.txt",
            "foo foobar barfoo foo_x foo.",
            &["main"],
        )]);
        let WordForm::Word(mut word) =
            WordMatchTree::from_regexp(&query(r"\bfoo\b", Case::Sensitive))
        else {
            panic!("expected a word");
        };
        let mut content = ContentProvider::new(&shard);
        word.prepare(DocId(0));
        content.set_document(DocId(0));
        assert_eq!(word.matches(&mut content, Cost::Regexp), MatchState::Found);
        assert_eq!(
            word.found()
                .iter()
                .map(|c| (c.byte_offset, c.len))
                .collect::<Vec<_>>(),
            vec![(ByteOffset(0), ByteLen(3)), (ByteOffset(24), ByteLen(3))]
        );
    }

    #[test]
    fn needs_regexp_cost_and_decides_once_per_document() {
        let (_dir, shard) = shard(vec![
            document("a.txt", "foobar\n", &["main"]),
            document("b.txt", "a foo\n", &["main"]),
        ]);
        let WordForm::Word(mut word) =
            WordMatchTree::from_regexp(&query(r"\bfoo\b", Case::Sensitive))
        else {
            panic!("expected a word");
        };
        let mut content = ContentProvider::new(&shard);
        word.prepare(DocId(0));
        content.set_document(DocId(0));
        assert_eq!(
            word.matches(&mut content, Cost::Content),
            MatchState::NeedsHigherCost
        );
        assert_eq!(
            word.matches(&mut content, Cost::Regexp),
            MatchState::NotFound
        );
        assert_eq!(
            word.matches(&mut content, Cost::Const),
            MatchState::NotFound
        );

        word.prepare(DocId(1));
        content.set_document(DocId(1));
        assert_eq!(word.next_doc(), NextDoc::At(DocId(2)));
        assert_eq!(word.matches(&mut content, Cost::Regexp), MatchState::Found);
        assert_eq!(word.found()[0].byte_offset, ByteOffset(2));
    }
}
