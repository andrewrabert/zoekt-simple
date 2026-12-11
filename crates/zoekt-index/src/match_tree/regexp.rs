//! Go regexpMatchTree: runs the regular expression over the whole file
//! name or content, at the highest cost.

use crate::corpus::{DocId, RuneOffset};
use crate::eval::candidate::{CandidateMatch, MatchSource, ScoreWeight};
use crate::eval::content::ContentProvider;
use crate::eval::error::MatchTreeError;
use crate::eval::sections::SectionOverlap;
use crate::file_match::MatchSite;
use crate::match_tree::cursor::{DocCursor, NextDoc};
use crate::match_tree::evaluation::Evaluation;
use crate::match_tree::known::{Decision, Verdict};
use crate::match_tree::{Cost, MatchState};
use crate::position::{ByteLen, ByteOffset};

#[derive(Debug)]
pub(crate) struct RegexpMatchTree {
    regex: zoekt_query::GoRegex,
    corpus: MatchSite,
    cursor: DocCursor,
    found: Evaluation,
}

impl RegexpMatchTree {
    /// Go newRegexpMatchTree.
    pub(crate) fn new(q: &zoekt_query::RegexpQuery) -> Result<RegexpMatchTree, MatchTreeError> {
        Ok(RegexpMatchTree {
            regex: RegexpMatchTree::compile(q)?,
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

        content.stats_mut().regexps_considered += 1;
        let data = content.data(self.corpus);
        let found = self
            .regex
            .find_all(data)
            .into_iter()
            .map(|range| CandidateMatch {
                source: MatchSource::Regexp,
                corpus: self.corpus,
                rune_offset: RuneOffset(0),
                byte_offset: ByteOffset(range.start as u32),
                len: ByteLen((range.end - range.start) as u32),
                symbol: SectionOverlap::Outside,
                weight: ScoreWeight::One,
            })
            .collect::<Vec<_>>();
        let state = MatchState::from_found(&found);
        self.found = Evaluation::Done(found);
        state
    }

    /// Go regexpPattern + regexpCache.compile. Each shard compiles its own
    /// copy; Go's process-wide cache only shares the compiled value.
    pub(crate) fn compile(
        q: &zoekt_query::RegexpQuery,
    ) -> Result<zoekt_query::GoRegex, MatchTreeError> {
        zoekt_query::GoRegex::try_from(q).map_err(MatchTreeError::InvalidRegexp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use zoekt_query::{Case, Flags, Regexp, RegexpQuery, Scope};

    use crate::match_tree::tests::{document, shard};

    fn query(pattern: &str, case: Case, scope: Scope) -> RegexpQuery {
        RegexpQuery {
            regexp: Regexp::parse(pattern, Flags::PERL).unwrap(),
            case,
            scope,
        }
    }

    #[test]
    fn needs_regexp_cost_before_running() {
        let (_dir, shard) = shard(vec![document("a.txt", "hello\n", &["main"])]);
        let mut tree =
            RegexpMatchTree::new(&query("hel+o", Case::Sensitive, Scope::Content)).unwrap();
        let mut content = ContentProvider::new(&shard);
        tree.prepare(DocId(0));
        content.set_document(DocId(0));
        for cost in [Cost::Const, Cost::Memory, Cost::Content] {
            assert_eq!(
                tree.matches(&mut content, cost),
                MatchState::NeedsHigherCost
            );
        }
        assert_eq!(content.into_stats().regexps_considered, 0);
    }

    #[test]
    fn finds_every_match_in_the_content() {
        let (_dir, shard) = shard(vec![document("a.txt", "helo hello heo\n", &["main"])]);
        let mut tree =
            RegexpMatchTree::new(&query("hel+o", Case::Sensitive, Scope::Content)).unwrap();
        let mut content = ContentProvider::new(&shard);
        tree.prepare(DocId(0));
        content.set_document(DocId(0));
        assert_eq!(tree.matches(&mut content, Cost::Regexp), MatchState::Found);
        assert_eq!(
            tree.found()
                .iter()
                .map(|c| (c.corpus, c.byte_offset, c.len))
                .collect::<Vec<_>>(),
            vec![
                (MatchSite::Content, ByteOffset(0), ByteLen(4)),
                (MatchSite::Content, ByteOffset(5), ByteLen(5)),
            ]
        );
    }

    #[test]
    fn evaluates_once_per_document() {
        let (_dir, shard) = shard(vec![
            document("a.txt", "hello\n", &["main"]),
            document("b.txt", "nothing\n", &["main"]),
        ]);
        let mut tree =
            RegexpMatchTree::new(&query("hel+o", Case::Sensitive, Scope::Content)).unwrap();
        let mut content = ContentProvider::new(&shard);
        tree.prepare(DocId(0));
        content.set_document(DocId(0));
        assert_eq!(tree.matches(&mut content, Cost::Regexp), MatchState::Found);
        assert_eq!(tree.matches(&mut content, Cost::Const), MatchState::Found);
        assert_eq!(content.stats_mut().regexps_considered, 1);

        tree.prepare(DocId(1));
        content.set_document(DocId(1));
        assert!(tree.found().is_empty());
        assert_eq!(
            tree.matches(&mut content, Cost::Regexp),
            MatchState::NotFound
        );
        assert_eq!(
            tree.matches(&mut content, Cost::Const),
            MatchState::NotFound
        );
        assert_eq!(content.into_stats().regexps_considered, 2);
    }

    #[test]
    fn case_insensitive_query_matches_any_case() {
        let (_dir, shard) = shard(vec![document("a.txt", "HeLLo\n", &["main"])]);
        let mut sensitive =
            RegexpMatchTree::new(&query("hel+o", Case::Sensitive, Scope::Content)).unwrap();
        let mut insensitive =
            RegexpMatchTree::new(&query("hel+o", Case::Insensitive, Scope::Content)).unwrap();
        let mut content = ContentProvider::new(&shard);
        sensitive.prepare(DocId(0));
        insensitive.prepare(DocId(0));
        content.set_document(DocId(0));
        assert_eq!(
            sensitive.matches(&mut content, Cost::Regexp),
            MatchState::NotFound
        );
        assert_eq!(
            insensitive.matches(&mut content, Cost::Regexp),
            MatchState::Found
        );
    }

    #[test]
    fn file_name_scope_searches_the_name() {
        let (_dir, shard) = shard(vec![document("src/main.go", "package x\n", &["main"])]);
        let mut tree =
            RegexpMatchTree::new(&query("ma+in", Case::Sensitive, Scope::FileName)).unwrap();
        let mut content = ContentProvider::new(&shard);
        tree.prepare(DocId(0));
        content.set_document(DocId(0));
        assert_eq!(tree.matches(&mut content, Cost::Regexp), MatchState::Found);
        assert_eq!(
            tree.found()
                .iter()
                .map(|c| (c.corpus, c.byte_offset, c.len))
                .collect::<Vec<_>>(),
            vec![(MatchSite::FileName, ByteOffset(4), ByteLen(4))]
        );
        assert_eq!(content.into_stats().files_loaded, 0);
    }

    #[test]
    fn visits_every_document_in_turn() {
        let mut tree = RegexpMatchTree::new(&query("x", Case::Sensitive, Scope::Content)).unwrap();
        assert_eq!(tree.next_doc(), NextDoc::At(DocId(0)));
        tree.prepare(DocId(3));
        assert_eq!(tree.next_doc(), NextDoc::At(DocId(4)));
    }
}
