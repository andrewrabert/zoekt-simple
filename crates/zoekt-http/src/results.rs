use std::collections::HashMap;

use zoekt_index::{
    BranchName, Checksum, FileMatch, FileName, GoVec, LineMatch, LineNumber, Matches, NanoDuration,
    QueryValues, RepoName, SearchResult, Stats, SurroundingLines,
};

use crate::last_input::{AutoFocus, LastInput, QueryText};
use crate::request::FileSearchRequest;
use crate::snippet::Snippet;

/// The anchor of a file in the results page: `repo:file`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResultId(pub(crate) String);

/// Whether a file's content already appeared earlier in the results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Occurrence {
    First,
    DuplicateOf(ResultId),
}

/// The print page link of a result file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileUrl(pub(crate) String);

/// The print page link of one matched line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LineUrl(pub(crate) String);

/// The search results page (Go ResultInput).
#[derive(Clone, Debug)]
pub(crate) struct ResultInput {
    pub(crate) last: LastInput,
    pub(crate) query_str: QueryText,
    pub(crate) query: String,
    pub(crate) stats: Stats,
    pub(crate) duration: NanoDuration,
    pub(crate) file_matches: GoVec<ResultFile>,
}

/// One file of the results (Go web.FileMatch).
#[derive(Clone, Debug)]
pub(crate) struct ResultFile {
    pub(crate) file_name: FileName,
    pub(crate) repo: RepoName,
    pub(crate) result_id: ResultId,
    pub(crate) language: String,
    pub(crate) occurrence: Occurrence,
    pub(crate) branches: GoVec<BranchName>,
    pub(crate) matches: GoVec<ResultLine>,
    pub(crate) url: FileUrl,
    pub(crate) score_debug: String,
}

/// One matched line of a result file (Go web.Match).
#[derive(Clone, Debug)]
pub(crate) struct ResultLine {
    pub(crate) url: LineUrl,
    pub(crate) file_name: FileName,
    pub(crate) line_num: LineNumber,
    pub(crate) fragments: GoVec<Fragment>,
    pub(crate) before: Snippet,
    pub(crate) after: Snippet,
    pub(crate) score_debug: String,
}

/// One match within a line, with the text before it and, for the last one, after it.
#[derive(Clone, Debug)]
pub(crate) struct Fragment {
    pub(crate) pre: Snippet,
    pub(crate) matched: Snippet,
    pub(crate) post: Snippet,
}

impl ResultInput {
    /// Go serveSearchErr's result page with formatResults' print-page links.
    pub(crate) fn new(request: FileSearchRequest, result: SearchResult) -> ResultInput {
        let mut seen: HashMap<Checksum, ResultId> = HashMap::new();
        let file_matches = result
            .files
            .iter()
            .map(|file| {
                let occurrence = match seen.get(&file.checksum) {
                    Some(first) => Occurrence::DuplicateOf(first.clone()),
                    None => {
                        seen.insert(
                            file.checksum,
                            ResultId::new(&file.repository, &file.file_name),
                        );
                        Occurrence::First
                    }
                };
                ResultFile::new(file, &request.query_text, occurrence)
            })
            .collect();

        let mut stats = result.stats;
        if stats.wait.0 < stats.duration.0 / 10 {
            // Suppress queueing stats if they are negligible.
            stats.wait = NanoDuration(0);
        }

        ResultInput {
            last: LastInput {
                query: request.query_text.clone(),
                num: request.num,
                ctx: request.context_lines,
                auto_focus: AutoFocus::Focused,
                debug: request.debug,
            },
            query: request.q.to_string(),
            query_str: request.query_text,
            stats,
            duration: NanoDuration(0),
            file_matches,
        }
    }
}

