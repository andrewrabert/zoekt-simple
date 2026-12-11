//! Ngram posting lists of one corpus (Go postingsBuilder,
//! newSearchableString, writePostings).

use std::collections::HashMap;
use std::io;

use crate::corpus::{CorpusOffset, RuneOffset};
use crate::doc_section::{ByteSection, RuneSection};
use crate::go_utf8::GoRunes;
use crate::metadata::ContentCharset;
use crate::ngram::Ngram;
use crate::shard::deltas::SizedDeltas;
use crate::shard::shard_builder::ShardBuildError;
use crate::shard::toc::PostingSections;
use crate::shard::writer::ShardWriter;

/// A rune's byte offset is recorded every this many runes.
const RUNE_OFFSET_FREQUENCY: u32 = 100;

/// The ngram postings, rune offsets and file ends of a corpus.
#[derive(Debug, Clone)]
pub(crate) struct PostingsBuilder {
    postings: HashMap<Ngram, Vec<u8>>,
    last_offsets: HashMap<Ngram, RuneOffset>,
    rune_offsets: Vec<CorpusOffset>,
    rune_count: u32,
    encoding: ContentCharset,
    end_runes: Vec<RuneOffset>,
    end_byte: CorpusOffset,
}

impl PostingsBuilder {
    pub(crate) fn new() -> PostingsBuilder {
        PostingsBuilder {
            postings: HashMap::new(),
            last_offsets: HashMap::new(),
            rune_offsets: Vec::new(),
            rune_count: 0,
            encoding: ContentCharset::PlainAscii,
            end_runes: Vec::new(),
            end_byte: CorpusOffset(0),
        }
    }

    /// Records the trigrams of one file and returns its sections in runes.
    /// Each section boundary must be on a rune boundary.
    pub(crate) fn add(
        &mut self,
        data: &[u8],
        sections: &[ByteSection],
    ) -> Result<Vec<RuneSection>, ShardBuildError> {
        let data_size = data.len() as u32;
        let boundaries: Vec<u32> = sections
            .iter()
            .flat_map(|section| [section.start.0, section.end.0])
            .collect();
        let mut byte_boundaries = boundaries.as_slice();
        let mut rune_boundaries: Vec<u32> = Vec::new();
        let end_rune = self.rune_count;
        let mut gram = ['\0'; 3];
        let mut rune_index: u32 = 0;
        let mut byte_count: u32 = 0;

        let mut runes = GoRunes::from(data);
        while let Some((rune, width)) = runes.next_with_width() {
            if !rune.is_ascii() {
                self.encoding = ContentCharset::Unicode;
            }
            gram = [gram[1], gram[2], rune];

            if self
                .rune_count
                .wrapping_add(rune_index)
                .is_multiple_of(RUNE_OFFSET_FREQUENCY)
            {
                self.rune_offsets
                    .push(CorpusOffset(self.end_byte.0.wrapping_add(byte_count)));
            }
            while let Some((&boundary, rest)) = byte_boundaries.split_first()
                && boundary == byte_count
            {
                rune_boundaries.push(end_rune.wrapping_add(rune_index));
                byte_boundaries = rest;
            }

            byte_count = byte_count.wrapping_add(width as u32);

            if rune_index >= 2 {
                let offset = RuneOffset(end_rune.wrapping_add(rune_index).wrapping_sub(2));
                let ngram = Ngram::from(gram);
                let last = self.last_offsets.get(&ngram).copied().unwrap_or_default();
                let list = self.postings.entry(ngram).or_default();
                let mut delta = u64::from(offset.0.wrapping_sub(last.0));
                while delta >= 0x80 {
                    list.push(delta as u8 | 0x80);
                    delta >>= 7;
                }
                list.push(delta as u8);
                self.last_offsets.insert(ngram, offset);
            }
            rune_index = rune_index.wrapping_add(1);
        }
        self.rune_count = self.rune_count.wrapping_add(rune_index);

        if let Some(&boundary) = byte_boundaries.first()
            && boundary < byte_count
        {
            return Err(ShardBuildError::NoRuneForSection(boundary));
        }

        // A section can end at the end of the file, such as a label at the
        // end of a .bat file.
        while let Some((&boundary, rest)) = byte_boundaries.split_first()
            && boundary == byte_count
        {
            rune_boundaries.push(end_rune.wrapping_add(rune_index));
            byte_boundaries = rest;
        }

        let rune_sections = rune_boundaries
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| RuneSection {
                start: RuneOffset(pair[0]),
                end: RuneOffset(pair[1]),
            })
            .collect();

