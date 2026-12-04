//! Go's language docMatchTree: documents whose language is the queried one.

use crate::corpus::DocId;
use crate::match_tree::MatchState;
use crate::match_tree::cursor::{DocCursor, NextDoc};
use crate::match_tree::known::Decision;
use crate::shard::data::Shard;

#[derive(Debug)]
pub(crate) struct LanguageMatchTree<'s> {
    shard: &'s Shard,
    language: zoekt_lang::Language,
    cursor: DocCursor,
}

impl<'s> LanguageMatchTree<'s> {
    /// The language must be in the shard's language map; the builder maps
    /// an unknown language to a no-match tree.
    pub(crate) fn new(shard: &'s Shard, language: zoekt_lang::Language) -> LanguageMatchTree<'s> {
        LanguageMatchTree {
            shard,
            language,
            cursor: DocCursor::default(),
        }
    }

    pub(crate) fn next_doc(&self) -> NextDoc {
        self.cursor
            .scan(self.shard.num_docs(), |doc| self.decide(doc))
    }

    pub(crate) fn prepare(&mut self, doc: DocId) {
        self.cursor = DocCursor::At(doc);
    }

    pub(crate) fn matches(&self, doc: DocId) -> MatchState {
        match self.decide(doc) {
            Decision::Found => MatchState::Found,
            Decision::NotFound => MatchState::NotFound,
        }
    }

    /// The language map is a bijection, so comparing names is Go's
    /// comparison of language codes.
    fn decide(&self, doc: DocId) -> Decision {
        if self.shard.language(doc) == self.language.as_str() {
            Decision::Found
        } else {
            Decision::NotFound
        }
    }
}
