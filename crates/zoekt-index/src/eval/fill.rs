//! Go fillMatches / fillChunkMatches and their helpers (chunkCandidates,
//! columnHelper) in index/contentprovider.go.

use crate::eval::candidate::CandidateMatch;
use crate::eval::content::ContentProvider;
use crate::eval::error::ShardCrash;
use crate::eval::newlines::{LineIndex, Lines, Newlines};
use crate::eval::score::MatchLine;
use crate::file_match::{
    ChunkContent, ChunkMatch, ChunkSymbolInfo, LineFragmentMatch, LineMatch, MatchSite,
    SurroundingLines, SymbolInfo,
};
use crate::go_sort::GoSort;
use crate::go_utf8::GoRunes;
use crate::go_vec::GoVec;
use crate::options::{ContextLines, SearchOptions};
use crate::position::{ByteOffset, Column, LineNumber, LineOffset, Location, Range};

/// A run of candidates whose lines (with context) touch or overlap.
#[derive(Debug, Clone)]
pub(crate) struct CandidateChunk {
    candidates: Vec<CandidateMatch>,
    first_line: LineNumber,
    last_line: LineNumber,
    max_offset: ByteOffset,
}

/// Go columnHelper: rune columns for increasing offsets, counting from the
/// previous offset when it is on the same line.
#[derive(Debug)]
pub(crate) struct ColumnCounter<'d> {
    data: &'d [u8],
    last_line_start: ByteOffset,
    last_offset: ByteOffset,
    last_rune_count: u32,
}

impl CandidateChunk {
    /// Go chunkCandidates: group sorted, non-overlapping candidates by line.
    /// A candidate joins the previous chunk when the two would overlap once
    /// context lines are added on both sides.
    pub(crate) fn group(
        matches: Vec<CandidateMatch>,
        newlines: &Newlines,
        context: ContextLines,
    ) -> Vec<CandidateChunk> {
        let mut chunks: Vec<CandidateChunk> = Vec::new();
        for m in matches {
            let end = m.end();
            let (first_line, last_line) = newlines.line_range(m.byte_offset, end);
            match chunks.last_mut() {
                Some(last)
                    if i64::from(last.last_line.0) + context.0
                        >= i64::from(first_line.0) - context.0 =>
                {
                    last.candidates.push(m);
                    if last.max_offset < end {
                        last.last_line = last_line;
                        last.max_offset = end;
                    }
                }
                _ => chunks.push(CandidateChunk {
                    candidates: vec![m],
                    first_line,
                    last_line,
                    max_offset: end,
                }),
            }
        }
        chunks
    }
}

impl<'d> ColumnCounter<'d> {
    pub(crate) fn new(data: &'d [u8]) -> ColumnCounter<'d> {
        ColumnCounter {
            data,
            last_line_start: ByteOffset(0),
            last_offset: ByteOffset(0),
            last_rune_count: 0,
        }
    }

    /// The 1-based rune column of offset, on the line starting at line_start.
    pub(crate) fn column(&mut self, line_start: ByteOffset, offset: ByteOffset) -> Column {
        let rune_count = if line_start == self.last_line_start && offset >= self.last_offset {
            let counted = &self.data[self.last_offset.0 as usize..offset.0 as usize];
            self.last_rune_count + GoRunes::from(counted).count() as u32
        } else {
            GoRunes::from(&self.data[line_start.0 as usize..offset.0 as usize]).count() as u32
        };
        self.last_line_start = line_start;
        self.last_offset = offset;
        self.last_rune_count = rune_count;
        Column(rune_count + 1)
    }
}

impl ContentProvider<'_> {
    /// Go fillMatches: content matches as line matches, or else one line
    /// holding the file name.
    pub(crate) fn fill_line_matches(
        &mut self,
        matches: Vec<CandidateMatch>,
        context: ContextLines,
        language: &str,
        opts: &SearchOptions,
    ) -> Result<Vec<LineMatch>, ShardCrash> {
        let (file_name_matches, content_matches): (Vec<CandidateMatch>, Vec<CandidateMatch>) =
            matches
                .iter()
                .cloned()
                .partition(|m| m.corpus == MatchSite::FileName);

        if !content_matches.is_empty() {
            let data = self.data(MatchSite::Content);
            let split = content_matches
                .iter()
                .flat_map(|m| m.split_on_newlines(data))
                .collect();
            return self.fill_content_lines(split, context, language, opts);
        }

        let (score, _) = self.score_line(&file_name_matches, language, MatchLine::FileName, opts);
        let fragments = matches
            .iter()
            .map(|m| LineFragmentMatch {
                line_offset: LineOffset(m.byte_offset.0),
                offset: m.byte_offset,
                match_length: m.len,
                symbol_info: SymbolInfo::NoSymbol,
            })
            .collect::<Vec<_>>();
        Ok(vec![LineMatch {
            line: self.shard().file_name(self.doc()).to_vec(),
            line_start: ByteOffset(0),
            line_end: ByteOffset(0),
            line_number: LineNumber(0),
            before: SurroundingLines::Absent,
            after: SurroundingLines::Absent,
            file_name: MatchSite::FileName,
            score: score.score,
            debug_score: score.debug,
            line_fragments: GoVec::from(fragments),
        }])
    }

