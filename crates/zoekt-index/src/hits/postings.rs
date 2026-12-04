//! Go compressedPostingIterator (index/hititer.go): a delta varint
//! encoded posting list.

use crate::hits::hit::Hit;
use crate::stats::Stats;

#[derive(Debug)]
pub(crate) struct CompressedPostings<'s> {
    blob: &'s [u8],
    first: Hit,
    index_bytes_loaded: u64,
    ngram_lookups: usize,
}

impl<'s> CompressedPostings<'s> {
    /// Decode the first posting. A malformed varint panics, which the shard
    /// search recovers as a crash (Go validatePostingVarint).
    pub(crate) fn new(blob: &'s [u8]) -> CompressedPostings<'s> {
        let (first, size) = CompressedPostings::uvarint(blob);
        CompressedPostings {
            blob: &blob[size..],
            first: Hit::from(first as u32),
            index_bytes_loaded: size as u64,
            ngram_lookups: 0,
        }
    }

    /// The number of ngram lookups made to build this iterator, reported
    /// with its stats.
    pub(crate) fn with_lookups(self, ngram_lookups: usize) -> CompressedPostings<'s> {
        CompressedPostings {
            ngram_lookups,
            ..self
        }
    }

    pub(crate) fn first(&self) -> Hit {
        self.first
    }

    pub(crate) fn next(&mut self, limit: Hit) {
        if limit == Hit::End {
            self.blob = &[];
            self.first = Hit::End;
            return;
        }

        while self.first <= limit && !self.blob.is_empty() {
            let (delta, size) = CompressedPostings::uvarint(self.blob);
            self.first = Hit::from(u32::from(self.first).wrapping_add(delta as u32));
            self.index_bytes_loaded += size as u64;
            self.blob = &self.blob[size..];
        }

        if self.first <= limit && self.blob.is_empty() {
            self.first = Hit::End;
        }
    }

    pub(crate) fn update_stats(&mut self, stats: &mut Stats) {
        stats.index_bytes_loaded += self.index_bytes_loaded;
        stats.ngram_lookups += self.ngram_lookups;
        self.index_bytes_loaded = 0;
        self.ngram_lookups = 0;
    }

    /// Go binary.Uvarint followed by validatePostingVarint: a truncated or
    /// overflowing varint panics like Go's out-of-range index.
    fn uvarint(blob: &[u8]) -> (u64, usize) {
        let mut value: u64 = 0;
        let mut shift = 0u32;
        for (i, &byte) in blob.iter().enumerate() {
            if i == 10 {
                panic!("corrupt posting list: varint overflows 64 bits");
            }
            if byte < 0x80 {
                if i == 9 && byte > 1 {
                    panic!("corrupt posting list: varint overflows 64 bits");
                }
                return (value | (u64::from(byte) << shift), i + 1);
            }
            value |= u64::from(byte & 0x7f) << shift;
            shift += 7;
        }
        panic!("corrupt posting list: truncated varint")
    }
}
