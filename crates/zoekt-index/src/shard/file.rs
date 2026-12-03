//! A memory-mapped shard file (Go mmapedIndexFile).

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use crate::shard::load::LoadError;
use crate::shard::section::SimpleSection;

/// A shard file mapped read-only into memory.
#[derive(Debug)]
pub(crate) struct IndexFile {
    name: PathBuf,
    map: memmap2::Mmap,
}

/// A read outside the file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    #[error("read past end of {}: offset {end}, length {len}", .name.display())]
    OutOfBounds { end: u32, len: usize, name: PathBuf },
}

impl IndexFile {
    /// Maps the file. Files of 4 GiB or more cannot be addressed with 32-bit
    /// offsets, and an empty file cannot be mapped.
    pub(crate) fn open(path: &Path) -> Result<IndexFile, LoadError> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        if size >= u64::from(u32::MAX) {
            return Err(LoadError::FileTooLarge {
                name: path.to_path_buf(),
                size,
            });
        }
        if size == 0 {
            return Err(LoadError::Io(io::Error::from(io::ErrorKind::InvalidInput)));
        }
        // SAFETY: shard files are written once to a temporary name and renamed
        // into place; they are never modified while mapped.
        let map = unsafe { memmap2::Mmap::map(&file)? };
        Ok(IndexFile {
            name: path.to_path_buf(),
            map,
        })
    }

    pub(crate) fn name(&self) -> &Path {
        &self.name
    }

    pub(crate) fn size(&self) -> u32 {
        self.map.len() as u32
    }

    pub(crate) fn read(&self, section: SimpleSection) -> Result<&[u8], ReadError> {
        let end = section.off.wrapping_add(section.sz);
        if end < section.off || end as usize > self.map.len() {
            return Err(ReadError::OutOfBounds {
                end,
                len: self.map.len(),
                name: self.name.clone(),
            });
        }
        Ok(&self.map[section.off as usize..end as usize])
    }

    pub(crate) fn read_u32s(&self, section: SimpleSection) -> Result<Vec<u32>, LoadError> {
        if !section.sz.is_multiple_of(4) {
            return Err(LoadError::Misaligned {
                width: 4,
                size: section.sz,
            });
        }
        let blob = self.read(section)?;
        Ok(blob
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
            .collect())
    }

    pub(crate) fn read_u64s(&self, section: SimpleSection) -> Result<Vec<u64>, LoadError> {
        if !section.sz.is_multiple_of(8) {
            return Err(LoadError::Misaligned {
                width: 8,
                size: section.sz,
            });
        }
        let blob = self.read(section)?;
        Ok(blob
            .as_chunks::<8>()
            .0
            .iter()
            .map(|chunk| {
                let mut bytes = [0; 8];
                bytes.copy_from_slice(chunk);
                u64::from_be_bytes(bytes)
            })
            .collect())
    }
}