    /// Go fillChunkMatches: content matches as chunks, or else one chunk
    /// holding the file name.
    pub(crate) fn fill_chunk_matches(
        &mut self,
        matches: Vec<CandidateMatch>,
        context: ContextLines,
        language: &str,
        opts: &SearchOptions,
    ) -> Vec<ChunkMatch> {
        let (file_name_matches, content_matches): (Vec<CandidateMatch>, Vec<CandidateMatch>) =
            matches
                .iter()
                .cloned()
                .partition(|m| m.corpus == MatchSite::FileName);

        if !content_matches.is_empty() {
            return self.fill_content_chunks(content_matches, context, language, opts);
        }

        let (score, _) = self.score_line(&file_name_matches, language, MatchLine::FileName, opts);
        let file_name = self.shard().file_name(self.doc());
        let ranges = matches
            .iter()
            .map(|m| {
                let end = m.end();
                Range {
                    start: Location {
                        byte_offset: m.byte_offset,
                        line_number: LineNumber(1),
                        column: Column(
                            GoRunes::from(&file_name[..m.byte_offset.0 as usize]).count() as u32
                                + 1,
                        ),
                    },
                    end: Location {
                        byte_offset: end,
                        line_number: LineNumber(1),
                        column: Column(
                            GoRunes::from(&file_name[..end.0 as usize]).count() as u32 + 1,
                        ),
                    },
                }
            })
            .collect::<Vec<_>>();

        vec![ChunkMatch {
            debug_score: score.debug,
            content: ChunkContent::Bytes(file_name.to_vec()),
            ranges: GoVec::from(ranges),
            symbol_info: ChunkSymbolInfo::Unset,
            file_name: MatchSite::FileName,
            content_start: Location {
                byte_offset: ByteOffset(0),
                line_number: LineNumber(1),
                column: Column(1),
            },
            score: score.score,
            best_line_match: LineNumber(0),
        }]
    }

