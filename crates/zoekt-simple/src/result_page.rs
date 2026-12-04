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
        let mut path = file.repository.0.as_bytes().to_vec();
        path.push(b':');
        path.extend_from_slice(file.file_name.as_bytes());
        ResultPath(path)
    }
}

impl From<&zoekt_index::RepoName> for ResultPath {
    fn from(name: &zoekt_index::RepoName) -> ResultPath {
        ResultPath(name.0.as_bytes().to_vec())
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
