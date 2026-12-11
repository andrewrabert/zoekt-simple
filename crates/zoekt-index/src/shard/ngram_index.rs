//! Finding an ngram's posting list (Go ngramIndex).

use crate::ngram::Ngram;
use crate::shard::file::IndexFile;
use crate::shard::load::LoadError;
use crate::shard::section::{CompoundSection, SimpleSection};

/// Ngrams per bucket; the first ngram of every bucket after the first is
/// kept in memory.
const NGRAM_BUCKET_SIZE: usize = 512;

/// Bytes per encoded ngram.
const NGRAM_ENCODING: usize = 8;

/// Where an ngram's posting list is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PostingLookup {
    Found(SimpleSection),
    Absent,
}

/// The sorted ngram list of a corpus, searched through bucket splits.
#[derive(Debug)]
pub(crate) struct NgramIndex {
    splits: Vec<Ngram>,
    ngram_section: SimpleSection,
    posting_index: SimpleSection,
}

impl NgramIndex {
    pub(crate) fn load(
        file: &IndexFile,
        ngrams: SimpleSection,
        postings: &CompoundSection,
    ) -> Result<NgramIndex, LoadError> {
        let text = file.read(ngrams)?;
        let count = text.len() / NGRAM_ENCODING;
        let splits = (NGRAM_BUCKET_SIZE..count)
            .step_by(NGRAM_BUCKET_SIZE)
            .map(|index| NgramIndex::ngram_at(text, index))
            .collect();
        Ok(NgramIndex {
            splits,
            ngram_section: ngrams,
            posting_index: postings.index,
        })
    }

    pub(crate) fn get(&self, file: &IndexFile, ngram: Ngram) -> PostingLookup {
        if self.ngram_section.sz == 0 {
            return PostingLookup::Absent;
        }
        let bucket_index = self.splits.partition_point(|&split| split <= ngram);
        let Ok(bucket) = file.read(self.bucket(bucket_index)) else {
            return PostingLookup::Absent;
        };
        let bucket_size = bucket.len() / NGRAM_ENCODING;
        let (mut found, mut high) = (0, bucket_size);
        while found < high {
            let middle = found + (high - found) / 2;
            if NgramIndex::ngram_at(bucket, middle) < ngram {
                found = middle + 1;
            } else {
                high = middle;
            }
        }
        if found >= bucket_size || NgramIndex::ngram_at(bucket, found) != ngram {
            return PostingLookup::Absent;
        }
        self.posting_list(file, bucket_index * NGRAM_BUCKET_SIZE + found)
    }

    /// Go ngramIndex.SizeBytes.
    pub(crate) fn size_bytes(&self) -> usize {
        16 + 24 + 8 + 8 + self.splits.len() * NGRAM_ENCODING
    }

    fn bucket(&self, bucket: usize) -> SimpleSection {
        let mut sz = (NGRAM_BUCKET_SIZE * NGRAM_ENCODING) as u32;
        let off = self
            .ngram_section
            .off
            .wrapping_add((bucket as u32).wrapping_mul(sz));
        let end = self.ngram_section.off.wrapping_add(self.ngram_section.sz);
        if off.wrapping_add(sz) > end {
            sz = end.wrapping_sub(off);
        }
        SimpleSection { off, sz }
    }

    /// The posting list of the ngram at `ngram_index` runs to the start of
    /// the next one, or for the last one, to the start of the index.
    fn posting_list(&self, file: &IndexFile, ngram_index: usize) -> PostingLookup {
        let relative = (ngram_index as u32).wrapping_mul(4);
        let off = self.posting_index.off.wrapping_add(relative);
        if relative.wrapping_add(8) <= self.posting_index.sz {
            let Ok(bytes) = file.read(SimpleSection { off, sz: 8 }) else {
                return PostingLookup::Absent;
            };
            let start = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            let end = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
            PostingLookup::Found(SimpleSection {
                off: start,
                sz: end.wrapping_sub(start),
            })
        } else {
            let Ok(bytes) = file.read(SimpleSection { off, sz: 4 }) else {
                return PostingLookup::Absent;
            };
            let start = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            PostingLookup::Found(SimpleSection {
                off: start,
                sz: self.posting_index.off.wrapping_sub(start),
            })
        }
    }

