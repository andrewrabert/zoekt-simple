//! Go iterateNgrams / trigramHitIterator / newDistanceTrigramIter
//! (index/indexdata.go, hititer.go): posting list iterators for a
//! substring pattern.

use crate::eval::candidate::SubstrPattern;
use crate::file_match::MatchSite;
use crate::hits::distance::DistanceHits;
use crate::hits::iterator::HitIterator;
use crate::hits::merged::MergedHits;
use crate::hits::ngram_docs::NgramDocIterator;
use crate::hits::postings::CompressedPostings;
use crate::hits::selective::NgramFrequencies;
use crate::match_tree::no_match::NoMatchTree;
use crate::match_tree::substr::NgramMatches;
use crate::ngram::Ngram;
use crate::shard::data::Shard;
use crate::shard::file::ReadError;
use crate::shard::ngram_index::PostingLookup;

impl Shard {
    /// Go iterateNgrams: the document iterator for a pattern of at least
    /// three runes, or Absent when one of its ngrams never occurs.
    pub(crate) fn ngram_matches(
        &self,
        pattern: &SubstrPattern,
        corpus: MatchSite,
    ) -> Result<NgramMatches<'_>, ReadError> {
        let mut offsets = Ngram::split(pattern.bytes());
        // Sorting keeps adjacent lookups in the same bucket. Indices are
        // unique, so the order is the same as Go's.
        offsets.sort_unstable();

        let mut frequencies = Vec::with_capacity(offsets.len());
        let mut ngram_lookups = 0;
        for offset in &offsets {
            let mut frequency: u32 = 0;
            let variants = match pattern.case() {
                zoekt_query::Case::Sensitive => vec![offset.ngram],
                zoekt_query::Case::Insensitive => offset.ngram.case_variants(),
            };
            for variant in variants {
                if let PostingLookup::Found(section) = self.posting_section(corpus, variant) {
                    frequency = frequency.wrapping_add(section.sz);
                }
                ngram_lookups += 1;
            }
            if frequency == 0 {
                return Ok(NgramMatches::Absent(NoMatchTree::new(ngram_lookups)));
            }
            frequencies.push(frequency);
        }
        if offsets.is_empty() {
            // Go errors here; callers route patterns shorter than an ngram to
            // a regexp, so this cannot happen.
            return Ok(NgramMatches::Absent(NoMatchTree::new(ngram_lookups)));
        }

        let (first, last) = NgramFrequencies::new(offsets, frequencies).selective();
        let left_pad = first.index as u32;
        let right_pad = pattern.rune_count().wrapping_sub(first.index as u32);

        let hits = if first != last {
            let distance = (last.index - first.index) as u32;
            HitIterator::Distance(Box::new(DistanceHits::new(
                self.trigram_hits(first.ngram, pattern.case(), corpus)?,
                self.trigram_hits(last.ngram, pattern.case(), corpus)?,
                distance,
            )))
        } else {
            self.trigram_hits(last.ngram, pattern.case(), corpus)?
        };

        Ok(NgramMatches::Present(NgramDocIterator::new(
            hits,
            self.end_runes(corpus),
            left_pad,
            right_pad,
            ngram_lookups,
        )))
    }

    /// Go trigramHitIterator: the posting lists of the ngram, merged over its
    /// case variants when case-insensitive.
    fn trigram_hits(
        &self,
        ngram: Ngram,
        case: zoekt_query::Case,
        corpus: MatchSite,
    ) -> Result<HitIterator<'_>, ReadError> {
        let variants = match case {
            zoekt_query::Case::Sensitive => vec![ngram],
            zoekt_query::Case::Insensitive => ngram.case_variants(),
        };

        let mut iters = Vec::with_capacity(variants.len());
        let mut ngram_lookups = 0;
        for variant in variants {
            let blob = match self.posting_section(corpus, variant) {
                PostingLookup::Found(section) => self.read(section)?,
                PostingLookup::Absent => &[],
            };
            ngram_lookups += 1;
            if !blob.is_empty() {
                iters.push(CompressedPostings::new(blob));
            }
        }

        if iters.len() == 1
            && let Some(postings) = iters.pop()
        {
            return Ok(HitIterator::Postings(postings.with_lookups(ngram_lookups)));
        }
        Ok(HitIterator::Merged(MergedHits::new(
            iters.into_iter().map(HitIterator::Postings).collect(),
            ngram_lookups,
        )))
    }
}
