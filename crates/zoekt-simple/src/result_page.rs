use std::collections::BTreeMap;

use zoekt_index::GoSort;

pub(crate) mod json;

/// The {results, returned, total_matches, truncated} envelope shared by the
/// MCP search tool and `search --json`.
#[derive(Debug)]
pub(crate) struct ResultPage {
    results: PageResults,
    returned: usize,
    total_matches: usize,
    truncated: Completeness,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Completeness {
    Complete,
    Truncated,
}

#[derive(Debug)]
pub(crate) enum PageResults {
    Names(Vec<ResultPath>),
    Repos(Vec<RepoDetail>),
    Lines(BTreeMap<ResultPath, LineRanges>),
}

/// A repository plus what is needed to tell whether anything indexed from it
/// could have changed.
#[derive(Debug)]
pub(crate) struct RepoDetail {
    name: zoekt_index::RepoName,
    branches: Vec<RepoBranch>,
    latest_commit_date: zoekt_index::Timestamp,
    index_time: zoekt_index::Timestamp,
}

/// One indexed branch and the commit it was indexed at.
#[derive(Debug)]
pub(crate) struct RepoBranch {
    name: zoekt_index::BranchName,
    version: zoekt_index::CommitId,
}

/// A result name as raw bytes: "repo:file" for files, the repository name
/// for repository listings.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ResultPath(Vec<u8>);

/// One line of text without its trailing newlines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LineText(Vec<u8>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NumberedLine {
    pub(crate) number: i64,
    pub(crate) text: LineText,
}

/// Consecutive lines grouped into ranges keyed "N" or "N-M", each holding
/// the lines joined with newlines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LineRanges(BTreeMap<String, LineText>);

impl ResultPage {
    pub(crate) fn new(total_matches: usize, returned: usize, results: PageResults) -> ResultPage {
        let truncated = if total_matches > returned {
            Completeness::Truncated
        } else {
            Completeness::Complete
        };
        ResultPage {
            results,
            returned,
            total_matches,
            truncated,
        }
    }
}

impl From<&zoekt_index::RepoListEntry> for RepoDetail {
    fn from(entry: &zoekt_index::RepoListEntry) -> RepoDetail {
        RepoDetail {
            name: entry.repository.name.clone(),
            branches: entry
                .repository
                .branches
                .iter()
                .map(RepoBranch::from)
                .collect(),
            latest_commit_date: entry.repository.latest_commit_date,
            index_time: entry.index_metadata.index_time,
        }
    }
}

impl From<&zoekt_index::RepositoryBranch> for RepoBranch {
    fn from(branch: &zoekt_index::RepositoryBranch) -> RepoBranch {
        RepoBranch {
            name: branch.name.clone(),
            version: branch.version.clone(),
        }
    }
}

/// Go's grouping of sorted lines into ranges. The sort is Go's unstable
/// sort.Slice, so the text kept for a duplicated line number matches Go.
impl FromIterator<NumberedLine> for LineRanges {
    fn from_iter<I: IntoIterator<Item = NumberedLine>>(iter: I) -> LineRanges {
        let mut lines: Vec<NumberedLine> = iter.into_iter().collect();
        lines.go_sort_by(|a, b| a.number.cmp(&b.number));
        let mut ranges = BTreeMap::new();
        let mut lines = lines.into_iter();
        let Some(first) = lines.next() else {
            return LineRanges(ranges);
        };
        let range_key = |start: i64, end: i64| {
            if start == end {
                start.to_string()
            } else {
                format!("{start}-{end}")
            }
        };
        let (mut start, mut end) = (first.number, first.number);
        let mut texts: Vec<LineText> = vec![first.text];
        for line in lines {
            if line.number == end + 1 {
                end = line.number;
                texts.push(line.text);
            } else {
                let joined = texts
                    .iter()
                    .map(|text| text.0.as_slice())
                    .collect::<Vec<_>>()
                    .join(&b'\n');
                ranges.insert(range_key(start, end), LineText(joined));
                start = line.number;
                end = line.number;
                texts = vec![line.text];
            }
        }
        let joined = texts
            .iter()
            .map(|text| text.0.as_slice())
            .collect::<Vec<_>>()
            .join(&b'\n');
        ranges.insert(range_key(start, end), LineText(joined));
        LineRanges(ranges)
    }
}

/// Go `f.Repository + ":" + f.FileName`.
impl From<&zoekt_index::FileMatch> for ResultPath {
    fn from(file: &zoekt_index::FileMatch) -> ResultPath {
        let mut path = file.repository.as_str().as_bytes().to_vec();
        path.push(b':');
        path.extend_from_slice(file.file_name.as_bytes());
        ResultPath(path)
    }
}

impl From<&zoekt_index::RepoName> for ResultPath {
    fn from(name: &zoekt_index::RepoName) -> ResultPath {
        ResultPath(name.as_str().as_bytes().to_vec())
    }
}

