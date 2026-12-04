use std::collections::{BTreeMap, BTreeSet, HashMap};

use zoekt_index::GoSort;

use crate::query_shape::QueryShape;
use crate::result_page::{
    LineRanges, LineText, NumberedLine, PageResults, RepoDetail, ResultPage, ResultPath,
};

/// A file's matched lines, and its context lines by line number.
type FileLines = (Vec<NumberedLine>, BTreeMap<i64, Vec<u8>>);

/// The MCP search tool's output_mode argument.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum OutputMode {
    #[default]
    Lines,
    Files,
    Repos,
    ReposDetail,
    Unrecognized,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RepoListing {
    Names,
    Details,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MatchListing {
    Files,
    Lines,
}

/// Which searcher call answers a tool call, and how its result is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchPlan {
    List(RepoListing),
    Search(MatchListing),
}

impl OutputMode {
    /// Repo-only queries in lines mode list repositories, as the web UI does.
    /// Repository modes use List, because Search results are capped by
    /// MaxDocDisplayCount and can omit repositories with few hits.
    pub(crate) fn plan(self, shape: QueryShape) -> SearchPlan {
        match (self, shape) {
            (OutputMode::Lines, QueryShape::RepoOnly) | (OutputMode::Repos, _) => {
                SearchPlan::List(RepoListing::Names)
            }
            (OutputMode::ReposDetail, _) => SearchPlan::List(RepoListing::Details),
            (OutputMode::Files, _) => SearchPlan::Search(MatchListing::Files),
            (OutputMode::Lines, QueryShape::General) | (OutputMode::Unrecognized, _) => {
                SearchPlan::Search(MatchListing::Lines)
            }
        }
    }
}

impl RepoListing {
    /// Go formatRepoList.
    pub(crate) fn page(self, list: &zoekt_index::RepoList) -> ResultPage {
        let entries: &[zoekt_index::RepoListEntry] = match &list.repos {
            zoekt_index::ListedRepos::Entries(entries) => entries,
            zoekt_index::ListedRepos::Unset => &[],
        };
        let results = match self {
            RepoListing::Names => {
                let mut names: Vec<&zoekt_index::RepoName> =
                    entries.iter().map(|entry| &entry.repository.name).collect();
                names.sort();
                PageResults::Names(names.into_iter().map(ResultPath::from).collect())
            }
            RepoListing::Details => {
                let mut sorted: Vec<&zoekt_index::RepoListEntry> = entries.iter().collect();
                sorted.go_sort_by(|a, b| a.repository.name.cmp(&b.repository.name));
                PageResults::Repos(sorted.into_iter().map(RepoDetail::from).collect())
            }
        };
        ResultPage::new(entries.len(), entries.len(), results)
    }
}

impl MatchListing {
    /// Go formatSearchResult.
    pub(crate) fn page(self, result: &zoekt_index::SearchResult) -> ResultPage {
        let files: &[zoekt_index::FileMatch] = &result.files;
        let total = match result.stats.file_count {
            0 => files.len(),
            count => count,
        };
        let results = match self {
            MatchListing::Files => {
                let names: BTreeSet<ResultPath> = files.iter().map(ResultPath::from).collect();
                PageResults::Names(names.into_iter().collect())
            }
            MatchListing::Lines => PageResults::Lines(Self::group_lines(files)),
        };
        ResultPage::new(total, files.len(), results)
    }

    /// Matched lines plus their context lines, grouped per file into ranges.
    fn group_lines(files: &[zoekt_index::FileMatch]) -> BTreeMap<ResultPath, LineRanges> {
        // Go splitLines: no lines for empty content, otherwise the content
        // without one trailing newline, split on newlines.
        let split = |side: &zoekt_index::SurroundingLines| -> Vec<Vec<u8>> {
            match side {
                zoekt_index::SurroundingLines::Lines(content) if !content.is_empty() => {
                    let content = content.strip_suffix(b"\n").unwrap_or(content);
                    content
                        .split(|&byte| byte == b'\n')
                        .map(<[u8]>::to_vec)
                        .collect()
                }
                _ => Vec::new(),
            }
        };

        let mut order: Vec<ResultPath> = Vec::new();
        let mut entries: HashMap<ResultPath, FileLines> = HashMap::new();
        for file in files {
            let path = ResultPath::from(file);
            let (lines, context) = entries.entry(path.clone()).or_insert_with(|| {
                order.push(path.clone());
                (Vec::new(), BTreeMap::new())
            });
            let zoekt_index::Matches::Lines(matches) = &file.matches else {
                continue;
            };
            for line in matches {
                let number = i64::from(line.line_number.0);
                lines.push(NumberedLine {
                    number,
                    text: LineText::from(line.line.as_slice()),
                });
                let before = split(&line.before);
                let first_before = number - before.len() as i64;
                for (offset, text) in before.into_iter().enumerate() {
                    context.insert(first_before + offset as i64, text);
                }
                for (offset, text) in split(&line.after).into_iter().enumerate() {
                    context.insert(number + 1 + offset as i64, text);
                }
            }
        }

        let mut results = BTreeMap::new();
        for path in order {
            let Some((lines, mut context)) = entries.remove(&path) else {
                continue;
            };
            if lines.is_empty() {
                continue;
            }
            for line in &lines {
                context.remove(&line.number);
            }
            let context_lines = context.into_iter().map(|(number, text)| NumberedLine {
                number,
                text: LineText::from(text.as_slice()),
            });
            results.insert(path, lines.into_iter().chain(context_lines).collect());
        }
        results
    }
}

impl From<&str> for OutputMode {
    fn from(mode: &str) -> OutputMode {
        match mode {
            "" | "lines" => OutputMode::Lines,
            "files" => OutputMode::Files,
            "repos" => OutputMode::Repos,
            "repos_detail" => OutputMode::ReposDetail,
            _ => OutputMode::Unrecognized,
        }
    }
}
