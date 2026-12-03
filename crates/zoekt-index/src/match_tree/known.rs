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
