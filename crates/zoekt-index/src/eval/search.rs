//! Go indexData.Search (index/eval.go): evaluate a query against every
//! document of one shard.

use std::sync::Arc;
use std::time::Instant;

use zoekt_query::{Const, Q};

use crate::context::SearchContext;
use crate::corpus::{DocId, RuneOffset};
use crate::duration::NanoDuration;
use crate::eval::candidate::{CandidateMatch, MatchSource, ScoreWeight, SubstrPattern};
use crate::eval::content::ContentProvider;
use crate::eval::error::{EvalError, ShardCrash};
use crate::eval::sections::SectionOverlap;
use crate::file_match::{
    FileContent, FileMatch, FileName, FileVersion, MatchSite, Matches, SubRepository,
};
use crate::go_sort::GoSort;
use crate::match_tree::build::MatchTreeBuilder;
use crate::match_tree::cursor::NextDoc;
use crate::match_tree::known::Known;
use crate::match_tree::{Cost, MatchState, MatchTree, Pruned};
use crate::options::{MatchLayout, ResultKind, Scoring, SearchOptions, WholeFile};
use crate::position::{ByteLen, ByteOffset};
use crate::repository::{BranchName, Repository, Tombstone};
use crate::result::SearchResult;
use crate::shard::branches::{BranchMask, BranchNameLookup};
use crate::shard::data::{DocLiveness, DocSubRepo, RepoIndex, Shard};
use crate::stats::Stats;

const COSTS: [Cost; 4] = [Cost::Const, Cost::Memory, Cost::Content, Cost::Regexp];

