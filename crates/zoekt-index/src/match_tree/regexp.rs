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
    /// Go newRegexpMatchTree: compile "(?i)" (when case-insensitive)
    /// followed by the regexp's text.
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
        let prefix = match q.case {
            zoekt_query::Case::Sensitive => "",
            zoekt_query::Case::Insensitive => "(?i)",
        };
        let pattern = format!("{prefix}{}", q.regexp);
        pattern
            .parse::<zoekt_query::GoRegex>()
            .map_err(|source| MatchTreeError::InvalidRegexp { pattern, source })
    }
}