impl ResultFile {
    pub(crate) fn new(file: &FileMatch, query: &QueryText, occurrence: Occurrence) -> ResultFile {
        let url = FileUrl::new(file, query);
        let matches = match &file.matches {
            Matches::Lines(lines) => lines
                .iter()
                .map(|line| ResultLine::new(line, &file.file_name, &url))
                .collect(),
            Matches::Chunks(_) => GoVec::default(),
        };
        ResultFile {
            file_name: file.file_name.clone(),
            repo: file.repository.clone(),
            result_id: ResultId::new(&file.repository, &file.file_name),
            language: file.language.clone(),
            occurrence,
            branches: GoVec::from(file.branches.clone()),
            matches,
            url,
            score_debug: file.debug.clone(),
        }
    }
}

impl ResultLine {
    /// Splits the line at its fragments; only the last fragment carries the rest of the line.
    pub(crate) fn new(line: &LineMatch, file_name: &FileName, file_url: &FileUrl) -> ResultLine {
        let text = line.line.as_slice();
        let mut last_end = 0;
        let count = line.line_fragments.len();
        let fragments = line
            .line_fragments
            .iter()
            .enumerate()
            .map(|(i, fragment)| {
                let start = fragment.line_offset.0 as usize;
                let end = start + fragment.match_length.0 as usize;
                let fragment = Fragment {
                    pre: Snippet::from(&text[last_end..start]),
                    matched: Snippet::from(&text[start..end]),
                    post: if i == count - 1 {
                        Snippet::from(&text[end..])
                    } else {
                        Snippet::default()
                    },
                };
                last_end = end;
                fragment
            })
            .collect();
        let context = |lines: &SurroundingLines| match lines {
            SurroundingLines::Absent => Snippet::default(),
            SurroundingLines::Lines(bytes) => Snippet::from(bytes.as_slice()),
        };
        ResultLine {
            url: file_url.at_line(line.line_number),
            file_name: file_name.clone(),
            line_num: line.line_number,
            fragments,
            before: context(&line.before),
            after: context(&line.after),
            score_debug: line.debug_score.clone(),
        }
    }
}

impl ResultId {
    pub(crate) fn new(repo: &RepoName, file: &FileName) -> ResultId {
        ResultId(format!("{}:{file}", repo.as_str()))
    }
}

impl FileUrl {
    /// The print page of the file in its indexed repository, on its first
    /// branch: `print?` and the encoded b, f, q and r parameters.
    pub(crate) fn new(file: &FileMatch, query: &QueryText) -> FileUrl {
        let mut values = vec![
            ("r".to_owned(), file.repository.as_str().to_owned()),
            (
                "f".to_owned(),
                String::from_utf8_lossy(file.file_name.as_bytes()).into_owned(),
            ),
            ("q".to_owned(), query.0.clone()),
        ];
        if let Some(branch) = file.branches.first() {
            values.push(("b".to_owned(), branch.0.clone()));
        }
        let values: QueryValues = values.into_iter().collect();
        FileUrl(format!("print?{values}"))
    }

