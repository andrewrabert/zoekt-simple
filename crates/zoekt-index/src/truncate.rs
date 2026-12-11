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

#[cfg(test)]
mod tests {
    use super::*;

    use crate::file_match::{
        Checksum, ChunkMatch, FileContent, FileName, FileVersion, LineFragmentMatch, LineMatch,
        MatchSite, SubRepository, SurroundingLines, SymbolInfo,
    };
    use crate::options::DocLimit;
    use crate::position::{ByteLen, ByteOffset, Column, LineNumber, LineOffset, Location, Range};
    use crate::repository::RepoName;

    fn file(name: &str, score: f64, matches: Matches) -> FileMatch {
        FileMatch {
            file_name: FileName::from(name.as_bytes().to_vec()),
            repository: RepoName::try_from("repo".to_owned()).unwrap(),
            sub_repository: SubRepository::Root,
            version: FileVersion::Unbranched,
            language: String::new(),
            debug: String::new(),
            branches: Vec::new(),
            matches,
            content: FileContent::Omitted,
            checksum: Checksum::default(),
            score,
            repository_priority: 0.0,
            repository_id: zoekt_query::RepoId::from(1),
        }
    }

    fn line(number: u32, fragments: usize) -> LineMatch {
        LineMatch {
            line: b"line".to_vec(),
            line_start: ByteOffset(0),
            line_end: ByteOffset(4),
            line_number: LineNumber(number),
            before: SurroundingLines::Absent,
            after: SurroundingLines::Absent,
            file_name: MatchSite::Content,
            score: 0.0,
            debug_score: String::new(),
            line_fragments: (0..fragments)
                .map(|i| LineFragmentMatch {
                    line_offset: LineOffset(i as u32),
                    offset: ByteOffset(i as u32),
                    match_length: ByteLen(1),
                    symbol_info: SymbolInfo::NoSymbol,
                })
                .collect(),
        }
    }

    fn range_on(line: u32) -> Range {
        let at = Location {
            byte_offset: ByteOffset(0),
            line_number: LineNumber(line),
            column: Column(1),
        };
        Range { start: at, end: at }
    }

    fn chunk(content: ChunkContent, lines: &[u32]) -> ChunkMatch {
        ChunkMatch {
            debug_score: String::new(),
            content,
            ranges: lines.iter().map(|&line| range_on(line)).collect(),
            symbol_info: ChunkSymbolInfo::PerRange(vec![SymbolInfo::NoSymbol; lines.len()]),
            file_name: MatchSite::Content,
            content_start: Location::default(),
            score: 0.0,
            best_line_match: LineNumber(lines[0]),
        }
    }

    fn names(files: &[FileMatch]) -> Vec<String> {
        files
            .iter()
            .map(|file| file.file_name.to_string())
            .collect()
    }

    fn fragment_counts(file: &FileMatch) -> Vec<usize> {
        match &file.matches {
            Matches::Lines(lines) => lines.iter().map(|line| line.line_fragments.len()).collect(),
            Matches::Chunks(_) => panic!("expected line matches"),
        }
    }

    #[test]
    fn unset_limits_only_sort_by_score() {
        let mut files = vec![
            file("a.go", 1.0, Matches::Lines(vec![line(1, 3)])),
            file("b.go", 3.0, Matches::Lines(vec![line(1, 3)])),
            file("c.go", 2.0, Matches::Lines(vec![line(1, 3)])),
        ];
        FileMatch::sort_and_truncate(&mut files, &SearchOptions::default());
        assert_eq!(names(&files), ["b.go", "c.go", "a.go"]);
        assert_eq!(fragment_counts(&files[0]), [3]);
    }

    #[test]
    fn document_limit_keeps_the_best_files() {
        let mut files = vec![
            file("a.go", 1.0, Matches::Lines(vec![line(1, 1)])),
            file("b.go", 3.0, Matches::Lines(vec![line(1, 1)])),
            file("c.go", 2.0, Matches::Lines(vec![line(1, 1)])),
        ];
        let opts = SearchOptions {
            max_doc_display_count: DocLimit(2),
            ..SearchOptions::default()
        };
        FileMatch::sort_and_truncate(&mut files, &opts);
        assert_eq!(names(&files), ["b.go", "c.go"]);
    }

