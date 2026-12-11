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

#[cfg(test)]
mod tests {
    use super::*;

    use std::io::Write as _;

    fn mapped(bytes: &[u8]) -> (tempfile::NamedTempFile, IndexFile) {
        let mut temp = tempfile::NamedTempFile::new().expect("temp file");
        temp.write_all(bytes).expect("writes");
        let file = IndexFile::open(temp.path()).expect("maps");
        (temp, file)
    }

    #[test]
    fn reads_sections_inside_the_file() {
        let (temp, file) = mapped(b"hello world");
        assert_eq!(file.name(), temp.path());
        assert_eq!(file.size(), 11);
        assert_eq!(
            file.read(SimpleSection { off: 6, sz: 5 }),
            Ok(&b"world"[..])
        );
        assert_eq!(file.read(SimpleSection { off: 11, sz: 0 }), Ok(&b""[..]));
    }

    #[test]
    fn rejects_reads_past_the_end() {
        let (temp, file) = mapped(b"hello");
        let error = file
            .read(SimpleSection { off: 3, sz: 3 })
            .expect_err("past end");
        assert_eq!(
            error,
            ReadError::OutOfBounds {
                end: 6,
                len: 5,
                name: temp.path().to_path_buf(),
            }
        );
        assert_eq!(
            error.to_string(),
            format!(
                "read past end of {}: offset 6, length 5",
                temp.path().display()
            )
        );
    }

    #[test]
    fn rejects_sections_whose_end_wraps() {
        let (_temp, file) = mapped(b"hello");
        assert!(matches!(
            file.read(SimpleSection {
                off: 2,
                sz: u32::MAX
            }),
            Err(ReadError::OutOfBounds { end: 1, len: 5, .. })
        ));
    }

    #[test]
    fn reads_big_endian_u32_and_u64_tables() {
        let (_temp, file) = mapped(&[0, 0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 9]);
        assert_eq!(
            file.read_u32s(SimpleSection { off: 0, sz: 8 })
                .expect("reads"),
            [1, 256]
        );
        assert_eq!(
            file.read_u64s(SimpleSection { off: 8, sz: 8 })
                .expect("reads"),
            [9]
        );
    }

    #[test]
    fn rejects_misaligned_tables() {
        let (_temp, file) = mapped(&[0; 16]);
        assert!(matches!(
            file.read_u32s(SimpleSection { off: 0, sz: 6 }),
            Err(LoadError::Misaligned { width: 4, size: 6 })
        ));
        assert!(matches!(
            file.read_u64s(SimpleSection { off: 0, sz: 12 }),
            Err(LoadError::Misaligned { width: 8, size: 12 })
        ));
        assert!(matches!(
            file.read_u32s(SimpleSection { off: 12, sz: 8 }),
            Err(LoadError::Read(ReadError::OutOfBounds { .. }))
        ));
    }

    #[test]
    fn cannot_map_an_empty_file() {
        let temp = tempfile::NamedTempFile::new().expect("temp file");
        assert!(matches!(
            IndexFile::open(temp.path()),
            Err(LoadError::Io(error)) if error.kind() == io::ErrorKind::InvalidInput
        ));
    }

    #[test]
    fn cannot_open_a_missing_file() {
        let temp = tempfile::tempdir().expect("temp dir");
        assert!(matches!(
            IndexFile::open(&temp.path().join("absent.zoekt")),
            Err(LoadError::Io(error)) if error.kind() == io::ErrorKind::NotFound
        ));
    }

    #[test]
    fn rejects_files_too_large_for_32_bit_offsets() {
        let temp = tempfile::NamedTempFile::new().expect("temp file");
        // Sparse: no data is written.
        temp.as_file()
            .set_len(u64::from(u32::MAX))
            .expect("extends file");
        assert!(matches!(
            IndexFile::open(temp.path()),
            Err(LoadError::FileTooLarge { size, .. }) if size == u64::from(u32::MAX)
        ));
    }
}
