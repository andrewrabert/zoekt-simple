//! Display limits (Go `SortAndTruncateFiles` and `DisplayTruncator`).

use crate::file_match::{ChunkContent, ChunkSymbolInfo, FileMatch, Matches};
use crate::options::{MatchLimit, SearchOptions};

impl FileMatch {
    /// Go `SortAndTruncateFiles`: sorts, then applies the document and match
    /// display limits once.
    pub(crate) fn sort_and_truncate(files: &mut Vec<FileMatch>, opts: &SearchOptions) {
        FileMatch::sort_files(files);

        let doc_limit = opts.max_doc_display_count.0;
        let match_limit = opts.max_match_display_count.0;

        if doc_limit > 0 && files.len() as i64 >= doc_limit {
            files.truncate(doc_limit as usize);
        }

        if match_limit > 0 {
            let mut limit = MatchLimit(match_limit);
            for i in 0..files.len() {
                limit = files[i].limit_matches(limit);
                if limit.0 <= 0 {
                    files.truncate(i + 1);
                    break;
                }
            }
        }
    }

    /// Go `limitLineMatches` / `limitChunkMatches`: keeps at most `limit`
    /// matches and returns how many may still follow.
    fn limit_matches(&mut self, limit: MatchLimit) -> MatchLimit {
        let mut limit = limit.0;
        match &mut self.matches {
            Matches::Lines(lines) => {
                for i in 0..lines.len() {
                    let line = &mut lines[i];
                    if line.line_fragments.len() as i64 > limit {
                        line.line_fragments.truncate(limit as usize);
                    }
                    if line.line_fragments.len() as i64 == limit {
                        lines.truncate(i + 1);
                        limit = 0;
                        break;
                    }
                    limit -= line.line_fragments.len() as i64;
                }
            }
            Matches::Chunks(chunks) => {
                for i in 0..chunks.len() {
                    let chunk = &mut chunks[i];
                    if chunk.ranges.len() as i64 > limit {
                        let keep = limit as usize;
                        // Remove the last N lines of the content, N being the
                        // line difference between the old and new last range
                        // (Go's uint32 arithmetic).
                        let last_line = chunk.ranges[chunk.ranges.len() - 1].end.line_number.0;
                        let mut n =
                            last_line.wrapping_sub(chunk.ranges[keep - 1].end.line_number.0);
                        if n > 0 {
                            // Absent content (Go's nil) has no newlines to find.
                            if let ChunkContent::Bytes(content) = &mut chunk.content {
                                // Lines keep their terminating newline: skip the
                                // one closing the last line, and keep the one we
                                // stop at.
                                let mut scan = content.len();
                                if scan > 0 && content[scan - 1] == b'\n' {
                                    scan -= 1;
                                }
                                for b in (0..scan).rev() {
                                    if content[b] == b'\n' {
                                        n -= 1;
                                    }
                                    if n == 0 {
                                        content.truncate(b + 1);
                                        break;
                                    }
                                }
                            }
                            if n > 0 {
                                panic!(
                                    "failed to find enough newlines when truncating content, {n} left over, {} ranges",
                                    chunk.ranges.len()
                                );
                            }
                        }

                        chunk.ranges.truncate(keep);
                        if let ChunkSymbolInfo::PerRange(symbols) = &mut chunk.symbol_info {
                            // Specified to have the same length as the ranges.
                            symbols.truncate(keep);
                        }
                    }
                    if chunk.ranges.len() as i64 == limit {
                        chunks.truncate(i + 1);
                        limit = 0;
                        break;
                    }
                    limit -= chunk.ranges.len() as i64;
                }
            }
        }
        MatchLimit(limit)
    }
}
