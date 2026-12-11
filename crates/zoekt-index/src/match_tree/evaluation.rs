//! Per-document evaluation state of the regexp-like leaf trees (Go's
//! found/reEvaluated pair) and of substring verification (contEvaluated).

use crate::eval::candidate::CandidateMatch;
use crate::match_tree::known::{Decision, Verdict};

#[derive(Debug, Clone, Default)]
pub(crate) enum Evaluation {
    #[default]
    Pending,
    Done(Vec<CandidateMatch>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Verification {
    #[default]
    Pending,
    Done,
}

impl Evaluation {
    pub(crate) fn found(&self) -> &[CandidateMatch] {
        match self {
            Evaluation::Pending => &[],
            Evaluation::Done(found) => found,
        }
    }

    pub(crate) fn state(&self) -> Verdict {
        match self {
            Evaluation::Pending => Verdict::Pending,
            Evaluation::Done(found) if found.is_empty() => Verdict::Decided(Decision::NotFound),
            Evaluation::Done(_) => Verdict::Decided(Decision::Found),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::corpus::RuneOffset;
    use crate::eval::candidate::{MatchSource, ScoreWeight};
    use crate::eval::sections::SectionOverlap;
    use crate::file_match::MatchSite;
    use crate::position::{ByteLen, ByteOffset};

    #[test]
    fn pending_evaluation_is_undecided_and_has_no_matches() {
        let pending = Evaluation::default();
        assert_eq!(pending.state(), Verdict::Pending);
        assert!(pending.found().is_empty());
    }

    #[test]
    fn evaluation_without_matches_is_not_found() {
        assert_eq!(
            Evaluation::Done(Vec::new()).state(),
            Verdict::Decided(Decision::NotFound)
        );
    }

    #[test]
    fn evaluation_with_matches_is_found_and_keeps_them() {
        let done = Evaluation::Done(vec![CandidateMatch {
            source: MatchSource::Regexp,
            corpus: MatchSite::Content,
            rune_offset: RuneOffset(0),
            byte_offset: ByteOffset(3),
            len: ByteLen(2),
            symbol: SectionOverlap::Outside,
            weight: ScoreWeight::One,
        }]);
        assert_eq!(done.state(), Verdict::Decided(Decision::Found));
        assert_eq!(
            done.found()
                .iter()
                .map(|c| (c.byte_offset, c.len))
                .collect::<Vec<_>>(),
            vec![(ByteOffset(3), ByteLen(2))]
        );
    }

    #[test]
    fn verification_starts_pending() {
        assert_eq!(Verification::default(), Verification::Pending);
    }
}
