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

#[cfg(test)]
mod tests {
    use super::*;

    use crate::hits::postings::CompressedPostings;

    fn ends(offsets: &[u32]) -> Vec<RuneOffset> {
        offsets.iter().map(|&offset| RuneOffset(offset)).collect()
    }

    fn candidate_offsets(
        iter: &mut NgramDocIterator<'_>,
        pattern: &Arc<SubstrPattern>,
    ) -> Vec<u32> {
        iter.candidates(pattern, MatchSite::Content)
            .into_iter()
            .map(|candidate| candidate.rune_offset.0)
            .collect()
    }

    #[test]
    fn walks_documents_holding_hits_and_yields_document_relative_candidates() {
        // Documents span runes 0..5, 5..10 and 10..20; hits at 2, 7, 12.
        let ends = ends(&[5, 10, 20]);
        let blob = [2, 5, 5];
        let pattern = Arc::new(SubstrPattern::new("abc", zoekt_query::Case::Sensitive));
        let mut iter = NgramDocIterator::new(
            HitIterator::Postings(CompressedPostings::new(&blob)),
            &ends,
            0,
            3,
            1,
        );
        let mut found = Vec::new();
        while let NextDoc::At(doc) = iter.next_doc() {
            found.push((doc.0, candidate_offsets(&mut iter, &pattern)));
        }
        assert_eq!(found, [(0, vec![2]), (1, vec![2]), (2, vec![2])]);
    }

    #[test]
    fn drops_hits_whose_pattern_crosses_a_document_boundary() {
        // Hit 4 with three runes of pattern would end at 7, past document 0.
        let ends = ends(&[5, 10]);
        let blob = [4, 3];
        let pattern = Arc::new(SubstrPattern::new("abc", zoekt_query::Case::Sensitive));
        let mut iter = NgramDocIterator::new(
            HitIterator::Postings(CompressedPostings::new(&blob)),
            &ends,
            0,
            3,
            0,
        );
        assert_eq!(iter.next_doc(), NextDoc::At(DocId(0)));
        assert!(candidate_offsets(&mut iter, &pattern).is_empty());
        assert_eq!(iter.next_doc(), NextDoc::At(DocId(1)));
        assert_eq!(candidate_offsets(&mut iter, &pattern), [2]);
    }

    #[test]
    fn left_pad_shifts_candidates_to_the_pattern_start() {
        // The selected ngram sits two runes into the pattern.
        let ends = ends(&[10]);
        let blob = [1, 5];
        let pattern = Arc::new(SubstrPattern::new("xyabc", zoekt_query::Case::Sensitive));
        let mut iter = NgramDocIterator::new(
            HitIterator::Postings(CompressedPostings::new(&blob)),
            &ends,
            2,
            3,
            0,
        );
        assert_eq!(iter.next_doc(), NextDoc::At(DocId(0)));
        // Hit 1 would start the pattern before the document.
        assert_eq!(candidate_offsets(&mut iter, &pattern), [4]);
    }

    #[test]
    fn prepare_skips_hits_before_the_document() {
        let ends = ends(&[5, 10, 20]);
        let blob = [2, 5, 5];
        let pattern = Arc::new(SubstrPattern::new("abc", zoekt_query::Case::Sensitive));
        let mut iter = NgramDocIterator::new(
            HitIterator::Postings(CompressedPostings::new(&blob)),
            &ends,
            0,
            3,
            0,
        );
        iter.prepare(DocId(2));
        assert_eq!(candidate_offsets(&mut iter, &pattern), [2]);
        assert_eq!(iter.next_doc(), NextDoc::End);
    }

    #[test]
    fn gallops_over_many_empty_documents() {
        let ends: Vec<RuneOffset> = (1..=100).map(|doc| RuneOffset(doc * 10)).collect();
        // One hit at rune 905, inside document 90.
        let blob = [0x89, 0x07];
        let mut iter = NgramDocIterator::new(
            HitIterator::Postings(CompressedPostings::new(&blob)),
            &ends,
            0,
            3,
            0,
        );
        assert_eq!(iter.next_doc(), NextDoc::At(DocId(90)));
    }

    #[test]
    fn exhausted_hits_end_the_documents() {
        let ends = ends(&[5]);
        let blob = [7];
        let mut iter = NgramDocIterator::new(
            HitIterator::Postings(CompressedPostings::new(&blob)),
            &ends,
            0,
            3,
            0,
        );
        assert_eq!(iter.next_doc(), NextDoc::End);
    }

    #[test]
    fn candidates_after_the_last_document_are_empty() {
        let ends = ends(&[5]);
        let blob = [7];
        let pattern = Arc::new(SubstrPattern::new("abc", zoekt_query::Case::Sensitive));
        let mut iter = NgramDocIterator::new(
            HitIterator::Postings(CompressedPostings::new(&blob)),
            &ends,
            0,
            3,
            0,
        );
        iter.prepare(DocId(1));
        assert!(candidate_offsets(&mut iter, &pattern).is_empty());
    }

    #[test]
    fn reports_candidates_and_lookups_once() {
        let ends = ends(&[10]);
        let blob = [1, 2];
        let pattern = Arc::new(SubstrPattern::new("abc", zoekt_query::Case::Sensitive));
        let mut iter = NgramDocIterator::new(
            HitIterator::Postings(CompressedPostings::new(&blob)),
            &ends,
            0,
            3,
            4,
        );
        iter.next_doc();
        assert_eq!(candidate_offsets(&mut iter, &pattern), [1, 3]);
        let mut stats = Stats::default();
        iter.update_stats(&mut stats);
        assert_eq!(stats.ngram_matches, 2);
        assert_eq!(stats.ngram_lookups, 4);
        assert_eq!(stats.index_bytes_loaded, 2);
        iter.update_stats(&mut stats);
        assert_eq!(stats.ngram_matches, 2);
        assert_eq!(stats.ngram_lookups, 4);
    }
}
