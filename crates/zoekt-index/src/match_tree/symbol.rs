//! Go symbolRegexpMatchTree and symbolSubstrMatchTree: matches restricted
//! to the symbol sections of a document.

use crate::corpus::{DocId, RuneOffset};
use crate::eval::candidate::{CandidateMatch, MatchSource, ScoreWeight, SectionIndex};
use crate::eval::content::ContentProvider;
use crate::eval::error::MatchTreeError;
use crate::eval::sections::SectionOverlap;
use crate::file_match::MatchSite;
use crate::match_tree::evaluation::Evaluation;
use crate::match_tree::known::{Decision, Verdict};
use crate::match_tree::regexp::RegexpMatchTree;
use crate::match_tree::substr::SubstrMatchTree;
use crate::match_tree::{Cost, MatchState, MatchTree};
use crate::position::{ByteLen, ByteOffset};
use crate::shard::data::Shard;

/// What a symbol section has to match: anything (Go's isRegexpAll, `.*`),
/// or a regular expression.
#[derive(Debug, Clone)]
pub(crate) enum SymbolPattern {
    Any,
    Regexp(zoekt_query::GoRegex),
}

#[derive(Debug)]
pub(crate) struct SymbolRegexpMatchTree<'s> {
    child: Box<MatchTree<'s>>,
    pattern: SymbolPattern,
    found: Evaluation,
}

#[derive(Debug)]
pub(crate) struct SymbolSubstrMatchTree<'s> {
    substr: SubstrMatchTree<'s>,
    shard: &'s Shard,
    pattern_runes: u32,
    section_cursor: usize,
}

impl SymbolPattern {
    /// Compile the query (compile errors surface even for `.*`), then
    /// recognize a match-everything regexp.
    pub(crate) fn new(q: &zoekt_query::RegexpQuery) -> Result<SymbolPattern, MatchTreeError> {
        use zoekt_query::Node;

        let regex = RegexpMatchTree::compile(q)?;

        // Go isRegexpAll: .* or (?s:.*), possibly inside captures or
        // one-element concatenations.
        let mut re = &q.regexp;
        loop {
            match &re.node {
                Node::Star(sub) => {
                    return Ok(match sub.node {
                        Node::AnyChar | Node::AnyCharNotNl => SymbolPattern::Any,
                        _ => SymbolPattern::Regexp(regex),
                    });
                }
                Node::Capture { sub, .. } => re = sub.as_ref(),
                Node::Concat(subs) if subs.len() == 1 => re = &subs[0],
                _ => return Ok(SymbolPattern::Regexp(regex)),
            }
        }
    }
}

impl<'s> SymbolRegexpMatchTree<'s> {
    /// child is the regexp's approximation, which picks the documents.
    pub(crate) fn new(child: MatchTree<'s>, pattern: SymbolPattern) -> SymbolRegexpMatchTree<'s> {
        SymbolRegexpMatchTree {
            child: Box::new(child),
            pattern,
            found: Evaluation::default(),
        }
    }

    pub(crate) fn child_mut(&mut self) -> &mut MatchTree<'s> {
        &mut self.child
    }

    pub(crate) fn found(&self) -> &[CandidateMatch] {
        self.found.found()
    }

    pub(crate) fn prepare(&mut self, doc: DocId) {
        self.found = Evaluation::Pending;
        self.child.prepare(doc);
    }

    /// The first match of the pattern in every symbol section.
    pub(crate) fn matches(&mut self, content: &mut ContentProvider<'s>, cost: Cost) -> MatchState {
        match self.found.state() {
            Verdict::Decided(Decision::Found) => return MatchState::Found,
            Verdict::Decided(Decision::NotFound) => return MatchState::NotFound,
            Verdict::Pending => {}
        }
        if cost < Cost::Regexp {
            return MatchState::NeedsHigherCost;
        }

        let data = content.data(MatchSite::Content);
        let sections = content.sections();
        let mut found = Vec::new();
        for (i, section) in sections.as_slice().iter().enumerate() {
            let (start, end) = match &self.pattern {
                SymbolPattern::Any => (0, section.end.0.wrapping_sub(section.start.0) as usize),
                SymbolPattern::Regexp(regex) => {
                    match regex.find(&data[section.start.0 as usize..section.end.0 as usize]) {
                        zoekt_query::FirstMatch::At(range) => (range.start, range.end),
                        zoekt_query::FirstMatch::Absent => continue,
                    }
                }
            };
            found.push(CandidateMatch {
                source: MatchSource::Regexp,
                corpus: MatchSite::Content,
                rune_offset: RuneOffset(0),
                byte_offset: ByteOffset(section.start.0.wrapping_add(start as u32)),
                len: ByteLen((end - start) as u32),
                symbol: SectionOverlap::Section(SectionIndex(i as u32)),
                weight: ScoreWeight::One,
            });
        }

        let state = MatchState::from_found(&found);
        self.found = Evaluation::Done(found);
        state
    }
}

