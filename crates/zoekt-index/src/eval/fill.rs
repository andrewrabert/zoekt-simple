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
