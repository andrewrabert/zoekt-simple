//! Reads shard data from a moving offset (Go index reader).

use crate::shard::file::IndexFile;
use crate::shard::load::LoadError;
use crate::shard::section::SimpleSection;

/// binary.MaxVarintLen64.
const MAX_VARINT_LEN: usize = 10;

/// A cursor over an index file.
#[derive(Debug)]
pub(crate) struct ShardReader<'f> {
    file: &'f IndexFile,
    offset: u32,
}

impl<'f> ShardReader<'f> {
    pub(crate) fn new(file: &'f IndexFile) -> ShardReader<'f> {
        ShardReader { file, offset: 0 }
    }

    pub(crate) fn file(&self) -> &'f IndexFile {
        self.file
    }

    pub(crate) fn offset(&self) -> u32 {
        self.offset
    }

    pub(crate) fn seek(&mut self, offset: u32) {
        self.offset = offset;
    }

    /// A big-endian u32. The offset advances even when the read fails.
    pub(crate) fn u32(&mut self) -> Result<u32, LoadError> {
        let bytes = self.file.read(SimpleSection {
            off: self.offset,
            sz: 4,
        });
        self.offset = self.offset.wrapping_add(4);
        let bytes = bytes?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// Go binary.ReadUvarint, one byte at a time.
    pub(crate) fn varint(&mut self) -> Result<u64, LoadError> {
        let mut value: u64 = 0;
        let mut shift = 0;
        for index in 0..MAX_VARINT_LEN {
            let byte = self.file.read(SimpleSection {
                off: self.offset,
                sz: 1,
            });
            self.offset = self.offset.wrapping_add(1);
            let byte = byte?[0];
            if byte < 0x80 {
                if index == MAX_VARINT_LEN - 1 && byte > 1 {
                    return Err(LoadError::VarintOverflow);
                }
                return Ok(value | u64::from(byte) << shift);
            }
            value |= u64::from(byte & 0x7f) << shift;
            shift += 7;
        }
        Err(LoadError::VarintOverflow)
    }

    /// A uvarint length followed by that many bytes. The offset only moves
    /// past the bytes when they are inside the file.
    pub(crate) fn str(&mut self) -> Result<&'f [u8], LoadError> {
        let len = self.varint()?;
        let bytes = self.file.read(SimpleSection {
            off: self.offset,
            sz: len as u32,
        })?;
        self.offset = self.offset.wrapping_add(len as u32);
        Ok(bytes)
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
    fn reads_values_in_sequence() {
        let (_temp, file) = mapped(&[0, 0, 1, 0, 0xAC, 0x02, 3, b'a', b'b', b'c']);
        let mut reader = ShardReader::new(&file);
        assert_eq!(reader.u32().expect("reads"), 256);
        assert_eq!(reader.varint().expect("reads"), 300);
        assert_eq!(reader.str().expect("reads"), b"abc");
        assert_eq!(reader.offset(), 10);
    }

    #[test]
    fn seeks_to_an_offset() {
        let (_temp, file) = mapped(&[9, 9, 0, 0, 0, 7]);
        let mut reader = ShardReader::new(&file);
        reader.seek(2);
        assert_eq!(reader.u32().expect("reads"), 7);
        assert!(std::ptr::eq(reader.file(), &file));
    }

    #[test]
    fn failed_u32_still_advances() {
        let (_temp, file) = mapped(&[1, 2]);
        let mut reader = ShardReader::new(&file);
        assert!(matches!(reader.u32(), Err(LoadError::Read(_))));
        assert_eq!(reader.offset(), 4);
    }

    #[test]
    fn rejects_varints_overflowing_64_bits() {
        let (_temp, file) = mapped(&[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x02]);
        assert!(matches!(
            ShardReader::new(&file).varint(),
            Err(LoadError::VarintOverflow)
        ));
        let (_temp, file) = mapped(&[0x80; 11]);
        assert!(matches!(
            ShardReader::new(&file).varint(),
            Err(LoadError::VarintOverflow)
        ));
    }

    #[test]
    fn reads_the_largest_varint() {
        let (_temp, file) = mapped(&[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01]);
        assert_eq!(ShardReader::new(&file).varint().expect("reads"), u64::MAX);
    }

    #[test]
    fn truncated_varint_is_a_read_error() {
        let (_temp, file) = mapped(&[0x80]);
        assert!(matches!(
            ShardReader::new(&file).varint(),
            Err(LoadError::Read(_))
        ));
    }

    #[test]
    fn string_past_the_end_leaves_the_offset_after_its_length() {
        let (_temp, file) = mapped(&[5, b'a']);
        let mut reader = ShardReader::new(&file);
        assert!(matches!(reader.str(), Err(LoadError::Read(_))));
        assert_eq!(reader.offset(), 1);
    }
}
