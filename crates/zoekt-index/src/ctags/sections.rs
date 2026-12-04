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
