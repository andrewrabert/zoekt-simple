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
        ResultId(format!("{}:{file}", repo.0))
    }
}

impl FileUrl {
    /// The print page of the file in its indexed repository, on its first
    /// branch: `print?` and the encoded b, f, q and r parameters.
    pub(crate) fn new(file: &FileMatch, query: &QueryText) -> FileUrl {
        let mut values = vec![
            ("r".to_owned(), file.repository.0.clone()),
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
