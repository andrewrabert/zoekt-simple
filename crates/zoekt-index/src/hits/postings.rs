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

#[cfg(test)]
mod tests {
    use super::*;

    use crate::corpus::RuneOffset;

    fn at(offset: u32) -> Hit {
        Hit::At(RuneOffset(offset))
    }

    #[test]
    fn decodes_first_posting_absolutely_and_the_rest_as_deltas() {
        // 5, then +3, then +300 (two-byte varint).
        let blob = [5, 3, 0xAC, 0x02];
        let mut postings = CompressedPostings::new(&blob);
        assert_eq!(postings.first(), at(5));
        postings.next(at(5));
        assert_eq!(postings.first(), at(8));
        postings.next(at(8));
        assert_eq!(postings.first(), at(308));
        postings.next(at(308));
        assert_eq!(postings.first(), Hit::End);
    }

    #[test]
    fn next_skips_hits_up_to_and_including_the_limit() {
        let blob = [2, 2, 2, 2];
        let mut postings = CompressedPostings::new(&blob);
        postings.next(at(5));
        assert_eq!(postings.first(), at(6));
        postings.next(at(1));
        assert_eq!(postings.first(), at(6));
    }

    #[test]
    fn next_past_the_last_hit_ends() {
        let blob = [2, 2];
        let mut postings = CompressedPostings::new(&blob);
        postings.next(at(100));
        assert_eq!(postings.first(), Hit::End);
    }

    #[test]
    fn next_to_end_skips_everything() {
        let blob = [2, 2, 2];
        let mut postings = CompressedPostings::new(&blob);
        postings.next(Hit::End);
        assert_eq!(postings.first(), Hit::End);
    }

    #[test]
    fn reports_bytes_read_and_lookups_once() {
        let blob = [1, 0xAC, 0x02, 1];
        let mut postings = CompressedPostings::new(&blob).with_lookups(2);
        postings.next(at(1));
        let mut stats = Stats::default();
        postings.update_stats(&mut stats);
        assert_eq!(stats.index_bytes_loaded, 3);
        assert_eq!(stats.ngram_lookups, 2);
        postings.update_stats(&mut stats);
        assert_eq!(stats.index_bytes_loaded, 3);
        assert_eq!(stats.ngram_lookups, 2);
    }

    #[test]
    #[should_panic(expected = "truncated varint")]
    fn truncated_varint_panics() {
        CompressedPostings::new(&[0x80]);
    }

    #[test]
    #[should_panic(expected = "truncated varint")]
    fn empty_posting_list_panics() {
        CompressedPostings::new(&[]);
    }

    #[test]
    #[should_panic(expected = "overflows 64 bits")]
    fn overflowing_varint_panics() {
        CompressedPostings::new(&[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x02]);
    }
}
