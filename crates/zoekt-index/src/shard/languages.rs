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

#[cfg(test)]
mod tests {
    use super::*;

    use std::io::Write as _;

    use crate::metadata::IndexMetadata;

    fn mapped(bytes: &[u8]) -> (tempfile::NamedTempFile, IndexFile) {
        let mut temp = tempfile::NamedTempFile::new().expect("temp file");
        temp.write_all(bytes).expect("writes");
        let file = IndexFile::open(temp.path()).expect("maps");
        (temp, file)
    }

    fn metadata(feature: i64) -> IndexMetadata {
        IndexMetadata {
            index_feature_version: FeatureVersion(feature),
            language_map: [
                ("Go".to_owned(), LanguageCode(0)),
                ("C".to_owned(), LanguageCode(1)),
                ("Wide".to_owned(), LanguageCode(256)),
            ]
            .into(),
            ..IndexMetadata::default()
        }
    }

    #[test]
    fn reads_one_byte_codes_before_feature_12() {
        let (_temp, file) = mapped(&[9, 0, 1, 1]);
        let section = SimpleSection { off: 1, sz: 3 };
        let table = LanguageTable::load(&file, section, &metadata(11)).expect("loads");
        assert_eq!(table.name(&file, DocId(0)), "Go");
        assert_eq!(table.name(&file, DocId(1)), "C");
        assert_eq!(table.name(&file, DocId(2)), "C");
        assert_eq!(table.size_bytes(), 3);
    }

    #[test]
    fn reads_two_byte_little_endian_codes_from_feature_12() {
        let (_temp, file) = mapped(&[1, 0, 0, 1, 0, 0]);
        let section = SimpleSection { off: 0, sz: 6 };
        let table = LanguageTable::load(&file, section, &metadata(12)).expect("loads");
        assert_eq!(table.name(&file, DocId(0)), "C");
        assert_eq!(table.name(&file, DocId(1)), "Wide");
        assert_eq!(table.name(&file, DocId(2)), "Go");
    }

    #[test]
    fn unknown_codes_and_documents_have_no_name() {
        let (_temp, file) = mapped(&[7, 0]);
        let section = SimpleSection { off: 0, sz: 2 };
        let table = LanguageTable::load(&file, section, &metadata(12)).expect("loads");
        assert_eq!(table.name(&file, DocId(0)), "");
        assert_eq!(table.name(&file, DocId(1)), "");
    }

    #[test]
    fn rejects_a_section_outside_the_file() {
        let (_temp, file) = mapped(&[0]);
        assert!(matches!(
            LanguageTable::load(&file, SimpleSection { off: 0, sz: 4 }, &metadata(12)),
            Err(LoadError::Read(_))
        ));
    }
}
