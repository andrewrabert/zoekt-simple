//! Converts ctags tags to symbol byte sections (Go index tagsToSections).

use crate::ctags::tag::Tag;
use crate::doc_section::ByteSection;
use crate::document::DocumentSymbol;
use crate::file_match::Symbol;
use crate::position::ByteOffset;

/// Converts tags to sorted, non-overlapping symbol sections, reusing its
/// newline buffer between documents.
#[derive(Debug, Default)]
pub(crate) struct TagConverter {
    newlines: Vec<u32>,
}

impl TagConverter {
    /// Places each tag on the first occurrence of its name in its line. Tags
    /// outside the content, whose name is not on their line, or that overlap
    /// an earlier symbol are dropped.
    pub(crate) fn convert(&mut self, content: &[u8], tags: &[Tag]) -> Vec<DocumentSymbol> {
        // The offset of every newline, plus the content length when the last
        // line has no newline.
        self.newlines.clear();
        let mut offset = 0;
        let mut rest = content;
        while !rest.is_empty() {
            match memchr::memchr(b'\n', rest) {
                Some(index) => {
                    offset += index;
                    self.newlines.push(offset as u32);
                    rest = &rest[index + 1..];
                    offset += 1;
                }
                None => {
                    self.newlines.push(content.len() as u32);
                    break;
                }
            }
        }

        let mut symbols: Vec<DocumentSymbol> = Vec::with_capacity(tags.len());
        'tags: for tag in tags {
            if tag.line <= 0 {
                continue;
            }
            let Ok(line_index) = usize::try_from(tag.line - 1) else {
                continue;
            };
            if line_index >= self.newlines.len() {
                continue;
            }
            let line_start = if line_index > 0 {
                self.newlines[line_index - 1] as usize + 1
            } else {
                0
            };
            let line_end = self.newlines[line_index] as usize;
            let line = &content[line_start..line_end];

            // Best effort: short names often land on the wrong occurrence.
            let Some(column) = memchr::memmem::find(line, tag.name.as_bytes()) else {
                continue;
            };
            let start = (line_start + column) as u32;
            let end = start + tag.name.len() as u32;

            // Symbols are sorted by construction, and starts mostly increase,
            // so the search usually stops at the last symbol.
            let position = 'search: {
                for index in (0..symbols.len()).rev() {
                    let section = symbols[index].section;
                    if start >= section.end.0 {
                        break 'search index + 1;
                    }
                    if end <= section.start.0 {
                        continue;
                    }
                    continue 'tags;
                }
                0
            };
            symbols.insert(
                position,
                DocumentSymbol {
                    section: ByteSection {
                        start: ByteOffset(start),
                        end: ByteOffset(end),
                    },
                    symbol: Symbol {
                        sym: tag.name.clone(),
                        kind: tag.kind.clone(),
                        parent: tag.parent.clone(),
                        parent_kind: tag.parent_kind.clone(),
                    },
                },
            );
        }
        symbols
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(name: &str, line: i64) -> Tag {
        Tag {
            name: name.to_owned(),
            line,
            kind: "function".to_owned(),
            parent: "Outer".to_owned(),
            parent_kind: "class".to_owned(),
        }
    }

    fn spans(symbols: &[DocumentSymbol]) -> Vec<(String, u32, u32)> {
        symbols
            .iter()
            .map(|symbol| {
                (
                    symbol.symbol.sym.clone(),
                    symbol.section.start.0,
                    symbol.section.end.0,
                )
            })
            .collect()
    }

    #[test]
    fn places_each_tag_on_its_name_in_its_line() {
        let content = b"func foo() {}\nfunc bar() {}\n";
        let symbols = TagConverter::default().convert(content, &[tag("foo", 1), tag("bar", 2)]);
        assert_eq!(
            spans(&symbols),
            [("foo".to_owned(), 5, 8), ("bar".to_owned(), 19, 22)]
        );
        assert_eq!(
            symbols[0].symbol,
            Symbol {
                sym: "foo".to_owned(),
                kind: "function".to_owned(),
                parent: "Outer".to_owned(),
                parent_kind: "class".to_owned(),
            }
        );
    }

    #[test]
    fn finds_names_on_a_last_line_without_newline() {
        let symbols = TagConverter::default().convert(b"a\nlet x", &[tag("x", 2)]);
        assert_eq!(spans(&symbols), [("x".to_owned(), 6, 7)]);
    }

    #[test]
    fn uses_the_first_occurrence_on_the_line() {
        let symbols = TagConverter::default().convert(b"aa aa\n", &[tag("aa", 1)]);
        assert_eq!(spans(&symbols), [("aa".to_owned(), 0, 2)]);
    }

    #[test]
    fn drops_tags_outside_the_content() {
        let symbols = TagConverter::default().convert(
            b"foo\n",
            &[
                tag("foo", 0),
                tag("foo", -1),
                tag("foo", 2),
                tag("foo", i64::MAX),
            ],
        );
        assert!(symbols.is_empty());
    }

    #[test]
    fn drops_tags_whose_name_is_not_on_their_line() {
        let symbols = TagConverter::default().convert(b"foo\nbar\n", &[tag("foo", 2)]);
        assert!(symbols.is_empty());
    }

    #[test]
    fn drops_tags_overlapping_an_earlier_symbol() {
        let symbols =
            TagConverter::default().convert(b"foobar\n", &[tag("foobar", 1), tag("foo", 1)]);
        assert_eq!(spans(&symbols), [("foobar".to_owned(), 0, 6)]);
    }

    #[test]
    fn sorts_symbols_reported_out_of_order() {
        let content = b"one\ntwo\nthree\n";
        let symbols = TagConverter::default()
            .convert(content, &[tag("three", 3), tag("one", 1), tag("two", 2)]);
        assert_eq!(
            spans(&symbols),
            [
                ("one".to_owned(), 0, 3),
                ("two".to_owned(), 4, 7),
                ("three".to_owned(), 8, 13)
            ]
        );
    }

    #[test]
    fn reuses_the_converter_across_documents() {
        let mut converter = TagConverter::default();
        converter.convert(b"x\ny\nz\n", &[tag("z", 3)]);
        let symbols = converter.convert(b"q\n", &[tag("z", 3), tag("q", 1)]);
        assert_eq!(spans(&symbols), [("q".to_owned(), 0, 1)]);
    }

    #[test]
    fn empty_content_has_no_symbols() {
        assert!(
            TagConverter::default()
                .convert(b"", &[tag("x", 1)])
                .is_empty()
        );
    }
}