    /// The print page names its lines #lN.
    pub(crate) fn at_line(&self, line: LineNumber) -> LineUrl {
        LineUrl(format!("{}#l{}", self.0, line.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zoekt_index::{
        ByteLen, ByteOffset, ChunkMatch, ContextLines, DebugScore, FileContent, FileVersion,
        LineFragmentMatch, LineOffset, MatchSite, SubRepository, SymbolInfo,
    };
    use zoekt_query::Q;

    use crate::last_input::MaxResults;

    fn file(repo: &str, name: &str, checksum: u8, matches: Matches) -> FileMatch {
        FileMatch {
            file_name: FileName::from(name.as_bytes().to_vec()),
            repository: RepoName::try_from(repo.to_owned()).unwrap(),
            sub_repository: SubRepository::Root,
            version: FileVersion::Unbranched,
            language: "Go".to_owned(),
            debug: "score-debug".to_owned(),
            branches: vec![BranchName("main".to_owned()), BranchName("dev".to_owned())],
            matches,
            content: FileContent::Omitted,
            checksum: Checksum([checksum; 8]),
            score: 0.0,
            repository_priority: 0.0,
            repository_id: zoekt_query::RepoId::from(0),
        }
    }

    fn fragment(line_offset: u32, match_length: u32) -> LineFragmentMatch {
        LineFragmentMatch {
            line_offset: LineOffset(line_offset),
            offset: ByteOffset(0),
            match_length: ByteLen(match_length),
            symbol_info: SymbolInfo::NoSymbol,
        }
    }

    fn line(text: &str, number: u32, fragments: Vec<LineFragmentMatch>) -> LineMatch {
        LineMatch {
            line: text.as_bytes().to_vec(),
            line_start: ByteOffset(0),
            line_end: ByteOffset(0),
            line_number: LineNumber(number),
            before: SurroundingLines::Lines(b"before\n".to_vec()),
            after: SurroundingLines::Absent,
            file_name: MatchSite::Content,
            score: 0.0,
            debug_score: "line-debug".to_owned(),
            line_fragments: GoVec::from(fragments),
        }
    }

    fn request(q: &str) -> FileSearchRequest {
        FileSearchRequest {
            query_text: QueryText::from(q),
            q: q.parse().unwrap(),
            num: MaxResults(20),
            context_lines: ContextLines(3),
            debug: DebugScore::Record,
        }
    }

    fn text(snippet: &Snippet) -> &str {
        std::str::from_utf8(snippet.as_bytes()).unwrap()
    }

    #[test]
    fn result_id_joins_repository_and_file() {
        let id = ResultId::new(
            &RepoName::try_from("github.com/x".to_owned()).unwrap(),
            &FileName::from(b"a/b.go".to_vec()),
        );
        assert_eq!(id, ResultId("github.com/x:a/b.go".to_owned()));
    }

    #[test]
    fn file_url_links_the_print_page_on_the_first_branch() {
        let file = file(
            "github.com/x/y",
            "dir/a b.go",
            1,
            Matches::Lines(Vec::new()),
        );
        let url = FileUrl::new(&file, &QueryText::from("foo bar&"));
        assert_eq!(
            url,
            FileUrl("print?b=main&f=dir%2Fa+b.go&q=foo+bar%26&r=github.com%2Fx%2Fy".to_owned())
        );
    }

    #[test]
    fn file_url_without_branches_has_no_branch_parameter() {
        let mut file = file("r", "f", 1, Matches::Lines(Vec::new()));
        file.branches.clear();
        assert_eq!(
            FileUrl::new(&file, &QueryText::from("q")),
            FileUrl("print?f=f&q=q&r=r".to_owned())
        );
    }

    #[test]
    fn line_url_anchors_the_line() {
        let url = FileUrl("print?f=a".to_owned());
        assert_eq!(
            url.at_line(LineNumber(12)),
            LineUrl("print?f=a#l12".to_owned())
        );
    }

    #[test]
    fn line_is_split_at_its_fragments_with_the_rest_on_the_last() {
        let matched = line("hello world foo!", 4, vec![fragment(0, 5), fragment(12, 3)]);
        let url = FileUrl("print?f=a".to_owned());
        let result = ResultLine::new(&matched, &FileName::from(b"a".to_vec()), &url);
        let fragments: Vec<(&str, &str, &str)> = result
            .fragments
            .iter()
            .map(|f| (text(&f.pre), text(&f.matched), text(&f.post)))
            .collect();
        assert_eq!(fragments, [("", "hello", ""), (" world ", "foo", "!")]);
        assert_eq!(result.url, LineUrl("print?f=a#l4".to_owned()));
        assert_eq!(result.line_num, LineNumber(4));
        assert_eq!(text(&result.before), "before\n");
        assert_eq!(text(&result.after), "");
        assert_eq!(result.score_debug, "line-debug");
    }

    #[test]
    fn line_without_fragments_has_none() {
        let matched = line("text", 1, Vec::new());
        let result = ResultLine::new(&matched, &FileName::default(), &FileUrl(String::new()));
        assert!(result.fragments.is_empty());
    }

    #[test]
    fn result_file_carries_its_lines_branches_and_link() {
        let matches = Matches::Lines(vec![line("needle", 2, vec![fragment(0, 6)])]);
        let file = file("r", "f.go", 1, matches);
        let result = ResultFile::new(&file, &QueryText::from("needle"), Occurrence::First);
        assert_eq!(result.result_id, ResultId("r:f.go".to_owned()));
        assert_eq!(
            result.url,
            FileUrl("print?b=main&f=f.go&q=needle&r=r".to_owned())
        );
        assert_eq!(
            result
                .branches
                .iter()
                .map(|b| b.0.as_str())
                .collect::<Vec<_>>(),
            ["main", "dev"]
        );
        assert_eq!(result.matches.len(), 1);
        assert_eq!(
            result.matches[0].url,
            LineUrl("print?b=main&f=f.go&q=needle&r=r#l2".to_owned())
        );
        assert_eq!(result.language, "Go");
        assert_eq!(result.score_debug, "score-debug");
    }

    #[test]
    fn chunk_matches_show_no_lines() {
        let chunks = Matches::Chunks(Vec::<ChunkMatch>::new());
        let result = ResultFile::new(
            &file("r", "f", 1, chunks),
            &QueryText::default(),
            Occurrence::First,
        );
        assert!(result.matches.is_empty());
    }

    #[test]
    fn files_with_repeated_content_point_at_the_first() {
        let result = SearchResult {
            files: GoVec::from(vec![
                file("r", "a", 1, Matches::Lines(Vec::new())),
                file("r", "b", 2, Matches::Lines(Vec::new())),
                file("s", "c", 1, Matches::Lines(Vec::new())),
            ]),
            ..Default::default()
        };
        let input = ResultInput::new(request("needle"), result);
        let occurrences: Vec<&Occurrence> =
            input.file_matches.iter().map(|f| &f.occurrence).collect();
        assert_eq!(
            occurrences,
            [
                &Occurrence::First,
                &Occurrence::First,
                &Occurrence::DuplicateOf(ResultId("r:a".to_owned())),
            ]
        );
    }

    #[test]
    fn result_page_remembers_the_form_and_shows_the_parsed_query() {
        let input = ResultInput::new(request("needle"), SearchResult::default());
        assert_eq!(input.last.query, QueryText::from("needle"));
        assert_eq!(input.last.num, MaxResults(20));
        assert_eq!(input.last.ctx, ContextLines(3));
        assert_eq!(input.last.auto_focus, AutoFocus::Focused);
        assert_eq!(input.last.debug, DebugScore::Record);
        assert_eq!(input.query_str, QueryText::from("needle"));
        assert_eq!(input.query, "needle".parse::<Q>().unwrap().to_string());
        assert_eq!(input.duration, NanoDuration(0));
        assert!(input.file_matches.is_empty());
    }

    #[test]
    fn negligible_queue_wait_is_hidden() {
        let result = SearchResult {
            stats: Stats {
                duration: NanoDuration(1000),
                wait: NanoDuration(99),
                ..Default::default()
            },
            ..Default::default()
        };
        let input = ResultInput::new(request("x"), result);
        assert_eq!(input.stats.wait, NanoDuration(0));
        assert_eq!(input.stats.duration, NanoDuration(1000));
    }

    #[test]
    fn significant_queue_wait_is_shown() {
        let result = SearchResult {
            stats: Stats {
                duration: NanoDuration(1000),
                wait: NanoDuration(100),
                ..Default::default()
            },
            ..Default::default()
        };
        let input = ResultInput::new(request("x"), result);
        assert_eq!(input.stats.wait, NanoDuration(100));
    }
}
