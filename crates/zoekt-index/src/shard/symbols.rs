//! Symbol metadata of a loaded shard (Go symbolData).

use crate::file_match::{Symbol, SymbolInfo};
use crate::shard::file::IndexFile;
use crate::shard::load::LoadError;
use crate::shard::section::SimpleSection;
use crate::shard::toc::Toc;

/// Bytes of the metadata of one symbol: four u32s.
const METADATA_SIZE: u32 = 16;

/// Where the symbol names, kinds and per-symbol metadata are.
#[derive(Debug, Clone)]
pub(crate) struct SymbolTable {
    names: SimpleSection,
    name_index: SimpleSection,
    kinds: SimpleSection,
    kind_index: Vec<u32>,
    metadata: SimpleSection,
}

impl SymbolTable {
    /// Checks that every section is inside the file.
    pub(crate) fn load(file: &IndexFile, toc: &Toc) -> Result<SymbolTable, LoadError> {
        let table = SymbolTable {
            names: toc.symbol_map.0.data,
            name_index: toc.symbol_map.0.index,
            kinds: toc.symbol_kind_map.data,
            kind_index: toc.symbol_kind_map.relative_index(),
            metadata: toc.symbol_metadata,
        };
        for section in [table.name_index, table.names, table.kinds, table.metadata] {
            file.read(section)?;
        }
        Ok(table)
    }

    /// The kind, parent and parent kind of symbol `index`; the name is left
    /// empty, as it comes from the content.
    pub(crate) fn get(&self, file: &IndexFile, index: u32) -> SymbolInfo {
        let Ok(metadata) = file.read(self.metadata) else {
            return SymbolInfo::NoSymbol;
        };
        let offset = index.wrapping_mul(METADATA_SIZE) as usize;
        let Some(entry) = metadata.get(offset..offset + METADATA_SIZE as usize) else {
            return SymbolInfo::NoSymbol;
        };
        let field = |n: usize| {
            u32::from_be_bytes([
                entry[n * 4],
                entry[n * 4 + 1],
                entry[n * 4 + 2],
                entry[n * 4 + 3],
            ])
        };
        SymbolInfo::Symbol(Symbol {
            sym: String::new(),
            kind: self.kind(file, field(1)),
            parent: self.parent(file, field(2)),
            parent_kind: self.kind(file, field(3)),
        })
    }

    pub(crate) fn size_bytes(&self) -> usize {
        4 * self.kind_index.len()
    }

    fn kind(&self, file: &IndexFile, index: u32) -> String {
        let index = index as usize;
        let (Some(&start), Some(&end)) =
            (self.kind_index.get(index), self.kind_index.get(index + 1))
        else {
            return String::new();
        };
        let Ok(kinds) = file.read(self.kinds) else {
            return String::new();
        };
        kinds
            .get(start as usize..end as usize)
            .map(|kind| String::from_utf8_lossy(kind).into_owned())
            .unwrap_or_default()
    }

    fn parent(&self, file: &IndexFile, index: u32) -> String {
        let (Ok(offsets), Ok(names)) = (file.read(self.name_index), file.read(self.names)) else {
            return String::new();
        };
        let offset_at = |n: usize| {
            offsets
                .get(n * 4..n * 4 + 4)
                .map(|bytes| u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        };
        let index = index as usize;
        let (Some(first), Some(start)) = (offset_at(0), offset_at(index)) else {
            return String::new();
        };
        let end = if index + 1 == offsets.len() / 4 {
            names.len() as u32
        } else {
            match offset_at(index + 1) {
                Some(end) => end.wrapping_sub(first),
                None => return String::new(),
            }
        };
        let start = start.wrapping_sub(first);
        names
            .get(start as usize..end as usize)
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::doc_section::ByteSection;
    use crate::document::{Document, DocumentContent, DocumentSymbol, Indexability, ShardDocument};
    use crate::file_match::FileName;
    use crate::go_vec::GoVec;
    use crate::metadata::ShardId;
    use crate::position::ByteOffset;
    use crate::repository::{BranchName, CommitId, RepoName, Repository, RepositoryBranch};
    use crate::shard::shard_builder::ShardBuilder;
    use crate::shard::toc::TocSelection;
    use crate::time::Timestamp;

    fn symbol(start: u32, kind: &str, parent: &str, parent_kind: &str) -> DocumentSymbol {
        DocumentSymbol {
            section: ByteSection {
                start: ByteOffset(start),
                end: ByteOffset(start + 1),
            },
            symbol: Symbol {
                sym: String::new(),
                kind: kind.to_owned(),
                parent: parent.to_owned(),
                parent_kind: parent_kind.to_owned(),
            },
        }
    }

    /// One document with four symbols naming parents "", "Outer" and "Inner".
    fn symbol_table() -> (tempfile::NamedTempFile, IndexFile, SymbolTable) {
        let repository = Repository {
            name: RepoName("repo".to_owned()),
            branches: GoVec(vec![RepositoryBranch {
                name: BranchName("main".to_owned()),
                version: CommitId("c0ffee".to_owned()),
            }]),
            ..Repository::default()
        };
        let mut builder =
            ShardBuilder::new(repository, Timestamp::default(), ShardId("id".to_owned()))
                .expect("valid repository");
        let mut document = ShardDocument::classify(
            Document {
                name: FileName::from(b"a.rs".to_vec()),
                sub_repo_path: crate::repository::SubRepoPath::default(),
                branches: vec![BranchName("main".to_owned())],
                content: DocumentContent::Bytes(b"abcdefgh".to_vec()),
            },
            Indexability::Indexable,
        );
        document.symbols = vec![
            symbol(0, "struct", "", ""),
            symbol(2, "method", "Outer", "struct"),
            symbol(4, "field", "Inner", "struct"),
            symbol(6, "method", "Outer", "struct"),
        ];
        builder.add(document).expect("adds document");
        let temp = tempfile::NamedTempFile::new().expect("temp file");
        builder.write(temp.as_file()).expect("writes shard");
        let file = IndexFile::open(temp.path()).expect("maps");
        let toc = Toc::read(&file, TocSelection::All).expect("reads toc");
        let table = SymbolTable::load(&file, &toc).expect("loads symbols");
        (temp, file, table)
    }

    fn info(kind: &str, parent: &str, parent_kind: &str) -> SymbolInfo {
        SymbolInfo::Symbol(Symbol {
            sym: String::new(),
            kind: kind.to_owned(),
            parent: parent.to_owned(),
            parent_kind: parent_kind.to_owned(),
        })
    }

    #[test]
    fn resolves_kinds_and_parents_of_each_symbol() {
        let (_temp, file, table) = symbol_table();
        assert_eq!(table.get(&file, 0), info("struct", "", ""));
        assert_eq!(table.get(&file, 1), info("method", "Outer", "struct"));
        assert_eq!(table.get(&file, 2), info("field", "Inner", "struct"));
        assert_eq!(table.get(&file, 3), info("method", "Outer", "struct"));
    }

    #[test]
    fn symbols_past_the_table_have_no_info() {
        let (_temp, file, table) = symbol_table();
        assert_eq!(table.get(&file, 4), SymbolInfo::NoSymbol);
        assert_eq!(table.get(&file, u32::MAX), SymbolInfo::NoSymbol);
    }

    #[test]
    fn sizes_by_its_kind_index() {
        let (_temp, _file, table) = symbol_table();
        // Kinds "struct", "", "method", "field" plus the end bound.
        assert_eq!(table.size_bytes(), 4 * 5);
    }
}