impl<'s> SymbolSubstrMatchTree<'s> {
    pub(crate) fn new(substr: SubstrMatchTree<'s>, shard: &'s Shard) -> SymbolSubstrMatchTree<'s> {
        let pattern_runes = substr.pattern().rune_count();
        SymbolSubstrMatchTree {
            substr,
            shard,
            pattern_runes,
            section_cursor: 0,
        }
    }

    pub(crate) fn substr(&self) -> &SubstrMatchTree<'s> {
        &self.substr
    }

    pub(crate) fn substr_mut(&mut self) -> &mut SubstrMatchTree<'s> {
        &mut self.substr
    }

    /// Keep only the substring candidates that lie inside one of the
    /// document's symbol sections, tagged with that section.
    pub(crate) fn prepare(&mut self, doc: DocId) {
        self.substr.prepare(doc);

        let file_end_runes = self.shard.end_runes(MatchSite::Content);
        let file_start = if doc.0 > 0 {
            file_end_runes[doc.0 as usize - 1].0
        } else {
            0
        };

        let all_sections = self.shard.rune_doc_sections();
        let file_end_symbol = self.shard.file_end_symbol();
        let sections = match file_end_symbol.last() {
            Some(&most) if !all_sections.is_empty() && most as usize == all_sections.len() => {
                &all_sections[file_end_symbol[doc.0 as usize] as usize
                    ..file_end_symbol[doc.0 as usize + 1] as usize]
            }
            _ if !all_sections.is_empty() => {
                while self.section_cursor < all_sections.len()
                    && all_sections[self.section_cursor].start.0 < file_start
                {
                    self.section_cursor += 1;
                }
                let file_end = file_end_runes[doc.0 as usize].0;
                let mut symbol_end = self.section_cursor;
                while symbol_end < all_sections.len() && all_sections[symbol_end].start.0 < file_end
                {
                    symbol_end += 1;
                }
                &all_sections[self.section_cursor..symbol_end]
            }
            _ => &[],
        };

        let pattern_runes = self.pattern_runes;
        let candidates = std::mem::take(self.substr.current_mut());
        let mut candidates = candidates.into_iter().peekable();
        let mut trimmed = Vec::new();
        let mut section_idx = 0;
        while section_idx < sections.len() {
            let Some(candidate) = candidates.peek_mut() else {
                break;
            };
            let section = sections[section_idx];
            let start = file_start.wrapping_add(candidate.rune_offset.0);
            let end = start.wrapping_add(pattern_runes);
            if start >= section.end.0 {
                section_idx += 1;
                continue;
            }
            if start < section.start.0 {
                candidates.next();
                continue;
            }
            if end <= section.end.0 {
                candidate.symbol = SectionOverlap::Section(SectionIndex(section_idx as u32));
                if let Some(candidate) = candidates.next() {
                    trimmed.push(candidate);
                }
                continue;
            }
            candidates.next();
        }
        *self.substr.current_mut() = trimmed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Arc;

    use zoekt_query::{Case, Flags, Regexp, RegexpQuery, Scope};

    use crate::doc_section::ByteSection;
    use crate::document::DocumentSymbol;
    use crate::eval::candidate::SubstrPattern;
    use crate::file_match::Symbol;
    use crate::match_tree::cursor::DocCursor;
    use crate::match_tree::tests::{document, matching_docs, shard};
    use crate::match_tree::{Node, NodeId};

    fn query(pattern: &str) -> RegexpQuery {
        RegexpQuery {
            regexp: Regexp::parse(pattern, Flags::PERL).unwrap(),
            case: Case::Sensitive,
            scope: Scope::Content,
        }
    }

    /// Document 0 mentions hello in a comment and defines the symbols
    /// hello (bytes 14..19) and world (bytes 30..35); document 1 mentions
    /// hello but defines no symbol.
    fn symbols() -> (tempfile::TempDir, Shard) {
        let mut defining = document(
            "main.go",
            "// hello\nfunc hello() {}\nfunc world() {}\n",
            &["main"],
        );
        defining.symbols = [("hello", 14), ("world", 30)]
            .into_iter()
            .map(|(name, start)| DocumentSymbol {
                section: ByteSection {
                    start: ByteOffset(start),
                    end: ByteOffset(start + 5),
                },
                symbol: Symbol {
                    sym: name.to_owned(),
                    kind: "function".to_owned(),
                    ..Symbol::default()
                },
            })
            .collect();
        shard(vec![
            defining,
            document("notes.txt", "hello there\n", &["main"]),
        ])
    }

    #[test]
    fn match_everything_regexps_are_any_symbol() {
        for pattern in [".*", "(.*)", "(?s:.*)", "((.*))"] {
            assert!(
                matches!(
                    SymbolPattern::new(&query(pattern)).unwrap(),
                    SymbolPattern::Any
                ),
                "{pattern}"
            );
        }
    }

    #[test]
    fn other_regexps_are_symbol_regexps() {
        for pattern in [".+", "a.*", "[a-z]*", "hel+o"] {
            assert!(
                matches!(
                    SymbolPattern::new(&query(pattern)).unwrap(),
                    SymbolPattern::Regexp(_)
                ),
                "{pattern}"
            );
        }
    }

    #[test]
    fn substring_keeps_only_candidates_inside_symbols() {
        let (_dir, shard) = symbols();
        let pattern = Arc::new(SubstrPattern::new("hello", Case::Sensitive));
        let ngrams = shard.ngram_matches(&pattern, MatchSite::Content).unwrap();
        let mut tree = SymbolSubstrMatchTree::new(
            SubstrMatchTree::new(pattern, MatchSite::Content, ngrams),
            &shard,
        );
        let mut content = ContentProvider::new(&shard);
        tree.prepare(DocId(0));
        content.set_document(DocId(0));
        assert_eq!(
            tree.substr()
                .current()
                .iter()
                .map(|c| (c.rune_offset, c.symbol))
                .collect::<Vec<_>>(),
            vec![(RuneOffset(14), SectionOverlap::Section(SectionIndex(0)))]
        );
        assert_eq!(
            tree.substr_mut().matches(&mut content, Cost::Content),
            MatchState::Found
        );
        assert_eq!(tree.substr().current()[0].byte_offset, ByteOffset(14));
    }

    #[test]
    fn substring_in_a_later_symbol_is_tagged_with_that_section() {
        let (_dir, shard) = symbols();
        let pattern = Arc::new(SubstrPattern::new("orl", Case::Sensitive));
        let ngrams = shard.ngram_matches(&pattern, MatchSite::Content).unwrap();
        let mut tree = SymbolSubstrMatchTree::new(
            SubstrMatchTree::new(pattern, MatchSite::Content, ngrams),
            &shard,
        );
        tree.prepare(DocId(0));
        assert_eq!(
            tree.substr()
                .current()
                .iter()
                .map(|c| (c.rune_offset, c.symbol))
                .collect::<Vec<_>>(),
            vec![(RuneOffset(31), SectionOverlap::Section(SectionIndex(1)))]
        );
    }

    #[test]
    fn substring_crossing_a_symbol_end_is_dropped() {
        let (_dir, shard) = symbols();
        let pattern = Arc::new(SubstrPattern::new("hello(", Case::Sensitive));
        let ngrams = shard.ngram_matches(&pattern, MatchSite::Content).unwrap();
        let mut tree = SymbolSubstrMatchTree::new(
            SubstrMatchTree::new(pattern, MatchSite::Content, ngrams),
            &shard,
        );
        tree.prepare(DocId(0));
        assert!(tree.substr().current().is_empty());
    }

    #[test]
    fn substring_in_a_document_without_symbols_has_no_candidates() {
        let (_dir, shard) = symbols();
        let pattern = Arc::new(SubstrPattern::new("hello", Case::Sensitive));
        let ngrams = shard.ngram_matches(&pattern, MatchSite::Content).unwrap();
        let mut tree = SymbolSubstrMatchTree::new(
            SubstrMatchTree::new(pattern, MatchSite::Content, ngrams),
            &shard,
        );
        let mut content = ContentProvider::new(&shard);
        tree.prepare(DocId(0));
        tree.prepare(DocId(1));
        content.set_document(DocId(1));
        assert!(tree.substr().current().is_empty());
        assert_eq!(
            tree.substr_mut().matches(&mut content, Cost::Content),
            MatchState::NotFound
        );
    }

    #[test]
    fn any_symbol_pattern_matches_each_whole_section() {
        let (_dir, shard) = symbols();
        let child = MatchTree::new(NodeId::default(), Node::BruteForce(DocCursor::default()));
        let mut tree = SymbolRegexpMatchTree::new(child, SymbolPattern::new(&query(".*")).unwrap());
        let mut content = ContentProvider::new(&shard);
        tree.prepare(DocId(0));
        content.set_document(DocId(0));
        assert_eq!(
            tree.matches(&mut content, Cost::Content),
            MatchState::NeedsHigherCost
        );
        assert_eq!(tree.matches(&mut content, Cost::Regexp), MatchState::Found);
        assert_eq!(
            tree.found()
                .iter()
                .map(|c| (c.byte_offset, c.len, c.symbol))
                .collect::<Vec<_>>(),
            vec![
                (
                    ByteOffset(14),
                    ByteLen(5),
                    SectionOverlap::Section(SectionIndex(0))
                ),
                (
                    ByteOffset(30),
                    ByteLen(5),
                    SectionOverlap::Section(SectionIndex(1))
                ),
            ]
        );
    }

    #[test]
    fn symbol_regexp_takes_the_first_match_in_each_section() {
        let (_dir, shard) = symbols();
        let child = MatchTree::new(NodeId::default(), Node::BruteForce(DocCursor::default()));
        let mut tree = SymbolRegexpMatchTree::new(child, SymbolPattern::new(&query("l+")).unwrap());
        let mut content = ContentProvider::new(&shard);
        tree.prepare(DocId(0));
        content.set_document(DocId(0));
        assert_eq!(tree.matches(&mut content, Cost::Regexp), MatchState::Found);
        assert_eq!(
            tree.found()
                .iter()
                .map(|c| (c.byte_offset, c.len, c.symbol))
                .collect::<Vec<_>>(),
            vec![
                (
                    ByteOffset(16),
                    ByteLen(2),
                    SectionOverlap::Section(SectionIndex(0))
                ),
                (
                    ByteOffset(33),
                    ByteLen(1),
                    SectionOverlap::Section(SectionIndex(1))
                ),
            ]
        );
    }

    #[test]
    fn symbol_regexp_ignores_matches_outside_symbols() {
        let (_dir, shard) = symbols();
        let child = MatchTree::new(NodeId::default(), Node::BruteForce(DocCursor::default()));
        let mut tree =
            SymbolRegexpMatchTree::new(child, SymbolPattern::new(&query("func|there")).unwrap());
        let mut content = ContentProvider::new(&shard);
        tree.prepare(DocId(0));
        content.set_document(DocId(0));
        assert_eq!(
            tree.matches(&mut content, Cost::Regexp),
            MatchState::NotFound
        );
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
    }

    #[test]
    fn symbol_queries_match_only_defining_documents() {
        let (_dir, shard) = symbols();
        assert_eq!(matching_docs(&shard, "sym:hello"), vec![0]);
        assert_eq!(matching_docs(&shard, "sym:wor"), vec![0]);
        assert_eq!(matching_docs(&shard, "sym:there"), Vec::<u32>::new());
        assert_eq!(matching_docs(&shard, "sym:hel+o"), vec![0]);
        assert_eq!(matching_docs(&shard, "sym:he"), vec![0]);
    }
}
