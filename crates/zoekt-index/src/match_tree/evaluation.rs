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