/// Go `strings.TrimRight(string(line), "\n")`.
impl From<&[u8]> for LineText {
    fn from(line: &[u8]) -> LineText {
        let end = line
            .iter()
            .rposition(|&byte| byte != b'\n')
            .map_or(0, |last| last + 1);
        LineText(line[..end].to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(number: i64, text: &str) -> NumberedLine {
        NumberedLine {
            number,
            text: LineText::from(text.as_bytes()),
        }
    }

    fn ranges(lines: Vec<NumberedLine>) -> Vec<(String, String)> {
        let LineRanges(ranges) = lines.into_iter().collect();
        ranges
            .into_iter()
            .map(|(key, text)| (key, String::from_utf8(text.0).unwrap()))
            .collect()
    }

    #[test]
    fn a_page_is_truncated_when_more_matched_than_returned() {
        let page = ResultPage::new(10, 3, PageResults::Names(Vec::new()));
        assert_eq!(page.truncated, Completeness::Truncated);
        assert_eq!((page.total_matches, page.returned), (10, 3));
    }

    #[test]
    fn a_page_is_complete_when_everything_was_returned() {
        assert_eq!(
            ResultPage::new(3, 3, PageResults::Names(Vec::new())).truncated,
            Completeness::Complete
        );
        assert_eq!(
            ResultPage::new(0, 0, PageResults::Names(Vec::new())).truncated,
            Completeness::Complete
        );
    }

    #[test]
    fn groups_consecutive_lines_into_ranges() {
        let grouped = ranges(vec![
            line(1, "a"),
            line(2, "b"),
            line(3, "c"),
            line(5, "e"),
            line(7, "g"),
            line(8, "h"),
        ]);
        assert_eq!(
            grouped,
            [
                ("1-3".to_owned(), "a\nb\nc".to_owned()),
                ("5".to_owned(), "e".to_owned()),
                ("7-8".to_owned(), "g\nh".to_owned()),
            ]
        );
    }

    #[test]
    fn sorts_lines_before_grouping() {
        let grouped = ranges(vec![
            line(12, "twelve"),
            line(10, "ten"),
            line(11, "eleven"),
        ]);
        assert_eq!(
            grouped,
            [("10-12".to_owned(), "ten\neleven\ntwelve".to_owned())]
        );
    }

    #[test]
    fn range_keys_are_ordered_as_text() {
        let grouped = ranges(vec![line(9, "nine"), line(100, "hundred")]);
        let keys: Vec<&str> = grouped.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, ["100", "9"]);
    }

    #[test]
    fn a_duplicated_line_number_starts_a_new_range() {
        let grouped = ranges(vec![line(4, "first"), line(4, "second")]);
        assert_eq!(grouped.len(), 1);
        assert_eq!(grouped[0].0, "4");
    }

    #[test]
    fn no_lines_make_no_ranges() {
        assert_eq!(ranges(Vec::new()), []);
    }

    #[test]
    fn line_text_drops_only_trailing_newlines() {
        assert_eq!(LineText::from(&b"code\n\n"[..]), LineText(b"code".to_vec()));
        assert_eq!(
            LineText::from(&b"code\r\n"[..]),
            LineText(b"code\r".to_vec())
        );
        assert_eq!(LineText::from(&b"\nlead"[..]), LineText(b"\nlead".to_vec()));
        assert_eq!(LineText::from(&b"\n\n"[..]), LineText::default());
        assert_eq!(LineText::from(&b""[..]), LineText::default());
    }

    #[test]
    fn result_path_of_a_repository_is_its_name() {
        let name = zoekt_index::RepoName::try_from("github.com/o/r".to_owned()).unwrap();
        assert_eq!(
            ResultPath::from(&name),
            ResultPath(b"github.com/o/r".to_vec())
        );
    }

    #[test]
    fn repo_detail_keeps_branches_and_times() {
        let commit = chrono::DateTime::parse_from_rfc3339("2024-01-02T03:04:05+01:00").unwrap();
        let indexed = chrono::DateTime::parse_from_rfc3339("2024-02-03T04:05:06Z").unwrap();
        let mut repository = zoekt_index::Repository::new(
            zoekt_index::RepoName::try_from("h/o/r".to_owned()).unwrap(),
        );
        repository.branches = vec![zoekt_index::RepositoryBranch {
            name: zoekt_index::BranchName("main".to_owned()),
            version: zoekt_index::CommitId("abc123".to_owned()),
        }]
        .into();
        repository.latest_commit_date = commit.into();
        let entry = zoekt_index::RepoListEntry {
            repository,
            index_metadata: zoekt_index::IndexMetadata {
                index_time: indexed.into(),
                ..Default::default()
            },
            stats: Default::default(),
        };
        let detail = RepoDetail::from(&entry);
        assert_eq!(
            detail.name,
            zoekt_index::RepoName::try_from("h/o/r".to_owned()).unwrap()
        );
        assert_eq!(detail.branches.len(), 1);
        assert_eq!(detail.branches[0].name.0, "main");
        assert_eq!(detail.branches[0].version.0, "abc123");
        assert_eq!(*detail.latest_commit_date.as_datetime(), commit);
        assert_eq!(*detail.index_time.as_datetime(), indexed);
    }
}
