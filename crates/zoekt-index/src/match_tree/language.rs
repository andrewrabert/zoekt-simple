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

#[cfg(test)]
mod tests {
    use super::*;

    use zoekt_lang::{Language, LanguageLookup};

    use crate::match_tree::tests::{document, shard};

    fn go() -> Language {
        match Language::resolve("Go") {
            LanguageLookup::Known(language) => language,
            LanguageLookup::Unknown => panic!("Go is a known language"),
        }
    }

    #[test]
    fn walks_the_documents_of_the_language() {
        let (_dir, shard) = shard(vec![
            document("main.go", "package main\n", &["main"]),
            document("notes.txt", "plain text\n", &["main"]),
            document("lib.go", "package lib\n", &["main"]),
        ]);
        let mut tree = LanguageMatchTree::new(&shard, go());
        assert_eq!(tree.next_doc(), NextDoc::At(DocId(0)));
        tree.prepare(DocId(0));
        assert_eq!(tree.next_doc(), NextDoc::At(DocId(2)));
        tree.prepare(DocId(2));
        assert_eq!(tree.next_doc(), NextDoc::End);
    }

    #[test]
    fn matches_only_documents_of_the_language() {
        let (_dir, shard) = shard(vec![
            document("main.go", "package main\n", &["main"]),
            document("notes.txt", "plain text\n", &["main"]),
        ]);
        let tree = LanguageMatchTree::new(&shard, go());
        assert_eq!(tree.matches(DocId(0)), MatchState::Found);
        assert_eq!(tree.matches(DocId(1)), MatchState::NotFound);
    }
}
