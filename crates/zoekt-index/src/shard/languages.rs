//! The language of each document of a loaded shard (Go getLanguage).

use std::collections::HashMap;

use crate::corpus::DocId;
use crate::metadata::{FeatureVersion, IndexMetadata, LanguageCode};
use crate::shard::file::IndexFile;
use crate::shard::load::LoadError;
use crate::shard::section::SimpleSection;

/// Feature version 12 widened language codes from 8 to 16 bits.
const WIDE_LANGUAGE_FEATURE: FeatureVersion = FeatureVersion(12);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LanguageCodeWidth {
    /// One byte per document.
    Narrow,
    /// Two little-endian bytes per document.
    Wide,
}

/// The language codes of the documents and the names they stand for.
#[derive(Debug, Clone)]
pub(crate) struct LanguageTable {
    codes: SimpleSection,
    width: LanguageCodeWidth,
    names: HashMap<LanguageCode, String>,
}

impl LanguageTable {
    pub(crate) fn load(
        file: &IndexFile,
        section: SimpleSection,
        metadata: &IndexMetadata,
    ) -> Result<LanguageTable, LoadError> {
        file.read(section)?;
        let width = if metadata.index_feature_version < WIDE_LANGUAGE_FEATURE {
            LanguageCodeWidth::Narrow
        } else {
            LanguageCodeWidth::Wide
        };
        let names = metadata
            .language_map
            .iter()
            .map(|(name, &code)| (code, name.clone()))
            .collect();
        Ok(LanguageTable {
            codes: section,
            width,
            names,
        })
    }

    /// The language name of a document; "" when the code has no name.
    pub(crate) fn name(&self, file: &IndexFile, doc: DocId) -> &str {
        let Ok(codes) = file.read(self.codes) else {
            return "";
        };
        let index = doc.0 as usize;
        let code = match self.width {
            LanguageCodeWidth::Narrow => codes.get(index).map(|&code| u16::from(code)),
            LanguageCodeWidth::Wide => codes
                .get(index * 2..index * 2 + 2)
                .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]])),
        };
        code.and_then(|code| self.names.get(&LanguageCode(code)))
            .map_or("", String::as_str)
    }

    pub(crate) fn size_bytes(&self) -> usize {
        self.codes.sz as usize
    }
}
