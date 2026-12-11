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

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use crate::document::{Document, DocumentContent, Indexability, ShardDocument};
    use crate::file_match::FileName;
    use crate::go_vec::GoVec;
    use crate::match_tree::cursor::NextDoc;
    use crate::metadata::ShardId;
    use crate::repository::{BranchName, CommitId, RepoName, Repository, RepositoryBranch};
    use crate::shard::file::IndexFile;
    use crate::shard::shard_builder::ShardBuilder;
    use crate::stats::Stats;
    use crate::time::Timestamp;

    fn write_shard(dir: &Path, documents: &[(&str, &str)]) -> PathBuf {
        let repository = Repository {
            name: RepoName("repo".to_owned()),
            branches: GoVec(vec![RepositoryBranch {
                name: BranchName("main".to_owned()),
                version: CommitId("c0ffee".to_owned()),
            }]),
            ..Repository::default()
        };
        let mut builder =
            ShardBuilder::new(repository, Timestamp::default(), ShardId("id".to_owned()))
                .expect("valid repository");
        for &(name, content) in documents {
            let document = Document {
                name: FileName::from(name.as_bytes().to_vec()),
                sub_repo_path: crate::repository::SubRepoPath::default(),
                branches: vec![BranchName("main".to_owned())],
                content: DocumentContent::Bytes(content.as_bytes().to_vec()),
            };
            builder
                .add(ShardDocument::classify(document, Indexability::Indexable))
                .expect("adds document");
        }
        let path = dir.join("repo_v16.00000.zoekt");
        builder
            .write(std::fs::File::create(&path).expect("creates shard"))
            .expect("writes shard");
        path
    }

    /// Each document with hits, and the candidates' rune offsets in it.
    fn candidates(
        shard: &Shard,
        pattern: &str,
        case: zoekt_query::Case,
        corpus: MatchSite,
    ) -> Vec<(u32, Vec<u32>)> {
        let pattern = Arc::new(SubstrPattern::new(pattern, case));
        let NgramMatches::Present(mut iter) = shard
            .ngram_matches(&pattern, corpus)
            .expect("reads postings")
        else {
            panic!("pattern ngrams are absent");
        };
        let mut found = Vec::new();
        while let NextDoc::At(doc) = iter.next_doc() {
            let offsets: Vec<u32> = iter
                .candidates(&pattern, corpus)
                .into_iter()
                .map(|candidate| candidate.rune_offset.0)
                .collect();
            found.push((doc.0, offsets));
        }
        found
    }

    fn absent(shard: &Shard, pattern: &str, case: zoekt_query::Case) -> bool {
        let pattern = SubstrPattern::new(pattern, case);
        matches!(
            shard.ngram_matches(&pattern, MatchSite::Content),
            Ok(NgramMatches::Absent(_))
        )
    }

    fn loaded(documents: &[(&str, &str)]) -> (tempfile::TempDir, Shard) {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_shard(dir.path(), documents);
        let shard = Shard::load(IndexFile::open(&path).expect("maps")).expect("loads");
        (dir, shard)
    }

    #[test]
    fn finds_case_sensitive_substring_candidates_per_document() {
        let (_dir, shard) = loaded(&[
            ("a.go", "package main\nfunc main() {}\n"),
            ("b.go", "nothing here\n"),
            ("c.go", "domain\n"),
        ]);
        assert_eq!(
            candidates(
                &shard,
                "main",
                zoekt_query::Case::Sensitive,
                MatchSite::Content
            ),
            [(0, vec![8, 18]), (2, vec![2])]
        );
    }

    #[test]
    fn case_insensitive_search_merges_case_variants() {
        let (_dir, shard) = loaded(&[("a.go", "Main MAIN main\n"), ("b.go", "mAiN\n")]);
        assert_eq!(
            candidates(
                &shard,
                "main",
                zoekt_query::Case::Insensitive,
                MatchSite::Content
            ),
            [(0, vec![0, 5, 10]), (1, vec![0])]
        );
        assert_eq!(
            candidates(
                &shard,
                "main",
                zoekt_query::Case::Sensitive,
                MatchSite::Content
            ),
            [(0, vec![10])]
        );
    }

    #[test]
    fn three_rune_patterns_use_a_single_posting_list() {
        let (_dir, shard) = loaded(&[("a.go", "abc abc\n")]);
        assert_eq!(
            candidates(
                &shard,
                "abc",
                zoekt_query::Case::Sensitive,
                MatchSite::Content
            ),
            [(0, vec![0, 4])]
        );
    }

    #[test]
    fn long_patterns_require_both_selected_ngrams_at_their_distance() {
        let (_dir, shard) = loaded(&[("a.go", "abcdefgh abcxxfgh\n")]);
        assert_eq!(
            candidates(
                &shard,
                "abcdefgh",
                zoekt_query::Case::Sensitive,
                MatchSite::Content
            ),
            [(0, vec![0])]
        );
    }

    #[test]
    fn searches_file_names_as_their_own_corpus() {
        let (_dir, shard) = loaded(&[("src/main.go", "x\n"), ("README.md", "main\n")]);
        assert_eq!(
            candidates(
                &shard,
                "main",
                zoekt_query::Case::Sensitive,
                MatchSite::FileName
            ),
            [(0, vec![4])]
        );
    }

    #[test]
    fn missing_ngram_means_no_match() {
        let (_dir, shard) = loaded(&[("a.go", "package main\n")]);
        assert!(absent(&shard, "mainz", zoekt_query::Case::Sensitive));
        assert!(absent(&shard, "MAIN", zoekt_query::Case::Sensitive));
        assert!(!absent(&shard, "MAIN", zoekt_query::Case::Insensitive));
    }

    #[test]
    fn patterns_shorter_than_an_ngram_have_no_ngram_matches() {
        let (_dir, shard) = loaded(&[("a.go", "ab\n")]);
        assert!(absent(&shard, "ab", zoekt_query::Case::Sensitive));
    }

    #[test]
    fn reports_ngram_lookups_and_matches() {
        let (_dir, shard) = loaded(&[("a.go", "main main\n")]);
        let pattern = Arc::new(SubstrPattern::new("main", zoekt_query::Case::Sensitive));
        let NgramMatches::Present(mut iter) = shard
            .ngram_matches(&pattern, MatchSite::Content)
            .expect("reads postings")
        else {
            panic!("pattern ngrams are absent");
        };
        iter.next_doc();
        iter.candidates(&pattern, MatchSite::Content);
        let mut stats = Stats::default();
        iter.update_stats(&mut stats);
        // Two ngrams looked up for frequencies, then both again for hits.
        assert_eq!(stats.ngram_lookups, 4);
        assert_eq!(stats.ngram_matches, 2);
    }
}