impl Shard {
    pub(crate) fn search(
        &self,
        ctx: &SearchContext,
        q: &Q,
        opts: &SearchOptions,
    ) -> Result<SearchResult, EvalError> {
        let mut timer = Instant::now();

        let mut opts = opts.clone();
        opts.set_defaults();

        let mut res = SearchResult::default();
        if self.num_docs() == 0 {
            return Ok(res);
        }

        if ctx.check().is_err() {
            res.stats.shards_skipped += 1;
            return Ok(res);
        }

        let q = self.simplify(q.clone());
        if let Q::Const(Const::MatchNothing) = q {
            return Ok(res);
        }

        if opts.estimate_doc_count == ResultKind::DocCountEstimate {
            res.stats.shard_files_considered = self.num_docs() as usize;
            return Ok(res);
        }

        let q = q.map(&mut Q::expand_file_content);

        let mut tree = MatchTreeBuilder::new(self).build(&q)?;

        // Capture the costs of construction before pruning.
        let mut stats = Stats::default();
        tree.update_stats(&mut stats);

        let pruned = tree.prune();
        let now = Instant::now();
        stats.match_tree_construction = NanoDuration::from(now - timer);
        timer = now;
        let mut tree = match pruned {
            Pruned::Tree(tree) => tree,
            Pruned::NoMatch => {
                stats.shards_skipped_filter += 1;
                res.stats = stats;
                return Ok(res);
            }
        };

        stats.shards_scanned += 1;

        let mut cp = ContentProvider::new(self);
        *cp.stats_mut() = stats;

        // Track the matches found in the current repository for
        // shard_repo_max_match_count.
        let mut last_repo = RepoIndex::default();
        let mut repo_match_count: i64 = 0;
        let mut match_count: i64 = 0;

        let doc_count = self.num_docs();
        let mut last_doc: i64 = -1;

        'next_file: loop {
            let canceled = ctx.check().is_err();

            let mut next_doc = match tree.next_doc() {
                NextDoc::At(doc) => i64::from(doc.0),
                NextDoc::End => i64::from(u32::MAX),
            };
            if next_doc <= last_doc {
                next_doc = last_doc + 1;
            }

            while next_doc < i64::from(doc_count) {
                let candidate = DocId(next_doc as u32);
                let repo_index = self.doc_repo_index(candidate);
                // Skip tombstoned repositories.
                if self.doc_repo(candidate).repository().tombstone == Tombstone::Tombstoned {
                    next_doc += 1;
                    continue;
                }
                // Skip tombstoned documents.
                if self.doc_liveness(candidate) == DocLiveness::Tombstoned {
                    next_doc += 1;
                    continue;
                }
                // Skip documents over shard_repo_max_match_count.
                if opts.shard_repo_max_match_count.0 > 0
                    && repo_match_count >= opts.shard_repo_max_match_count.0
                    && repo_index == last_repo
                {
                    cp.stats_mut().files_skipped += 1;
                    next_doc += 1;
                    continue;
                }
                break;
            }

            if next_doc >= i64::from(doc_count) {
                break;
            }

            last_doc = next_doc;
            let doc = DocId(next_doc as u32);

            if last_repo != self.doc_repo_index(doc) {
                last_repo = self.doc_repo_index(doc);
                repo_match_count = 0;
            }

            let shard_max_reached =
                opts.shard_max_match_count.0 > 0 && match_count >= opts.shard_max_match_count.0;
            if canceled || shard_max_reached {
                let skipped = (doc_count - doc.0) as usize;
                let stats = cp.stats_mut();
                stats.files_skipped += skipped;
                if canceled && !shard_max_reached {
                    stats.files_skipped_due_to_cancellation += skipped;
                }
                break;
            }

            cp.stats_mut().files_considered += 1;
            tree.prepare(doc);
            cp.set_document(doc);

            let mut known = Known::default();
            for cost in COSTS {
                match tree.eval(&mut cp, cost, &mut known) {
                    MatchState::NeedsHigherCost => {
                        if cost == Cost::Regexp {
                            return Err(ShardCrash::Undecided {
                                repo: self.doc_repo(doc).repository().name.clone(),
                                doc,
                            }
                            .into());
                        }
                    }
                    // Higher costs may still find higher ranked matches.
                    MatchState::Found => {}
                    MatchState::NotFound => continue 'next_file,
                }
            }

            let branch_mask = self.matching_branch_mask(doc, &tree, &known);
            let mut file_match = self.file_match(doc, branch_mask)?;

            // Sorted by offset and non-overlapping; every later step keeps
            // that invariant.
            let final_candidates = self.gather_matches(doc, &tree, &known);

            file_match.matches = match opts.match_layout {
                MatchLayout::Chunks => Matches::Chunks(cp.fill_chunk_matches(
                    final_candidates.clone(),
                    opts.num_context_lines,
                    &file_match.language,
                    &opts,
                )),
                MatchLayout::Lines => Matches::Lines(cp.fill_line_matches(
                    final_candidates.clone(),
                    opts.num_context_lines,
                    &file_match.language,
                    &opts,
                )?),
            };

            match opts.scoring {
                Scoring::Bm25 => {
                    self.score_file_bm25(&mut file_match, doc, &final_candidates, &mut cp, &opts)
                }
                Scoring::Default => self.score_file(&mut file_match, doc, &tree, &known, &opts),
            }

            file_match.branches = self.gather_branches(doc, branch_mask);
            let found = match &mut file_match.matches {
                Matches::Lines(lines) => {
                    lines.go_sort_by(|a, b| by_score_descending(a.score, b.score));
                    lines.len()
                }
                Matches::Chunks(chunks) => {
                    chunks.go_sort_by(|a, b| by_score_descending(a.score, b.score));
                    chunks.iter().map(|chunk| chunk.ranges.len()).sum()
                }
            };
            if opts.whole == WholeFile::Include {
                file_match.content = FileContent::Whole(cp.data(MatchSite::Content).to_vec());
            }

            repo_match_count += found as i64;
            match_count += found as i64;

            res.files.push(file_match);
            let stats = cp.stats_mut();
            stats.match_count += found;
            stats.file_count += 1;
        }

        for repo in self.repos().iter().map(|repo| repo.repository()) {
            add_repo(&mut res, repo);
            for sub in repo.sub_repo_map.values() {
                add_repo(&mut res, sub);
            }
        }

        // Update stats with the work done during the document search.
        tree.update_stats(cp.stats_mut());
        cp.stats_mut().match_tree_search = NanoDuration::from(timer.elapsed());

