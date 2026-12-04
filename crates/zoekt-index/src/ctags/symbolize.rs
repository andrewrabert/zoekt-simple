//! Symbol extraction for the documents of one shard (Go index parseSymbols).

use crate::ctags::CtagsError;
use crate::ctags::command::UniversalCtags;
use crate::ctags::monitor::{Monitor, ParseEnd};
use crate::ctags::parser::CtagsParser;
use crate::ctags::sections::TagConverter;
use crate::document::{DocumentContent, ShardDocument};

impl UniversalCtags {
    /// Fills in the symbols of every document with content. A timeout only
    /// leaves that file without symbols; any other ctags error fails.
    pub(crate) fn symbolize(&self, documents: &mut [ShardDocument]) -> Result<(), CtagsError> {
        let monitor = Monitor::start();
        let mut converter = TagConverter::default();
        let mut parser = CtagsParser::new(self.clone());

        for document in documents.iter_mut() {
            let content = match &document.document.content {
                DocumentContent::Bytes(bytes) if !bytes.is_empty() => bytes,
                DocumentContent::Bytes(_) | DocumentContent::Skipped(_) => continue,
            };
            if !document.symbols.is_empty() {
                continue;
            }

            monitor.begin(&document.document.name, content.len());
            let tags = match parser.parse(&document.document.name, content) {
                Ok(tags) => {
                    monitor.end(ParseEnd::Symbols(tags.len()));
                    tags
                }
                Err(CtagsError::Timeout { .. }) => {
                    monitor.end(ParseEnd::TimedOut);
                    continue;
                }
                Err(error) => {
                    monitor.end(ParseEnd::Symbols(0));
                    return Err(error);
                }
            };
            if tags.is_empty() {
                continue;
            }
            document.symbols = converter.convert(content, &tags);
        }
        Ok(())
    }
}