    /// Go fillContentMatches: one LineMatch per line holding candidates.
    fn fill_content_lines(
        &mut self,
        matches: Vec<CandidateMatch>,
        context: ContextLines,
        language: &str,
        opts: &SearchOptions,
    ) -> Result<Vec<LineMatch>, ShardCrash> {
        let mut result = Vec::new();
        let mut rest = matches.as_slice();
        while let Some(first) = rest.first() {
            let newlines = self.newlines();
            let num = newlines.at_offset(first.byte_offset);
            let line_start = newlines.line_start(LineIndex::from(num)).0 as usize;
            let mut next_line_start =
                newlines.line_start(LineIndex(i64::from(num.0) + 1)).0 as usize;

            let taken = rest
                .iter()
                .take_while(|m| (m.byte_offset.0 as usize) < next_line_start)
                .count();
            if taken == 0 {
                return Err(ShardCrash::LineMatchLoop {
                    offset: first.byte_offset,
                });
            }
            let (line_candidates, remaining) = rest.split_at(taken);
            rest = remaining;
            let end_match = line_candidates
                .last()
                .map_or(first.end(), CandidateMatch::end);

            let data = self.data(MatchSite::Content);

            // A merged match may cross a line boundary: take lines until the
            // end of the last match.
            while next_line_start < data.len() && end_match.0 as usize > next_line_start {
                match memchr::memchr(b'\n', &data[next_line_start..]) {
                    Some(next) => next_line_start += next + 1,
                    None => next_line_start = data.len(),
                }
            }

            let (before, after) = if context.0 > 0 {
                let newlines = self.newlines();
                let line = i64::from(num.0);
                let surrounding = |lines: Lines<'_>| match lines {
                    Lines::Bytes(bytes) => SurroundingLines::Lines(bytes.to_vec()),
                    Lines::Empty => SurroundingLines::Absent,
                };
                (
                    surrounding(newlines.lines(data, LineIndex(line - context.0), LineIndex(line))),
                    surrounding(newlines.lines(
                        data,
                        LineIndex(line + 1),
                        LineIndex(line + 1 + context.0),
                    )),
                )
            } else {
                (SurroundingLines::Absent, SurroundingLines::Absent)
            };

            let (score, symbol_info) =
                self.score_line(line_candidates, language, MatchLine::Content(num), opts);

            let fragments = line_candidates
                .iter()
                .enumerate()
                .map(|(i, m)| LineFragmentMatch {
                    line_offset: LineOffset(m.byte_offset.0 - line_start as u32),
                    offset: m.byte_offset,
                    match_length: m.len,
                    symbol_info: symbol_info.get(i).cloned().unwrap_or(SymbolInfo::NoSymbol),
                })
                .collect::<Vec<_>>();

            result.push(LineMatch {
                line: data[line_start..next_line_start].to_vec(),
                line_start: ByteOffset(line_start as u32),
                line_end: ByteOffset(next_line_start as u32),
                line_number: num,
                before,
                after,
                file_name: MatchSite::Content,
                score: score.score,
                debug_score: score.debug,
                line_fragments: GoVec::from(fragments),
            });
        }
        Ok(result)
    }

    /// Go fillContentChunkMatches: group the candidates into chunks of
    /// lines and score each chunk.
    fn fill_content_chunks(
        &mut self,
        mut matches: Vec<CandidateMatch>,
        context: ContextLines,
        language: &str,
        opts: &SearchOptions,
    ) -> Vec<ChunkMatch> {
        let data = self.data(MatchSite::Content);

        // Chunking relies on sorted, non-overlapping candidates. That holds
        // today, but Go enforces it conservatively.
        let sorted = matches
            .windows(2)
            .all(|pair| pair[1].offset_order(&pair[0]) != std::cmp::Ordering::Less);
        if !sorted {
            tracing::warn!(
                "performance invariant violated: candidate matches are not sorted in fill_content_chunks, report to developers"
            );
            matches.go_sort_by(|a, b| a.offset_order(b));
        }

        let newlines = self.newlines().clone();
        let chunks = CandidateChunk::group(matches, &newlines, context);
        let mut columns = ColumnCounter::new(data);
        let mut chunk_matches = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            let ranges = chunk
                .candidates
                .iter()
                .map(|m| {
                    let end = m.end();
                    let (first_line, last_line) = newlines.line_range(m.byte_offset, end);
                    let start_column = columns.column(
                        newlines.line_start(LineIndex::from(first_line)),
                        m.byte_offset,
                    );
                    let end_column =
                        columns.column(newlines.line_start(LineIndex::from(last_line)), end);
                    Range {
                        start: Location {
                            byte_offset: m.byte_offset,
                            line_number: first_line,
                            column: start_column,
                        },
                        end: Location {
                            byte_offset: end,
                            line_number: last_line,
                            column: end_column,
                        },
                    }
                })
                .collect::<Vec<_>>();

            let first_line_number = (i64::from(chunk.first_line.0) - context.0).max(1);
            let first_line_start = newlines.line_start(LineIndex(first_line_number));

            let (score, symbol_info) = self.score_chunk(&chunk.candidates, language, opts);
            let content = match newlines.lines(
                data,
                LineIndex(first_line_number),
                LineIndex(i64::from(chunk.last_line.0) + context.0 + 1),
            ) {
                Lines::Bytes(bytes) => ChunkContent::Bytes(bytes.to_vec()),
                Lines::Empty => ChunkContent::Absent,
            };
            chunk_matches.push(ChunkMatch {
                debug_score: score.debug,
                content,
                ranges: GoVec::from(ranges),
                symbol_info: if symbol_info.is_empty() {
                    ChunkSymbolInfo::Unset
                } else {
                    ChunkSymbolInfo::PerRange(symbol_info)
                },
                file_name: MatchSite::Content,
                content_start: Location {
                    byte_offset: first_line_start,
                    line_number: LineNumber(first_line_number as u32),
                    column: Column(1),
                },
                score: score.score,
                best_line_match: score.best_line,
            });
        }
        chunk_matches
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus::{DocId, RuneOffset};
    use crate::document::{Document, DocumentContent, Indexability, ShardDocument};
    use crate::eval::candidate::{MatchSource, ScoreWeight};
    use crate::eval::sections::SectionOverlap;
    use crate::file_match::FileName;
    use crate::go_vec::GoVec;
    use crate::metadata::ShardId;
    use crate::position::ByteLen;
    use crate::repository::{
        BranchName, CommitId, RepoName, Repository, RepositoryBranch, SubRepoPath,
    };
    use crate::shard::data::Shard;
    use crate::shard::file::IndexFile;
    use crate::shard::shard_builder::ShardBuilder;
    use crate::time::Timestamp;

    /// A loaded shard of repository "repo" holding the given (name, content)
    /// documents in order.
    fn shard(documents: &[(&str, &str)]) -> (tempfile::TempDir, Shard) {
        let repository = Repository {
            id: zoekt_query::RepoId::from(7),
            name: RepoName("repo".to_owned()),
            branches: GoVec(vec![RepositoryBranch {
                name: BranchName("main".to_owned()),
                version: CommitId("abc123".to_owned()),
            }]),
            ..Repository::default()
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

    fn candidate(corpus: MatchSite, offset: u32, len: u32) -> CandidateMatch {
        CandidateMatch {
            source: MatchSource::Regexp,
            corpus,
            rune_offset: RuneOffset(offset),
            byte_offset: ByteOffset(offset),
            len: ByteLen(len),
            symbol: SectionOverlap::Outside,
            weight: ScoreWeight::One,
        }
    }

    fn location(byte: u32, line: u32, column: u32) -> Location {
        Location {
            byte_offset: ByteOffset(byte),
            line_number: LineNumber(line),
            column: Column(column),
        }
    }

    /// Lines "alpha", "beta needle", "gamma"; needle spans 11..17.
    const NEEDLE_ON_LINE_TWO: &str = "alpha\nbeta needle\ngamma\n";

    /// Lines "one", "two needle", "three", "four needle", "five"; the
    /// needles span 8..14 and 26..32.
    const TWO_NEEDLES: &str = "one\ntwo needle\nthree\nfour needle\nfive\n";

    #[test]
    fn group_keeps_distant_matches_in_separate_chunks() {
        // Lines: 1 [0,4) 2 [4,8) 3 [8,12) 4 [12,16)
        let newlines = Newlines::new(
            vec![ByteOffset(3), ByteOffset(7), ByteOffset(11), ByteOffset(15)],
            ByteLen(16),
        );
        let matches = vec![
            candidate(MatchSite::Content, 0, 2),
            candidate(MatchSite::Content, 8, 2),
        ];
        let chunks = CandidateChunk::group(matches, &newlines, ContextLines(0));
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].first_line, LineNumber(1));
        assert_eq!(chunks[0].last_line, LineNumber(1));
        assert_eq!(chunks[1].first_line, LineNumber(3));
        assert_eq!(chunks[1].max_offset, ByteOffset(10));
    }

    #[test]
    fn group_merges_matches_whose_context_touches() {
        let newlines = Newlines::new(
            vec![ByteOffset(3), ByteOffset(7), ByteOffset(11), ByteOffset(15)],
            ByteLen(16),
        );
        let matches = vec![
            candidate(MatchSite::Content, 0, 2),
            candidate(MatchSite::Content, 8, 2),
        ];
        let chunks = CandidateChunk::group(matches, &newlines, ContextLines(1));
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].candidates.len(), 2);
        assert_eq!(chunks[0].first_line, LineNumber(1));
        assert_eq!(chunks[0].last_line, LineNumber(3));
        assert_eq!(chunks[0].max_offset, ByteOffset(10));
    }

    #[test]
    fn group_merges_matches_on_the_same_line_without_context() {
        let newlines = Newlines::new(vec![ByteOffset(9)], ByteLen(12));
        let matches = vec![
            candidate(MatchSite::Content, 0, 2),
            candidate(MatchSite::Content, 4, 2),
        ];
        let chunks = CandidateChunk::group(matches, &newlines, ContextLines(0));
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].candidates.len(), 2);
        assert_eq!(chunks[0].max_offset, ByteOffset(6));
    }

    #[test]
    fn group_keeps_the_last_line_of_a_longer_earlier_match() {
        // The first match spans lines 1 to 3; the second sits inside it on
        // line 2 and must not pull the chunk's last line back.
        let newlines = Newlines::new(vec![ByteOffset(3), ByteOffset(7)], ByteLen(11));
        let matches = vec![
            candidate(MatchSite::Content, 0, 10),
            candidate(MatchSite::Content, 4, 2),
        ];
        let chunks = CandidateChunk::group(matches, &newlines, ContextLines(0));
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].last_line, LineNumber(3));
        assert_eq!(chunks[0].max_offset, ByteOffset(10));
    }

    #[test]
    fn group_of_no_matches_is_empty() {
        let newlines = Newlines::new(Vec::new(), ByteLen(0));
        assert!(CandidateChunk::group(Vec::new(), &newlines, ContextLines(3)).is_empty());
    }

    #[test]
    fn columns_count_runes_from_the_line_start() {
        let data = "aé b\nxyz".as_bytes();
        let mut columns = ColumnCounter::new(data);
        assert_eq!(columns.column(ByteOffset(0), ByteOffset(0)), Column(1));
        assert_eq!(columns.column(ByteOffset(0), ByteOffset(3)), Column(3));
        assert_eq!(columns.column(ByteOffset(0), ByteOffset(5)), Column(5));
        assert_eq!(columns.column(ByteOffset(6), ByteOffset(8)), Column(3));
    }

    #[test]
    fn columns_are_recounted_when_moving_backwards() {
        let data = "aé b".as_bytes();
        let mut columns = ColumnCounter::new(data);
        assert_eq!(columns.column(ByteOffset(0), ByteOffset(5)), Column(5));
        assert_eq!(columns.column(ByteOffset(0), ByteOffset(1)), Column(2));
    }

    #[test]
    fn line_match_carries_its_line_and_context() {
        let (_dir, shard) = shard(&[("a.txt", NEEDLE_ON_LINE_TWO)]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let lines = provider
            .fill_line_matches(
                vec![candidate(MatchSite::Content, 11, 6)],
                ContextLines(1),
                "",
                &SearchOptions::default(),
            )
            .unwrap();
        assert_eq!(
            lines,
            vec![LineMatch {
                line: b"beta needle\n".to_vec(),
                line_start: ByteOffset(6),
                line_end: ByteOffset(18),
                line_number: LineNumber(2),
                before: SurroundingLines::Lines(b"alpha\n".to_vec()),
                after: SurroundingLines::Lines(b"gamma\n".to_vec()),
                file_name: MatchSite::Content,
                score: 500.0,
                debug_score: String::new(),
                line_fragments: GoVec::from(vec![LineFragmentMatch {
                    line_offset: LineOffset(5),
                    offset: ByteOffset(11),
                    match_length: ByteLen(6),
                    symbol_info: SymbolInfo::NoSymbol,
                }]),
            }]
        );
    }

    #[test]
    fn line_match_without_context_has_no_surrounding_lines() {
        let (_dir, shard) = shard(&[("a.txt", NEEDLE_ON_LINE_TWO)]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let lines = provider
            .fill_line_matches(
                vec![candidate(MatchSite::Content, 11, 6)],
                ContextLines(0),
                "",
                &SearchOptions::default(),
            )
            .unwrap();
        assert_eq!(lines[0].before, SurroundingLines::Absent);
        assert_eq!(lines[0].after, SurroundingLines::Absent);
    }

    #[test]
    fn context_before_the_first_line_is_present_but_empty() {
        let (_dir, shard) = shard(&[("a.txt", NEEDLE_ON_LINE_TWO)]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let lines = provider
            .fill_line_matches(
                vec![candidate(MatchSite::Content, 0, 5)],
                ContextLines(2),
                "",
                &SearchOptions::default(),
            )
            .unwrap();
        assert_eq!(lines[0].line_number, LineNumber(1));
        assert_eq!(lines[0].before, SurroundingLines::Lines(Vec::new()));
        assert_eq!(
            lines[0].after,
            SurroundingLines::Lines(b"beta needle\ngamma\n".to_vec())
        );
    }

    #[test]
    fn matches_on_one_line_share_a_line_match() {
        let (_dir, shard) = shard(&[("a.txt", "x needle needle\ny\n")]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let lines = provider
            .fill_line_matches(
                vec![
                    candidate(MatchSite::Content, 2, 6),
                    candidate(MatchSite::Content, 9, 6),
                ],
                ContextLines(0),
                "",
                &SearchOptions::default(),
            )
            .unwrap();
        assert_eq!(lines.len(), 1);
        let fragments: Vec<(u32, u32)> = lines[0]
            .line_fragments
            .0
            .iter()
            .map(|f| (f.line_offset.0, f.match_length.0))
            .collect();
        assert_eq!(fragments, vec![(2, 6), (9, 6)]);
        assert_eq!(lines[0].line, b"x needle needle\n".to_vec());
        assert_eq!(lines[0].score, 500.0);
    }

    #[test]
    fn match_across_lines_is_split_into_line_matches() {
        let (_dir, shard) = shard(&[("a.txt", "a needle\nnext line\n")]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let lines = provider
            .fill_line_matches(
                vec![candidate(MatchSite::Content, 2, 11)],
                ContextLines(0),
                "",
                &SearchOptions::default(),
            )
            .unwrap();
        let summary: Vec<(u32, Vec<u8>, u32, u32)> = lines
            .iter()
            .map(|l| {
                (
                    l.line_number.0,
                    l.line.clone(),
                    l.line_fragments.0[0].offset.0,
                    l.line_fragments.0[0].match_length.0,
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (1, b"a needle\n".to_vec(), 2, 6),
                (2, b"next line\n".to_vec(), 9, 4),
            ]
        );
    }

    #[test]
    fn file_name_only_matches_fill_one_line_with_the_name() {
        let (_dir, shard) = shard(&[("src/needle.go", "package main\n")]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let lines = provider
            .fill_line_matches(
                vec![candidate(MatchSite::FileName, 4, 6)],
                ContextLines(3),
                "Go",
                &SearchOptions::default(),
            )
            .unwrap();
        assert_eq!(
            lines,
            vec![LineMatch {
                line: b"src/needle.go".to_vec(),
                line_start: ByteOffset(0),
                line_end: ByteOffset(0),
                line_number: LineNumber(0),
                before: SurroundingLines::Absent,
                after: SurroundingLines::Absent,
                file_name: MatchSite::FileName,
                // Word match plus a match at the start of the base name.
                score: 500.0 + 5500.0,
                debug_score: String::new(),
                line_fragments: GoVec::from(vec![LineFragmentMatch {
                    line_offset: LineOffset(4),
                    offset: ByteOffset(4),
                    match_length: ByteLen(6),
                    symbol_info: SymbolInfo::NoSymbol,
                }]),
            }]
        );
        assert_eq!(provider.into_stats().files_loaded, 0);
    }

    #[test]
    fn content_matches_take_precedence_over_file_name_matches() {
        let (_dir, shard) = shard(&[("needle.txt", "a needle\n")]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let lines = provider
            .fill_line_matches(
                vec![
                    candidate(MatchSite::FileName, 0, 6),
                    candidate(MatchSite::Content, 2, 6),
                ],
                ContextLines(0),
                "",
                &SearchOptions::default(),
            )
            .unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].file_name, MatchSite::Content);
        assert_eq!(lines[0].line_fragments.0.len(), 1);
    }

    #[test]
    fn chunks_without_context_hold_only_the_matching_lines() {
        let (_dir, shard) = shard(&[("a.txt", TWO_NEEDLES)]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let chunks = provider.fill_chunk_matches(
            vec![
                candidate(MatchSite::Content, 8, 6),
                candidate(MatchSite::Content, 26, 6),
            ],
            ContextLines(0),
            "",
            &SearchOptions::default(),
        );
        assert_eq!(
            chunks,
            vec![
                ChunkMatch {
                    debug_score: String::new(),
                    content: ChunkContent::Bytes(b"two needle\n".to_vec()),
                    ranges: GoVec::from(vec![Range {
                        start: location(8, 2, 5),
                        end: location(14, 2, 11),
                    }]),
                    symbol_info: ChunkSymbolInfo::Unset,
                    file_name: MatchSite::Content,
                    content_start: location(4, 2, 1),
                    score: 500.0,
                    best_line_match: LineNumber(2),
                },
                ChunkMatch {
                    debug_score: String::new(),
                    content: ChunkContent::Bytes(b"four needle\n".to_vec()),
                    ranges: GoVec::from(vec![Range {
                        start: location(26, 4, 6),
                        end: location(32, 4, 12),
                    }]),
                    symbol_info: ChunkSymbolInfo::Unset,
                    file_name: MatchSite::Content,
                    content_start: location(21, 4, 1),
                    score: 500.0,
                    best_line_match: LineNumber(4),
                },
            ]
        );
    }

    #[test]
    fn chunks_whose_context_touches_merge_with_surrounding_lines() {
        let (_dir, shard) = shard(&[("a.txt", TWO_NEEDLES)]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let chunks = provider.fill_chunk_matches(
            vec![
                candidate(MatchSite::Content, 8, 6),
                candidate(MatchSite::Content, 26, 6),
            ],
            ContextLines(1),
            "",
            &SearchOptions::default(),
        );
        assert_eq!(chunks.len(), 1);
        assert_eq!(
            chunks[0].content,
            ChunkContent::Bytes(TWO_NEEDLES.as_bytes().to_vec())
        );
        assert_eq!(chunks[0].content_start, location(0, 1, 1));
        assert_eq!(
            chunks[0].ranges.0,
            vec![
                Range {
                    start: location(8, 2, 5),
                    end: location(14, 2, 11),
                },
                Range {
                    start: location(26, 4, 6),
                    end: location(32, 4, 12),
                },
            ]
        );
        // Both lines score 500; the first scored line wins the tie.
        assert_eq!(chunks[0].score, 500.0);
        assert_eq!(chunks[0].best_line_match, LineNumber(2));
    }

    #[test]
    fn chunk_of_a_match_across_lines_ends_on_its_last_line() {
        let (_dir, shard) = shard(&[("a.txt", TWO_NEEDLES)]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let chunks = provider.fill_chunk_matches(
            vec![candidate(MatchSite::Content, 8, 12)],
            ContextLines(0),
            "",
            &SearchOptions::default(),
        );
        assert_eq!(chunks.len(), 1);
        assert_eq!(
            chunks[0].content,
            ChunkContent::Bytes(b"two needle\nthree\n".to_vec())
        );
        assert_eq!(
            chunks[0].ranges.0,
            vec![Range {
                start: location(8, 2, 5),
                end: location(20, 3, 6),
            }]
        );
    }

    #[test]
    fn unsorted_chunk_candidates_are_sorted_first() {
        let (_dir, shard) = shard(&[("a.txt", TWO_NEEDLES)]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let chunks = provider.fill_chunk_matches(
            vec![
                candidate(MatchSite::Content, 26, 6),
                candidate(MatchSite::Content, 8, 6),
            ],
            ContextLines(0),
            "",
            &SearchOptions::default(),
        );
        let starts: Vec<u32> = chunks
            .iter()
            .map(|c| c.ranges.0[0].start.byte_offset.0)
            .collect();
        assert_eq!(starts, vec![8, 26]);
    }

    #[test]
    fn file_name_only_matches_fill_one_chunk_with_rune_columns() {
        let (_dir, shard) = shard(&[("dé/needle.go", "package main\n")]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let chunks = provider.fill_chunk_matches(
            vec![candidate(MatchSite::FileName, 4, 6)],
            ContextLines(2),
            "Go",
            &SearchOptions::default(),
        );
        assert_eq!(
            chunks,
            vec![ChunkMatch {
                debug_score: String::new(),
                content: ChunkContent::Bytes("dé/needle.go".as_bytes().to_vec()),
                ranges: GoVec::from(vec![Range {
                    start: location(4, 1, 4),
                    end: location(10, 1, 10),
                }]),
                symbol_info: ChunkSymbolInfo::Unset,
                file_name: MatchSite::FileName,
                content_start: location(0, 1, 1),
                score: 500.0 + 5500.0,
                best_line_match: LineNumber(0),
            }]
        );
    }
}
