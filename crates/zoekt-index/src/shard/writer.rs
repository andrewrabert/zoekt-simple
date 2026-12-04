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
