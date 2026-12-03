//! Go ngramDocIterator (index/matchiter.go): turns ngram hits into
//! per-document substring candidates.

use std::sync::Arc;

use crate::corpus::{DocId, RuneOffset};
use crate::eval::candidate::{CandidateMatch, MatchSource, ScoreWeight, SubstrPattern};
use crate::eval::sections::SectionOverlap;
use crate::file_match::MatchSite;
use crate::hits::hit::Hit;
use crate::hits::iterator::HitIterator;
use crate::match_tree::cursor::NextDoc;
use crate::position::{ByteLen, ByteOffset};
use crate::stats::Stats;

#[derive(Debug)]
pub(crate) struct NgramDocIterator<'s> {
    left_pad: u32,
    right_pad: u32,
    hits: HitIterator<'s>,
    ends: &'s [RuneOffset],
    ngram_lookups: usize,
    doc: u32,
    match_count: usize,
}

impl<'s> NgramDocIterator<'s> {
    /// hits are the positions of the pattern's selected ngram, left_pad
    /// runes into the pattern and right_pad runes before its end. ends are
    /// the corpus's per-document end rune offsets.
    pub(crate) fn new(
        hits: HitIterator<'s>,
        ends: &'s [RuneOffset],
        left_pad: u32,
        right_pad: u32,
        ngram_lookups: usize,
    ) -> NgramDocIterator<'s> {
        NgramDocIterator {
            left_pad,
            right_pad,
            hits,
            ends,
            ngram_lookups,
            doc: 0,
            match_count: 0,
        }
    }

    /// The document of the next hit. Go nextFileIndex: a galloping search
    /// for the first document ending after the hit.
    pub(crate) fn next_doc(&mut self) -> NextDoc {
        let offset = u32::from(self.hits.first());
        let ends = self.ends;
        let len = ends.len() as u32;
        let mut f = self.doc;
        let mut d: u32 = 1;
        while f < len && ends[f as usize].0 <= offset {
            if f.wrapping_add(d) < len && ends[f.wrapping_add(d) as usize].0 <= offset {
                f = f.wrapping_add(d);
                d = d.wrapping_mul(2);
            } else if d > 1 {
                d = d / 4 + 1;
            } else {
                f += 1;
            }
        }
        self.doc = f;
        if f >= len {
            NextDoc::End
        } else {
            NextDoc::At(DocId(f))
        }
    }

    /// Skip the hits before doc.
    pub(crate) fn prepare(&mut self, doc: DocId) {
        let start = if doc.0 > 0 {
            self.ends[doc.0 as usize - 1].0
        } else {
            0
        };
        if start > 0 {
            self.hits
                .next(Hit::from(start.wrapping_add(self.left_pad).wrapping_sub(1)));
        }
        self.doc = doc.0;
    }

    /// The candidates of the current document: every hit whose pattern
    /// extent lies inside the document.
    pub(crate) fn candidates(
        &mut self,
        pattern: &Arc<SubstrPattern>,
        corpus: MatchSite,
    ) -> Vec<CandidateMatch> {
        let len = self.ends.len() as u32;
        if self.doc >= len {
            return Vec::new();
        }
        let file_start = if self.doc > 0 {
            self.ends[self.doc as usize - 1].0
        } else {
            0
        };
        let file_end = self.ends[self.doc as usize].0;

        let mut candidates = Vec::new();
        loop {
            let hit = self.hits.first();
            let p1 = u32::from(hit);
            if hit == Hit::End || p1 >= file_end {
                break;
            }
            self.hits.next(hit);

            if p1 < self.left_pad.wrapping_add(file_start)
                || p1.wrapping_add(self.right_pad) > file_end
            {
                continue;
            }

            candidates.push(CandidateMatch {
                source: MatchSource::Substring(Arc::clone(pattern)),
                corpus,
                rune_offset: RuneOffset(p1.wrapping_sub(file_start).wrapping_sub(self.left_pad)),
                byte_offset: ByteOffset(0),
                len: ByteLen(0),
                symbol: SectionOverlap::Outside,
                weight: ScoreWeight::One,
            });
        }
        self.match_count += candidates.len();
        candidates
    }

    pub(crate) fn update_stats(&mut self, stats: &mut Stats) {
        self.hits.update_stats(stats);
        stats.ngram_matches += self.match_count;
        stats.ngram_lookups += self.ngram_lookups;
        self.match_count = 0;
        self.ngram_lookups = 0;
    }
}
