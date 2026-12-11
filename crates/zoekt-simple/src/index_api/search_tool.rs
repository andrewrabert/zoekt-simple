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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result_page::json::{JsonText, ResultPageJson};

    fn line_match(number: u32, text: &str, before: &str, after: &str) -> zoekt_index::LineMatch {
        let side = |lines: &str| match lines {
            "" => zoekt_index::SurroundingLines::Absent,
            lines => zoekt_index::SurroundingLines::Lines(lines.as_bytes().to_vec()),
        };
        zoekt_index::LineMatch {
            line: text.as_bytes().to_vec(),
            line_start: zoekt_index::ByteOffset(0),
            line_end: zoekt_index::ByteOffset(0),
            line_number: zoekt_index::LineNumber(number),
            before: side(before),
            after: side(after),
            file_name: zoekt_index::MatchSite::Content,
            score: 0.0,
            debug_score: String::new(),
            line_fragments: Default::default(),
        }
    }

    fn file_match(repo: &str, name: &str, matches: zoekt_index::Matches) -> zoekt_index::FileMatch {
        zoekt_index::FileMatch {
            file_name: zoekt_index::FileName::from(name.as_bytes().to_vec()),
            repository: zoekt_index::RepoName::try_from(repo.to_owned()).unwrap(),
            sub_repository: zoekt_index::SubRepository::Root,
            version: zoekt_index::FileVersion::Unbranched,
            language: String::new(),
            debug: String::new(),
            branches: Vec::new(),
            matches,
            content: zoekt_index::FileContent::Omitted,
            checksum: Default::default(),
            score: 0.0,
            repository_priority: 0.0,
            repository_id: Default::default(),
        }
    }

    fn search_result(
        file_count: usize,
        files: Vec<zoekt_index::FileMatch>,
    ) -> zoekt_index::SearchResult {
        let mut result = zoekt_index::SearchResult::default();
        result.stats.file_count = file_count;
        result.files = files.into();
        result
    }

    fn repo_entry(name: &str) -> zoekt_index::RepoListEntry {
        let repository =
            zoekt_index::Repository::new(zoekt_index::RepoName::try_from(name.to_owned()).unwrap());
        zoekt_index::RepoListEntry {
            repository,
            index_metadata: Default::default(),
            stats: Default::default(),
        }
    }

    fn json(page: &ResultPage) -> String {
        JsonText(&ResultPageJson::from(page)).to_string()
    }

    #[test]
    fn parses_output_modes_with_lines_as_the_default() {
        let cases = [
            ("", OutputMode::Lines),
            ("lines", OutputMode::Lines),
            ("files", OutputMode::Files),
            ("repos", OutputMode::Repos),
            ("repos_detail", OutputMode::ReposDetail),
            ("Lines", OutputMode::Unrecognized),
            ("json", OutputMode::Unrecognized),
        ];
        for (text, mode) in cases {
            assert_eq!(OutputMode::from(text), mode, "{text:?}");
        }
        assert_eq!(OutputMode::default(), OutputMode::Lines);
    }

    #[test]
    fn plans_each_mode_and_query_shape() {
        use QueryShape::{General, RepoOnly};
        let cases = [
            (
                OutputMode::Lines,
                RepoOnly,
                SearchPlan::List(RepoListing::Names),
            ),
            (
                OutputMode::Lines,
                General,
                SearchPlan::Search(MatchListing::Lines),
            ),
            (
                OutputMode::Repos,
                General,
                SearchPlan::List(RepoListing::Names),
            ),
            (
                OutputMode::Repos,
                RepoOnly,
                SearchPlan::List(RepoListing::Names),
            ),
            (
                OutputMode::ReposDetail,
                General,
                SearchPlan::List(RepoListing::Details),
            ),
            (
                OutputMode::ReposDetail,
                RepoOnly,
                SearchPlan::List(RepoListing::Details),
            ),
            (
                OutputMode::Files,
                General,
                SearchPlan::Search(MatchListing::Files),
            ),
            (
                OutputMode::Files,
                RepoOnly,
                SearchPlan::Search(MatchListing::Files),
            ),
            (
                OutputMode::Unrecognized,
                General,
                SearchPlan::Search(MatchListing::Lines),
            ),
            (
                OutputMode::Unrecognized,
                RepoOnly,
                SearchPlan::Search(MatchListing::Lines),
            ),
        ];
        for (mode, shape, plan) in cases {
            assert_eq!(mode.plan(shape), plan, "{mode:?} {shape:?}");
        }
    }

    #[test]
    fn repo_names_are_sorted_and_complete() {
        let list = zoekt_index::RepoList {
            repos: zoekt_index::ListedRepos::Entries(vec![
                repo_entry("github.com/z/z"),
                repo_entry("github.com/a/b"),
                repo_entry("gitlab.com/m/n"),
            ]),
            ..Default::default()
        };
        assert_eq!(
            json(&RepoListing::Names.page(&list)),
            r#"{"results":["github.com/a/b","github.com/z/z","gitlab.com/m/n"],"returned":3,"total_matches":3,"truncated":false}"#
        );
    }

    #[test]
    fn repo_details_are_sorted_by_name() {
        let list = zoekt_index::RepoList {
            repos: zoekt_index::ListedRepos::Entries(vec![
                repo_entry("b/b/b"),
                repo_entry("a/a/a"),
            ]),
            ..Default::default()
        };
        assert_eq!(
            json(&RepoListing::Details.page(&list)),
            concat!(
                r#"{"results":["#,
                r#"{"name":"a/a/a","branches":[],"latest_commit_date":"0001-01-01T00:00:00Z","index_time":"0001-01-01T00:00:00Z"},"#,
                r#"{"name":"b/b/b","branches":[],"latest_commit_date":"0001-01-01T00:00:00Z","index_time":"0001-01-01T00:00:00Z"}"#,
                r#"],"returned":2,"total_matches":2,"truncated":false}"#
            )
        );
    }

    #[test]
    fn an_unset_repo_list_is_an_empty_page() {
        let list = zoekt_index::RepoList::default();
        assert_eq!(
            json(&RepoListing::Names.page(&list)),
            r#"{"results":[],"returned":0,"total_matches":0,"truncated":false}"#
        );
    }

    #[test]
    fn files_are_unique_sorted_repo_colon_paths() {
        let result = search_result(
            7,
            vec![
                file_match("r", "z.go", zoekt_index::Matches::Lines(Vec::new())),
                file_match("r", "a.go", zoekt_index::Matches::Lines(Vec::new())),
                file_match("r", "z.go", zoekt_index::Matches::Lines(Vec::new())),
            ],
        );
        assert_eq!(
            json(&MatchListing::Files.page(&result)),
            r#"{"results":["r:a.go","r:z.go"],"returned":3,"total_matches":7,"truncated":true}"#
        );
    }

    #[test]
    fn total_falls_back_to_the_returned_files() {
        let result = search_result(
            0,
            vec![file_match(
                "r",
                "a.go",
                zoekt_index::Matches::Lines(Vec::new()),
            )],
        );
        assert_eq!(
            json(&MatchListing::Files.page(&result)),
            r#"{"results":["r:a.go"],"returned":1,"total_matches":1,"truncated":false}"#
        );
    }

    #[test]
    fn lines_merge_matches_with_their_context_into_ranges() {
        let result = search_result(
            2,
            vec![
                file_match(
                    "r",
                    "a.go",
                    zoekt_index::Matches::Lines(vec![
                        line_match(5, "match five\n", "three\nfour\n", "six\n"),
                        line_match(6, "six match", "", "seven\n\n"),
                    ]),
                ),
                file_match(
                    "r",
                    "b.go",
                    zoekt_index::Matches::Lines(vec![line_match(1, "one", "", "")]),
                ),
                file_match(
                    "r",
                    "b.go",
                    zoekt_index::Matches::Lines(vec![line_match(10, "ten", "", "")]),
                ),
            ],
        );
        assert_eq!(
            json(&MatchListing::Lines.page(&result)),
            concat!(
                r#"{"results":{"#,
                r#""r:a.go":{"3-8":"three\nfour\nmatch five\nsix match\nseven\n"},"#,
                r#""r:b.go":{"1":"one","10":"ten"}"#,
                r#"},"returned":3,"total_matches":2,"truncated":false}"#
            )
        );
    }

    #[test]
    fn files_without_line_matches_are_left_out_of_lines() {
        let result = search_result(
            2,
            vec![
                file_match("r", "chunks.go", zoekt_index::Matches::Chunks(Vec::new())),
                file_match("r", "empty.go", zoekt_index::Matches::Lines(Vec::new())),
            ],
        );
        assert_eq!(
            json(&MatchListing::Lines.page(&result)),
            r#"{"results":{},"returned":2,"total_matches":2,"truncated":false}"#
        );
    }
}
