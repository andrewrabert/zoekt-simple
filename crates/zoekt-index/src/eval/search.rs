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