        res.stats = cp.into_stats();
        Ok(res)
    }

    /// The file match before its matches are filled in: repository, file
    /// and version of the document.
    fn file_match(&self, doc: DocId, branches: BranchMask) -> Result<FileMatch, ShardCrash> {
        let repo = self.doc_repo(doc).repository();
        let (sub_repository, version) = match self.sub_repo_path(doc) {
            DocSubRepo::Main => (SubRepository::Root, version_at(repo, branches)),
            DocSubRepo::Sub(path) => {
                // Go dereferences the sub repository unchecked; a missing
                // entry panics there too.
                let sub = &repo.sub_repo_map[path];
                (
                    SubRepository::Sub {
                        name: sub.name.clone(),
                        path: path.clone(),
                    },
                    version_at(sub, branches),
                )
            }
            DocSubRepo::OutOfRange => return Err(ShardCrash::CorruptSubRepo { doc }),
        };

        Ok(FileMatch {
            file_name: FileName::from(self.file_name(doc).to_vec()),
            repository: repo.name.clone(),
            sub_repository,
            version,
            language: self.language(doc).to_owned(),
            debug: String::new(),
            branches: Vec::new(),
            matches: Matches::Lines(Vec::new()),
            content: FileContent::Omitted,
            checksum: self.checksum(doc),
            score: 0.0,
            repository_priority: repo.priority(),
            repository_id: repo.id,
        })
    }

    /// Go gatherMatches: the candidates of every matching atom, sorted by
    /// offset (file name matches first) with overlapping ones removed. With
    /// no candidates at all the file name itself matched.
    fn gather_matches(
        &self,
        doc: DocId,
        tree: &MatchTree<'_>,
        known: &Known,
    ) -> Vec<CandidateMatch> {
        let mut candidates = tree.candidates(known);

        if candidates.is_empty() {
            let name = self.file_name(doc);
            return vec![CandidateMatch {
                source: MatchSource::Substring(Arc::new(SubstrPattern::file_name(name))),
                corpus: MatchSite::FileName,
                rune_offset: RuneOffset(0),
                byte_offset: ByteOffset(0),
                len: ByteLen(name.len() as u32),
                symbol: SectionOverlap::Outside,
                weight: ScoreWeight::Zero,
            }];
        }

        candidates.go_sort_by(CandidateMatch::offset_order);
        let mut kept: Vec<CandidateMatch> = Vec::with_capacity(candidates.len());
        for candidate in candidates {
            match kept.last() {
                // Never compare file name and content matches; otherwise keep
                // only candidates that do not overlap the previous one.
                Some(last)
                    if last.corpus == candidate.corpus && last.end() > candidate.byte_offset => {}
                _ => kept.push(candidate),
            }
        }
        kept
    }

    /// Go matchingBranchMask: the branches of matched branch atoms, or all
    /// branches holding the document when no branch atom matched.
    fn matching_branch_mask(&self, doc: DocId, tree: &MatchTree<'_>, known: &Known) -> BranchMask {
        match tree.branch_mask(known) {
            BranchMask(0) => self.branch_mask(doc),
            mask => mask,
        }
    }

    /// Go gatherBranches: the names of the branches in the mask, lowest bit
    /// first.
    fn gather_branches(&self, doc: DocId, branches: BranchMask) -> Vec<BranchName> {
        let names = self.doc_repo(doc).branches();
        (0..u64::BITS)
            .map(|bit| 1u64 << bit)
            .filter(|bit| branches.0 & bit != 0)
            .map(|bit| match names.name(BranchMask(bit)) {
                BranchNameLookup::Known(name) => name.clone(),
                BranchNameLookup::Unknown => BranchName::default(),
            })
            .collect()
    }
}

/// The commit of the lowest branch in the mask (Go branchIndex); Go
/// indexes the branch list unchecked.
fn version_at(repo: &Repository, mask: BranchMask) -> FileVersion {
    match mask.0 {
        0 => FileVersion::Unbranched,
        bits => FileVersion::Commit(
            repo.branches[bits.trailing_zeros() as usize]
                .version
                .clone(),
        ),
    }
}