    fn ngram_at(text: &[u8], index: usize) -> Ngram {
        let mut bytes = [0; NGRAM_ENCODING];
        bytes.copy_from_slice(&text[index * NGRAM_ENCODING..(index + 1) * NGRAM_ENCODING]);
        Ngram::from(u64::from_be_bytes(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::shard::postings::PostingsBuilder;
    use crate::shard::writer::ShardWriter;

    /// Text with well over one bucket of distinct ngrams.
    fn varied_text() -> Vec<u8> {
        let alphabet = b"abcdefghijklmnopqrstuvwxyz0123456789";
        let mut state: u32 = 7;
        (0..3000)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                alphabet[(state >> 16) as usize % alphabet.len()]
            })
            .collect()
    }

    fn mapped_postings(text: &[u8]) -> (tempfile::NamedTempFile, IndexFile, NgramIndex) {
        use std::io::Write as _;
        let mut builder = PostingsBuilder::new();
        builder.add(text, &[]).expect("adds");
        let mut writer = ShardWriter::new(Vec::new());
        let sections = builder.write(&mut writer).expect("writes");
        let mut temp = tempfile::NamedTempFile::new().expect("temp file");
        temp.write_all(&writer.into_inner()).expect("writes");
        let file = IndexFile::open(temp.path()).expect("maps");
        let index =
            NgramIndex::load(&file, sections.ngram_text, &sections.postings).expect("loads");
        (temp, file, index)
    }

    #[test]
    fn finds_every_ngram_across_buckets_at_its_first_offset() {
        let text = varied_text();
        let (_temp, file, index) = mapped_postings(&text);
        let offsets = Ngram::split(&text);
        let distinct: std::collections::BTreeSet<Ngram> =
            offsets.iter().map(|offset| offset.ngram).collect();
        assert!(distinct.len() > 2 * NGRAM_BUCKET_SIZE);
        assert_eq!(
            index.size_bytes(),
            56 + (distinct.len() - 1) / NGRAM_BUCKET_SIZE * 8
        );

        for offset in offsets.iter().rev() {
            let PostingLookup::Found(section) = index.get(&file, offset.ngram) else {
                panic!("ngram {} is indexed", offset.ngram);
            };
            let first = offsets
                .iter()
                .find(|candidate| candidate.ngram == offset.ngram)
                .expect("ngram occurs");
            let postings = file.read(section).expect("reads postings");
            let mut value: u64 = 0;
            for (shift, &byte) in postings.iter().enumerate() {
                value |= u64::from(byte & 0x7f) << (7 * shift);
                if byte < 0x80 {
                    break;
                }
            }
            assert_eq!(value, first.index as u64, "{}", offset.ngram);
        }
    }

    #[test]
    fn missing_ngrams_are_absent() {
        let (_temp, file, index) = mapped_postings(&varied_text());
        assert_eq!(
            index.get(&file, Ngram::from(['A', 'B', 'C'])),
            PostingLookup::Absent
        );
        assert_eq!(
            index.get(&file, Ngram::from(['~', '~', '~'])),
            PostingLookup::Absent
        );
        assert_eq!(index.get(&file, Ngram::from(0_u64)), PostingLookup::Absent);
    }

    #[test]
    fn last_posting_list_runs_to_the_posting_index() {
        let (_temp, file, index) = mapped_postings(b"abcd");
        let PostingLookup::Found(bcd) = index.get(&file, Ngram::from(['b', 'c', 'd'])) else {
            panic!("bcd is indexed");
        };
        assert_eq!(file.read(bcd), Ok(&[1_u8][..]));
        let PostingLookup::Found(abc) = index.get(&file, Ngram::from(['a', 'b', 'c'])) else {
            panic!("abc is indexed");
        };
        assert_eq!(file.read(abc), Ok(&[0_u8][..]));
    }

    #[test]
    fn empty_corpus_has_no_ngrams() {
        let (_temp, file, index) = mapped_postings(b"");
        assert_eq!(
            index.get(&file, Ngram::from(['a', 'b', 'c'])),
            PostingLookup::Absent
        );
        assert_eq!(index.size_bytes(), 56);
    }
}
