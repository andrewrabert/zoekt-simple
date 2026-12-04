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
