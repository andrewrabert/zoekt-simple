//! Go's `known map[matchTree]bool`: the decided state of match tree nodes
//! for the current document, keyed by node identity.

use std::collections::HashMap;

use crate::match_tree::{MatchState, NodeId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    Found,
    NotFound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Decided(Decision),
    Pending,
}

#[derive(Debug, Default)]
pub(crate) struct Known(HashMap<NodeId, Decision>);

impl Known {
    pub(crate) fn get(&self, id: NodeId) -> Verdict {
        match self.0.get(&id) {
            Some(&decision) => Verdict::Decided(decision),
            None => Verdict::Pending,
        }
    }

    /// Remember a decided state. NeedsHigherCost decides nothing.
    pub(crate) fn record(&mut self, id: NodeId, state: MatchState) {
        match state {
            MatchState::Found => {
                self.0.insert(id, Decision::Found);
            }
            MatchState::NotFound => {
                self.0.insert(id, Decision::NotFound);
            }
            MatchState::NeedsHigherCost => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unrecorded_node_is_pending() {
        assert_eq!(Known::default().get(NodeId::default()), Verdict::Pending);
    }

    #[test]
    fn found_and_not_found_are_remembered_per_node() {
        let mut known = Known::default();
        let first = NodeId::default();
        let second = first.next();
        known.record(first, MatchState::Found);
        known.record(second, MatchState::NotFound);
        assert_eq!(known.get(first), Verdict::Decided(Decision::Found));
        assert_eq!(known.get(second), Verdict::Decided(Decision::NotFound));
        assert_eq!(known.get(second.next()), Verdict::Pending);
    }

    #[test]
    fn needing_higher_cost_decides_nothing() {
        let mut known = Known::default();
        known.record(NodeId::default(), MatchState::NeedsHigherCost);
        assert_eq!(known.get(NodeId::default()), Verdict::Pending);

        known.record(NodeId::default(), MatchState::Found);
        known.record(NodeId::default(), MatchState::NeedsHigherCost);
        assert_eq!(
            known.get(NodeId::default()),
            Verdict::Decided(Decision::Found)
        );
    }
}