        self.end_runes.push(RuneOffset(self.rune_count));
        self.end_byte = CorpusOffset(self.end_byte.0.wrapping_add(data_size));
        Ok(rune_sections)
    }

    pub(crate) fn end_byte(&self) -> CorpusOffset {
        self.end_byte
    }

    pub(crate) fn encoding(&self) -> ContentCharset {
        self.encoding
    }

    /// Writes the ngrams in order, their posting lists, the rune offsets and
    /// the file end runes.
    pub(crate) fn write<W: io::Write>(
        &self,
        writer: &mut ShardWriter<W>,
    ) -> io::Result<PostingSections> {
        let mut ngrams: Vec<(Ngram, &[u8])> = self
            .postings
            .iter()
            .filter(|(_, list)| !list.is_empty())
            .map(|(&ngram, list)| (ngram, list.as_slice()))
            .collect();
        ngrams.sort_unstable_by_key(|&(ngram, _)| ngram);

        let ngram_text = writer.simple_section(|writer| {
            ngrams
                .iter()
                .try_for_each(|&(ngram, _)| writer.u64(u64::from(ngram)))
        })?;
        let postings = writer.compound_section(ngrams.iter().map(|&(_, list)| list))?;

        let rune_offsets: Vec<u32> = self.rune_offsets.iter().map(|offset| offset.0).collect();
        let rune_offsets = writer.simple_section(|writer| {
            writer.bytes(SizedDeltas::from(rune_offsets.as_slice()).as_ref())
        })?;

        let end_runes: Vec<u32> = self.end_runes.iter().map(|rune| rune.0).collect();
        let end_runes = writer.simple_section(|writer| {
            writer.bytes(SizedDeltas::from(end_runes.as_slice()).as_ref())
        })?;

        Ok(PostingSections {
            ngram_text,
            postings,
            rune_offsets,
            end_runes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(start: u32, end: u32) -> ByteSection {
        ByteSection {
            start: crate::position::ByteOffset(start),
            end: crate::position::ByteOffset(end),
        }
    }

    fn written(builder: &PostingsBuilder) -> (Vec<u8>, PostingSections) {
        let mut writer = ShardWriter::new(Vec::new());
        let sections = builder.write(&mut writer).expect("writes to memory");
        (writer.into_inner(), sections)
    }

    fn bytes(out: &[u8], section: crate::shard::section::SimpleSection) -> &[u8] {
        &out[section.off as usize..(section.off + section.sz) as usize]
    }

    #[test]
    fn ascii_files_keep_the_corpus_plain_ascii() {
        let mut builder = PostingsBuilder::new();
        assert_eq!(builder.add(b"abcd", &[]).expect("adds"), []);
        assert_eq!(builder.encoding(), ContentCharset::PlainAscii);
        assert_eq!(builder.end_byte(), CorpusOffset(4));
    }

    #[test]
    fn non_ascii_runes_make_the_corpus_unicode() {
        let mut builder = PostingsBuilder::new();
        builder.add(b"abc", &[]).expect("adds");
        builder.add("\u{e9}".as_bytes(), &[]).expect("adds");
        assert_eq!(builder.encoding(), ContentCharset::Unicode);
        assert_eq!(builder.end_byte(), CorpusOffset(5));
    }

    #[test]
    fn converts_byte_sections_to_corpus_rune_sections() {
        let mut builder = PostingsBuilder::new();
        let first = "h\u{e9}llo w\u{f6}rld";
        assert_eq!(
            builder
                .add(first.as_bytes(), &[section(0, 1), section(7, 13)])
                .expect("adds"),
            [
                RuneSection {
                    start: RuneOffset(0),
                    end: RuneOffset(1)
                },
                RuneSection {
                    start: RuneOffset(6),
                    end: RuneOffset(11)
                },
            ]
        );
        // The next file's runes continue after the 11 of the first.
        assert_eq!(
            builder.add(b"abc", &[section(0, 3)]).expect("adds"),
            [RuneSection {
                start: RuneOffset(11),
                end: RuneOffset(14)
            }]
        );
    }

    #[test]
    fn rejects_section_boundaries_inside_a_rune() {
        let mut builder = PostingsBuilder::new();
        assert!(matches!(
            builder.add("\u{e9}x".as_bytes(), &[section(1, 3)]),
            Err(ShardBuildError::NoRuneForSection(1))
        ));
    }

    #[test]
    fn writes_sorted_ngrams_with_delta_postings() {
        let mut builder = PostingsBuilder::new();
        builder.add(b"babab", &[]).expect("adds");
        builder.add(b"ab", &[]).expect("adds");
        let (out, sections) = written(&builder);

        let aba = u64::from(Ngram::from(['a', 'b', 'a']));
        let bab = u64::from(Ngram::from(['b', 'a', 'b']));
        assert_eq!(
            bytes(&out, sections.ngram_text),
            [aba.to_be_bytes(), bab.to_be_bytes()].concat()
        );
        // aba at rune 1; bab at runes 0 and 2.
        assert_eq!(sections.postings.relative_index(), [0, 1, 3]);
        assert_eq!(bytes(&out, sections.postings.data), [1, 0, 2]);
        // One rune offset sample, at rune 0.
        assert_eq!(bytes(&out, sections.rune_offsets), [1, 0]);
        // Files end at runes 5 and 7.
        assert_eq!(bytes(&out, sections.end_runes), [2, 5, 2]);
    }

    #[test]
    fn samples_byte_offsets_every_hundred_runes() {
        let mut builder = PostingsBuilder::new();
        let text = format!("{}{}", "\u{e9}".repeat(150), "x".repeat(60));
        builder.add(text.as_bytes(), &[]).expect("adds");
        let (out, sections) = written(&builder);
        // Runes 0, 100 and 200 start at bytes 0, 200 and 350.
        assert_eq!(
            SizedDeltas::decode(bytes(&out, sections.rune_offsets)).expect("decodes"),
            [0, 200, 350]
        );
    }

    #[test]
    fn empty_corpus_writes_no_ngrams() {
        let (out, sections) = written(&PostingsBuilder::new());
        assert_eq!(sections.ngram_text.sz, 0);
        assert!(sections.postings.offsets.is_empty());
        assert_eq!(bytes(&out, sections.end_runes), [0]);
    }
}