/// Go matchScoreSlice / chunkMatchScoreSlice Less: higher scores first.
fn by_score_descending(a: f64, b: f64) -> std::cmp::Ordering {
    if a > b {
        std::cmp::Ordering::Less
    } else if a < b {
        std::cmp::Ordering::Greater
    } else {
        std::cmp::Ordering::Equal
    }
}

/// Go addRepo.
fn add_repo(res: &mut SearchResult, repo: &Repository) {
    res.repo_urls
        .insert(repo.name.clone(), repo.file_url_template.clone());
    res.line_fragments
        .insert(repo.name.clone(), repo.line_fragment_template.clone());
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::document::{Document, DocumentContent, Indexability, ShardDocument};
    use crate::go_vec::GoVec;
    use crate::metadata::ShardId;
    use crate::repository::{CommitId, RepoName, RepositoryBranch, SubRepoPath};
    use crate::shard::file::IndexFile;
    use crate::shard::shard_builder::ShardBuilder;
    use crate::time::Timestamp;

    /// A loaded shard of repository "repo" (branch "main") holding the
    /// given (name, content) documents in order; symbols are not extracted.
    fn shard(documents: &[(&str, &str)]) -> (tempfile::TempDir, Shard) {
        let repository = Repository {
            id: zoekt_query::RepoId::from(7),
            branches: GoVec(vec![RepositoryBranch {
                name: BranchName("main".to_owned()),
                version: CommitId("abc123".to_owned()),
            }]),
            ..Repository::new(RepoName::try_from("repo".to_owned()).unwrap())
        };
        let mut builder = ShardBuilder::new(
            repository,
            Timestamp::default(),
            ShardId("shard".to_owned()),
        )
        .unwrap();
        for (name, content) in documents {
            let document = Document {
                name: FileName::from(name.as_bytes().to_vec()),
                sub_repo_path: SubRepoPath::default(),
                branches: vec![BranchName("main".to_owned())],
                content: DocumentContent::Bytes(content.as_bytes().to_vec()),
            };
            builder
                .add(ShardDocument::classify(document, Indexability::Indexable))
                .unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("repo_v16.00000.zoekt");
        builder
            .write(std::fs::File::create(&path).unwrap())
            .unwrap();
        let shard = Shard::load(IndexFile::open(&path).unwrap()).unwrap();
        (dir, shard)
    }

    fn search(shard: &Shard, query: &str, opts: &SearchOptions) -> SearchResult {
        let q: Q = query.parse().unwrap();
        shard
            .search(&SearchContext::background(), &q, opts)
            .unwrap()
    }

    const DOCS: &[(&str, &str)] = &[
        ("a.go", "package main\nfunc foo() {}\n"),
        ("b/foo.rs", "fn main() { foo(); foo(); }\n"),
        ("c.txt", "nothing here\nFOO bar\n"),
    ];

    /// (file name, [(line number, line text, [(line offset, length)])]) of
    /// every file match, in result order.
    type Summary = Vec<(String, Vec<(u32, String, Vec<(u32, u32)>)>)>;

    fn summary(result: &SearchResult) -> Summary {
        result
            .files
            .iter()
            .map(|file| {
                let Matches::Lines(lines) = &file.matches else {
                    panic!("expected line matches");
                };
                let lines = lines
                    .iter()
                    .map(|line| {
                        (
                            line.line_number.0,
                            String::from_utf8_lossy(&line.line).into_owned(),
                            line.line_fragments
                                .iter()
                                .map(|fragment| (fragment.line_offset.0, fragment.match_length.0))
                                .collect(),
                        )
                    })
                    .collect();
                (file.file_name.to_string(), lines)
            })
            .collect()
    }

    fn line(number: u32, text: &str, fragments: &[(u32, u32)]) -> (u32, String, Vec<(u32, u32)>) {
        (number, text.to_owned(), fragments.to_vec())
    }

    #[test]
    fn lowercase_substring_matches_case_insensitively_in_document_order() {
        let (_dir, shard) = shard(DOCS);
        let result = search(&shard, "foo", &SearchOptions::default());
        assert_eq!(
            summary(&result),
            vec![
                (
                    "a.go".to_owned(),
                    vec![line(2, "func foo() {}\n", &[(5, 3)])]
                ),
                (
                    "b/foo.rs".to_owned(),
                    vec![line(
                        1,
                        "fn main() { foo(); foo(); }\n",
                        &[(12, 3), (19, 3)]
                    )]
                ),
                ("c.txt".to_owned(), vec![line(2, "FOO bar\n", &[(0, 3)])]),
            ]
        );
        assert_eq!(result.stats.file_count, 3);
        assert_eq!(result.stats.match_count, 3);
        assert_eq!(result.stats.files_considered, 3);
        assert_eq!(result.stats.shards_scanned, 1);
    }

    #[test]
    fn file_matches_carry_repository_branch_version_and_language() {
        let (_dir, shard) = shard(DOCS);
        let result = search(&shard, "foo", &SearchOptions::default());
        let file = &result.files[0];
        assert_eq!(
            file.repository,
            RepoName::try_from("repo".to_owned()).unwrap()
        );
        assert_eq!(file.repository_id, zoekt_query::RepoId::from(7));
        assert_eq!(file.sub_repository, SubRepository::Root);
        assert_eq!(
            file.version,
            FileVersion::Commit(CommitId("abc123".to_owned()))
        );
        assert_eq!(file.branches, vec![BranchName("main".to_owned())]);
        assert_eq!(file.language, "Go");
        assert_eq!(file.content, FileContent::Omitted);
        assert_eq!(
            result
                .files
                .iter()
                .map(|f| f.language.as_str())
                .collect::<Vec<_>>(),
            ["Go", "Rust", "Text"]
        );
    }

    #[test]
    fn line_match_records_byte_offsets_within_file() {
        let (_dir, shard) = shard(DOCS);
        let result = search(&shard, "foo", &SearchOptions::default());
        let Matches::Lines(lines) = &result.files[0].matches else {
            panic!("expected line matches");
        };
        assert_eq!(lines[0].line_start, ByteOffset(13));
        assert_eq!(lines[0].line_end, ByteOffset(27));
        assert_eq!(lines[0].line_fragments[0].offset, ByteOffset(18));
        assert_eq!(lines[0].file_name, MatchSite::Content);
        assert_eq!(lines[0].before, crate::file_match::SurroundingLines::Absent);
    }

    #[test]
    fn explicit_case_sensitivity_excludes_other_cases() {
        let (_dir, shard) = shard(DOCS);
        let result = search(&shard, "foo case:yes", &SearchOptions::default());
        assert_eq!(
            summary(&result)
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            ["a.go", "b/foo.rs"]
        );
    }

    #[test]
    fn file_query_matches_names_only() {
        let (_dir, shard) = shard(DOCS);
        let result = search(&shard, "file:foo", &SearchOptions::default());
        assert_eq!(
            summary(&result),
            vec![("b/foo.rs".to_owned(), vec![line(0, "b/foo.rs", &[(2, 3)])])]
        );
        let Matches::Lines(lines) = &result.files[0].matches else {
            panic!("expected line matches");
        };
        assert_eq!(lines[0].file_name, MatchSite::FileName);
    }

    #[test]
    fn negated_query_excludes_every_matching_file() {
        let (_dir, shard) = shard(DOCS);
        let result = search(&shard, "-foo", &SearchOptions::default());
        assert!(result.files.is_empty());
        assert_eq!(result.stats.files_considered, 3);
    }

    #[test]
    fn negated_file_filter_drops_named_files() {
        let (_dir, shard) = shard(DOCS);
        let result = search(&shard, "foo -file:rs", &SearchOptions::default());
        assert_eq!(
            summary(&result)
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            ["a.go", "c.txt"]
        );
    }

    #[test]
    fn language_filter_restricts_to_detected_language() {
        let (_dir, shard) = shard(DOCS);
        let result = search(&shard, "foo lang:go", &SearchOptions::default());
        assert_eq!(
            summary(&result)
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            ["a.go"]
        );
    }

    #[test]
    fn conjunction_requires_every_term_and_reports_each_fragment() {
        let (_dir, shard) = shard(DOCS);
        let result = search(&shard, "foo bar", &SearchOptions::default());
        assert_eq!(
            summary(&result),
            vec![(
                "c.txt".to_owned(),
                vec![line(2, "FOO bar\n", &[(0, 3), (4, 3)])]
            )]
        );
    }

    #[test]
    fn disjunction_sorts_lines_of_a_file_by_score() {
        let (_dir, shard) = shard(DOCS);
        let result = search(&shard, "foo or nothing", &SearchOptions::default());
        let Matches::Lines(lines) = &result.files[2].matches else {
            panic!("expected line matches");
        };
        assert_eq!(
            lines
                .iter()
                .map(|l| (l.line_number.0, l.score))
                .collect::<Vec<_>>(),
            vec![(1, 501.0), (2, 500.5)]
        );
        assert_eq!(result.stats.match_count, 4);
    }

    #[test]
    fn quoted_query_is_a_regexp_with_an_empty_group() {
        let (_dir, shard) = shard(DOCS);
        let result = search(&shard, "\"main()\"", &SearchOptions::default());
        assert_eq!(
            summary(&result),
            vec![
                (
                    "a.go".to_owned(),
                    vec![line(1, "package main\n", &[(8, 4)])]
                ),
                (
                    "b/foo.rs".to_owned(),
                    vec![line(1, "fn main() { foo(); foo(); }\n", &[(3, 4)])]
                ),
            ]
        );
    }

    #[test]
    fn branch_filter_matches_only_indexed_branches() {
        let (_dir, shard) = shard(DOCS);
        let main = search(&shard, "branch:main foo", &SearchOptions::default());
        assert_eq!(main.files.len(), 3);
        assert_eq!(main.files[0].branches, vec![BranchName("main".to_owned())]);
        let dev = search(&shard, "branch:dev foo", &SearchOptions::default());
        assert!(dev.files.is_empty());
    }

    #[test]
    fn repository_filter_that_excludes_the_shard_scans_nothing() {
        let (_dir, shard) = shard(DOCS);
        let result = search(&shard, "repo:other foo", &SearchOptions::default());
        assert!(result.files.is_empty());
        assert_eq!(result.stats.shards_scanned, 0);
        assert!(result.repo_urls.is_empty());

        let matching = search(&shard, "repo:repo foo", &SearchOptions::default());
        assert_eq!(matching.files.len(), 3);
    }

    #[test]
    fn missing_ngram_prunes_the_shard() {
        let (_dir, shard) = shard(DOCS);
        let result = search(&shard, "zzz", &SearchOptions::default());
        assert!(result.files.is_empty());
        assert_eq!(result.stats.shards_skipped_filter, 1);
        assert_eq!(result.stats.shards_scanned, 0);
        assert_eq!(result.stats.files_considered, 0);
    }

    #[test]
    fn default_scoring_ranks_name_and_word_matches_with_doc_order_tiebreak() {
        let (_dir, shard) = shard(DOCS);
        let result = search(&shard, "foo", &SearchOptions::default());
        assert_eq!(
            result.files.iter().map(|f| f.score).collect::<Vec<_>>(),
            vec![5_000_000_010.0, 7_000_000_007.5, 5_000_000_005.0]
        );
        let names = search(&shard, "file:foo", &SearchOptions::default());
        assert_eq!(names.files[0].score, 60_000_000_007.5);
    }

    #[test]
    fn debug_score_explains_file_score() {
        let (_dir, shard) = shard(DOCS);
        let opts = SearchOptions {
            debug_score: crate::options::DebugScore::Record,
            ..SearchOptions::default()
        };
        let result = search(&shard, "foo", &opts);
        assert_eq!(
            result
                .files
                .iter()
                .map(|f| f.debug.as_str())
                .collect::<Vec<_>>(),
            [
                "score: 500 (repo-rank: 0, file-rank: 1.00) <- fragment:500.00",
                "score: 700 (repo-rank: 0, file-rank: 0.75) <- atom(2):200.00, fragment:500.00",
                "score: 500 (repo-rank: 0, file-rank: 0.50) <- fragment:500.00",
            ]
        );
    }

    #[test]
    fn bm25_scoring_favors_more_occurrences() {
        let (_dir, shard) = shard(DOCS);
        let opts = SearchOptions {
            scoring: Scoring::Bm25,
            ..SearchOptions::default()
        };
        let result = search(&shard, "foo", &opts);
        let scores: Vec<f64> = result.files.iter().map(|f| f.score).collect();
        assert_eq!(
            scores,
            vec![0.9737914967967385, 1.856598984771574, 1.0752411575562701]
        );
    }

    #[test]
    fn chunk_layout_reports_ranges_with_rune_columns_and_context() {
        let (_dir, shard) = shard(DOCS);
        let opts = SearchOptions {
            match_layout: MatchLayout::Chunks,
            num_context_lines: crate::options::ContextLines(1),
            ..SearchOptions::default()
        };
        let result = search(&shard, "foo", &opts);
        let Matches::Chunks(chunks) = &result.files[0].matches else {
            panic!("expected chunk matches");
        };
        assert_eq!(chunks.len(), 1);
        let chunk = &chunks[0];
        assert_eq!(
            chunk.content,
            crate::file_match::ChunkContent::Bytes(b"package main\nfunc foo() {}\n".to_vec())
        );
        assert_eq!(chunk.best_line_match, crate::position::LineNumber(2));
        assert_eq!(
            chunk.content_start.line_number,
            crate::position::LineNumber(1)
        );
        assert_eq!(chunk.ranges.len(), 1);
        let range = chunk.ranges[0];
        assert_eq!(
            (
                range.start.byte_offset,
                range.start.line_number.0,
                range.start.column.0
            ),
            (ByteOffset(18), 2, 6)
        );
        assert_eq!(
            (
                range.end.byte_offset,
                range.end.line_number.0,
                range.end.column.0
            ),
            (ByteOffset(21), 2, 9)
        );
        assert_eq!(result.stats.match_count, 4, "chunks count their ranges");
    }

    #[test]
    fn context_lines_fill_before_and_after() {
        let (_dir, shard) = shard(DOCS);
        let opts = SearchOptions {
            num_context_lines: crate::options::ContextLines(1),
            ..SearchOptions::default()
        };
        let result = search(&shard, "foo", &opts);
        let Matches::Lines(lines) = &result.files[0].matches else {
            panic!("expected line matches");
        };
        assert_eq!(
            lines[0].before,
            crate::file_match::SurroundingLines::Lines(b"package main\n".to_vec())
        );
        assert_eq!(
            lines[0].after,
            crate::file_match::SurroundingLines::Lines(Vec::new())
        );
    }

    #[test]
    fn whole_option_includes_file_content() {
        let (_dir, shard) = shard(DOCS);
        let opts = SearchOptions {
            whole: WholeFile::Include,
            ..SearchOptions::default()
        };
        let result = search(&shard, "bar", &opts);
        assert_eq!(
            result.files[0].content,
            FileContent::Whole(b"nothing here\nFOO bar\n".to_vec())
        );
    }

    #[test]
    fn doc_count_estimate_counts_files_without_matching() {
        let (_dir, shard) = shard(DOCS);
        let opts = SearchOptions {
            estimate_doc_count: ResultKind::DocCountEstimate,
            ..SearchOptions::default()
        };
        let result = search(&shard, "foo", &opts);
        assert!(result.files.is_empty());
        assert_eq!(result.stats.shard_files_considered, 3);
    }

    #[test]
    fn shard_match_limit_skips_remaining_files() {
        let (_dir, shard) = shard(DOCS);
        let opts = SearchOptions {
            shard_max_match_count: crate::options::MatchLimit(1),
            ..SearchOptions::default()
        };
        let result = search(&shard, "foo", &opts);
        assert_eq!(result.files.len(), 1);
        assert_eq!(result.stats.files_skipped, 2);
        assert_eq!(result.stats.files_skipped_due_to_cancellation, 0);
    }

    #[test]
    fn repository_match_limit_skips_files_of_the_same_repository() {
        let (_dir, shard) = shard(DOCS);
        let opts = SearchOptions {
            shard_repo_max_match_count: crate::options::MatchLimit(2),
            ..SearchOptions::default()
        };
        let result = search(&shard, "foo", &opts);
        assert_eq!(
            result
                .files
                .iter()
                .map(|f| f.file_name.to_string())
                .collect::<Vec<_>>(),
            ["a.go", "b/foo.rs"]
        );
        assert_eq!(result.stats.files_skipped, 1);
    }

    #[test]
    fn canceled_context_skips_the_shard() {
        let (_dir, shard) = shard(DOCS);
        let ctx = SearchContext::background().with_cancel();
        ctx.cancel();
        let q: Q = "foo".parse().unwrap();
        let result = shard.search(&ctx, &q, &SearchOptions::default()).unwrap();
        assert!(result.files.is_empty());
        assert_eq!(result.stats.shards_skipped, 1);
    }

    #[test]
    fn unresolved_type_repo_query_is_an_error() {
        let (_dir, shard) = shard(DOCS);
        let q: Q = "type:repo foo".parse().unwrap();
        let err = shard
            .search(&SearchContext::background(), &q, &SearchOptions::default())
            .unwrap_err();
        assert!(matches!(
            err,
            EvalError::MatchTree(crate::MatchTreeError::UnresolvedTypeRepo)
        ));
    }

    #[test]
    fn filename_result_type_reports_whole_names() {
        let (_dir, shard) = shard(DOCS);
        let result = search(&shard, "type:filename foo", &SearchOptions::default());
        assert_eq!(
            summary(&result),
            vec![
                ("a.go".to_owned(), vec![line(0, "a.go", &[(0, 4)])]),
                ("b/foo.rs".to_owned(), vec![line(0, "b/foo.rs", &[(0, 8)])]),
                ("c.txt".to_owned(), vec![line(0, "c.txt", &[(0, 5)])]),
            ]
        );
    }

    #[test]
    fn empty_shard_returns_empty_result() {
        let (_dir, shard) = shard(&[]);
        let result = search(&shard, "foo", &SearchOptions::default());
        assert!(result.files.is_empty());
        assert_eq!(result.stats, Stats::default());
        assert!(result.repo_urls.is_empty());
    }

    #[test]
    fn result_lists_url_templates_of_searched_repositories() {
        let (_dir, shard) = shard(DOCS);
        let result = search(&shard, "foo", &SearchOptions::default());
        assert_eq!(
            result.repo_urls.into_iter().collect::<Vec<_>>(),
            vec![(
                RepoName::try_from("repo".to_owned()).unwrap(),
                crate::repository::FileUrlTemplate::default()
            )]
        );
        assert_eq!(result.line_fragments.len(), 1);
    }

    #[test]
    fn scores_sort_descending_with_nan_equal() {
        use std::cmp::Ordering;
        assert_eq!(by_score_descending(2.0, 1.0), Ordering::Less);
        assert_eq!(by_score_descending(1.0, 2.0), Ordering::Greater);
        assert_eq!(by_score_descending(1.0, 1.0), Ordering::Equal);
        assert_eq!(by_score_descending(f64::NAN, 1.0), Ordering::Equal);
    }

    #[test]
    fn version_is_the_commit_of_the_lowest_matching_branch() {
        let repository = Repository {
            branches: GoVec(vec![
                RepositoryBranch {
                    name: BranchName("main".to_owned()),
                    version: CommitId("aaa".to_owned()),
                },
                RepositoryBranch {
                    name: BranchName("dev".to_owned()),
                    version: CommitId("bbb".to_owned()),
                },
            ]),
            ..Repository::new(RepoName::try_from(String::from("repo")).unwrap())
        };
        assert_eq!(
            version_at(&repository, BranchMask(0)),
            FileVersion::Unbranched
        );
        assert_eq!(
            version_at(&repository, BranchMask(0b10)),
            FileVersion::Commit(CommitId("bbb".to_owned()))
        );
        assert_eq!(
            version_at(&repository, BranchMask(0b11)),
            FileVersion::Commit(CommitId("aaa".to_owned()))
        );
    }
}
