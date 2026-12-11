//! Writes shard data while tracking the file offset (Go index writer).

use std::io::{self, Write};

use crate::shard::section::{CompoundSection, SimpleSection};

/// Big-endian integers, uvarints and length-prefixed strings, with the
/// offset of the next byte.
#[derive(Debug)]
pub(crate) struct ShardWriter<W> {
    out: W,
    offset: u32,
}

impl<W: Write> ShardWriter<W> {
    pub(crate) fn new(out: W) -> ShardWriter<W> {
        ShardWriter { out, offset: 0 }
    }

    pub(crate) fn bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.out.write_all(bytes)?;
        self.offset = self.offset.wrapping_add(bytes.len() as u32);
        Ok(())
    }

    pub(crate) fn u32(&mut self, value: u32) -> io::Result<()> {
        self.bytes(&value.to_be_bytes())
    }

    pub(crate) fn u64(&mut self, value: u64) -> io::Result<()> {
        self.bytes(&value.to_be_bytes())
    }

    pub(crate) fn varint(&mut self, value: u32) -> io::Result<()> {
        let mut encoded = [0u8; 5];
        let mut len = 0;
        let mut value = value;
        while value >= 0x80 {
            encoded[len] = value as u8 | 0x80;
            value >>= 7;
            len += 1;
        }
        encoded[len] = value as u8;
        self.bytes(&encoded[..=len])
    }

    pub(crate) fn string(&mut self, value: &str) -> io::Result<()> {
        self.varint(value.len() as u32)?;
        self.bytes(value.as_bytes())
    }

    /// Writes a section's bytes and returns where they are.
    pub(crate) fn simple_section<F: FnOnce(&mut ShardWriter<W>) -> io::Result<()>>(
        &mut self,
        body: F,
    ) -> io::Result<SimpleSection> {
        let off = self.offset;
        body(self)?;
        Ok(SimpleSection {
            off,
            sz: self.offset.wrapping_sub(off),
        })
    }

    /// Writes the items back to back, then the index of their start offsets.
    pub(crate) fn compound_section<I>(&mut self, items: I) -> io::Result<CompoundSection>
    where
        I: IntoIterator,
        I::Item: AsRef<[u8]>,
    {
        let data_start = self.offset;
        let mut offsets = Vec::new();
        for item in items {
            offsets.push(self.offset);
            self.bytes(item.as_ref())?;
        }
        let data = SimpleSection {
            off: data_start,
            sz: self.offset.wrapping_sub(data_start),
        };
        let index = self
            .simple_section(|writer| offsets.iter().try_for_each(|&offset| writer.u32(offset)))?;
        Ok(CompoundSection {
            data,
            offsets,
            index,
        })
    }

    pub(crate) fn into_inner(self) -> W {
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(write: impl FnOnce(&mut ShardWriter<Vec<u8>>) -> io::Result<()>) -> Vec<u8> {
        let mut writer = ShardWriter::new(Vec::new());
        write(&mut writer).expect("writes to memory");
        writer.into_inner()
    }

    #[test]
    fn writes_big_endian_integers() {
        assert_eq!(written(|w| w.u32(0x0102_0304)), [1, 2, 3, 4]);
        assert_eq!(
            written(|w| w.u64(0x0102_0304_0506_0708)),
            [1, 2, 3, 4, 5, 6, 7, 8]
        );
    }

    #[test]
    fn writes_uvarints() {
        assert_eq!(written(|w| w.varint(0)), [0]);
        assert_eq!(written(|w| w.varint(127)), [0x7F]);
        assert_eq!(written(|w| w.varint(300)), [0xAC, 0x02]);
        assert_eq!(
            written(|w| w.varint(u32::MAX)),
            [0xFF, 0xFF, 0xFF, 0xFF, 0x0F]
        );
    }

    #[test]
    fn writes_length_prefixed_strings() {
        assert_eq!(written(|w| w.string("hi")), [2, b'h', b'i']);
        assert_eq!(written(|w| w.string("")), [0]);
    }

    #[test]
    fn simple_section_records_where_its_bytes_went() {
        let mut writer = ShardWriter::new(Vec::new());
        writer.bytes(b"head").expect("writes");
        let section = writer.simple_section(|w| w.bytes(b"body")).expect("writes");
        assert_eq!(section, SimpleSection { off: 4, sz: 4 });
        assert_eq!(writer.into_inner(), b"headbody");
    }

    #[test]
    fn compound_section_writes_items_then_their_offsets() {
        let mut writer = ShardWriter::new(Vec::new());
        writer.bytes(b"x").expect("writes");
        let section = writer
            .compound_section([&b"ab"[..], b"", b"cde"])
            .expect("writes");
        assert_eq!(
            section,
            CompoundSection {
                data: SimpleSection { off: 1, sz: 5 },
                offsets: vec![1, 3, 3],
                index: SimpleSection { off: 6, sz: 12 },
            }
        );
        assert_eq!(
            writer.into_inner(),
            [
                b'x', b'a', b'b', b'c', b'd', b'e', 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, 3
            ]
        );
    }

    #[test]
    fn empty_compound_section_has_empty_data_and_index() {
        let mut writer = ShardWriter::new(Vec::new());
        let section = writer
            .compound_section(Vec::<Vec<u8>>::new())
            .expect("writes");
        assert_eq!(section, CompoundSection::default());
    }

    #[test]
    fn propagates_write_failures() {
        let mut out = [0u8; 2];
        let mut writer = ShardWriter::new(&mut out[..]);
        assert_eq!(
            writer.u32(7).map_err(|error| error.kind()),
            Err(io::ErrorKind::WriteZero)
        );
    }
}