    #[test]
    fn match_limit_cuts_fragments_lines_and_files() {
        let mut files = vec![
            file(
                "a.go",
                2.0,
                Matches::Lines(vec![line(1, 2), line(2, 2), line(3, 1)]),
            ),
            file("b.go", 1.0, Matches::Lines(vec![line(1, 1)])),
        ];
        let opts = SearchOptions {
            max_match_display_count: MatchLimit(3),
            ..SearchOptions::default()
        };
        FileMatch::sort_and_truncate(&mut files, &opts);
        assert_eq!(names(&files), ["a.go"]);
        assert_eq!(fragment_counts(&files[0]), [2, 1]);
    }

    #[test]
    fn match_limit_spans_files() {
        let mut files = vec![
            file("a.go", 2.0, Matches::Lines(vec![line(1, 2)])),
            file("b.go", 1.0, Matches::Lines(vec![line(1, 1), line(2, 1)])),
        ];
        let opts = SearchOptions {
            max_match_display_count: MatchLimit(3),
            ..SearchOptions::default()
        };
        FileMatch::sort_and_truncate(&mut files, &opts);
        assert_eq!(names(&files), ["a.go", "b.go"]);
        assert_eq!(fragment_counts(&files[1]), [1]);
    }

    #[test]
    fn match_limit_trims_chunk_ranges_content_and_symbols() {
        let mut files = vec![file(
            "a.go",
            1.0,
            Matches::Chunks(vec![chunk(
                ChunkContent::Bytes(b"l1\nl2\nl3\n".to_vec()),
                &[1, 2, 3],
            )]),
        )];
        let opts = SearchOptions {
            max_match_display_count: MatchLimit(1),
            ..SearchOptions::default()
        };
        FileMatch::sort_and_truncate(&mut files, &opts);
        let Matches::Chunks(chunks) = &files[0].matches else {
            panic!("expected chunk matches");
        };
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].content, ChunkContent::Bytes(b"l1\n".to_vec()));
        assert_eq!(chunks[0].ranges.0, [range_on(1)]);
        assert_eq!(
            chunks[0].symbol_info,
            ChunkSymbolInfo::PerRange(vec![SymbolInfo::NoSymbol])
        );
    }

    #[test]
    fn match_limit_keeps_chunk_content_when_ranges_share_a_line() {
        let mut files = vec![file(
            "a.go",
            1.0,
            Matches::Chunks(vec![
                chunk(ChunkContent::Bytes(b"one\n".to_vec()), &[1, 1]),
                chunk(ChunkContent::Bytes(b"five\n".to_vec()), &[5]),
            ]),
        )];
        let opts = SearchOptions {
            max_match_display_count: MatchLimit(1),
            ..SearchOptions::default()
        };
        FileMatch::sort_and_truncate(&mut files, &opts);
        let Matches::Chunks(chunks) = &files[0].matches else {
            panic!("expected chunk matches");
        };
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].content, ChunkContent::Bytes(b"one\n".to_vec()));
        assert_eq!(chunks[0].ranges.len(), 1);
    }

    #[test]
    fn match_limit_leaves_absent_chunk_content_absent() {
        let mut files = vec![file(
            "a.go",
            1.0,
            Matches::Chunks(vec![chunk(ChunkContent::Absent, &[1, 1, 1])]),
        )];
        let opts = SearchOptions {
            max_match_display_count: MatchLimit(2),
            ..SearchOptions::default()
        };
        FileMatch::sort_and_truncate(&mut files, &opts);
        let Matches::Chunks(chunks) = &files[0].matches else {
            panic!("expected chunk matches");
        };
        assert_eq!(chunks[0].content, ChunkContent::Absent);
        assert_eq!(chunks[0].ranges.len(), 2);
    }
}
