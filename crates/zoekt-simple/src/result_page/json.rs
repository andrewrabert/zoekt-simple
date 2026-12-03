use std::collections::BTreeMap;

use super::{Completeness, LineText, PageResults, RepoBranch, RepoDetail, ResultPage, ResultPath};
use crate::file_content::FileContent;

#[derive(Debug, serde::Serialize)]
pub(crate) struct ResultPageJson {
    results: PageResultsJson,
    returned: usize,
    total_matches: usize,
    truncated: bool,
}

#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub(crate) enum PageResultsJson {
    Names(Vec<String>),
    Repos(Vec<RepoDetailJson>),
    Lines(BTreeMap<String, BTreeMap<String, String>>),
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct RepoDetailJson {
    name: String,
    branches: Vec<RepoBranchJson>,
    #[serde(serialize_with = "go_time")]
    latest_commit_date: chrono::DateTime<chrono::FixedOffset>,
    #[serde(serialize_with = "go_time")]
    index_time: chrono::DateTime<chrono::FixedOffset>,
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct RepoBranchJson {
    name: String,
    version: String,
}

/// A value written as Go's json.Marshal writes it: serde_json output with
/// <, >, &, U+2028 and U+2029 escaped inside strings.
pub(crate) struct GoJson<'a, T>(pub(crate) &'a T);

impl<T: serde::Serialize> std::fmt::Display for GoJson<'_, T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let encoded = zoekt_index::go_json::to_vec(self.0).map_err(|_| std::fmt::Error)?;
        f.write_str(std::str::from_utf8(&encoded).map_err(|_| std::fmt::Error)?)
    }
}

/// Go time.Time MarshalJSON: RFC 3339 with the fraction's trailing zeros
/// trimmed, and "Z" for a zero offset.
fn go_time<S: serde::Serializer>(
    time: &chrono::DateTime<chrono::FixedOffset>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let mut text = time.format("%Y-%m-%dT%H:%M:%S").to_string();
    let nanos = time.timestamp_subsec_nanos();
    if nanos != 0 {
        let fraction = format!("{nanos:09}");
        text.push('.');
        text.push_str(fraction.trim_end_matches('0'));
    }
    let offset = time.offset().local_minus_utc();
    if offset == 0 {
        text.push('Z');
    } else {
        let sign = if offset < 0 { '-' } else { '+' };
        let minutes = offset.unsigned_abs() / 60;
        text.push_str(&format!("{sign}{:02}:{:02}", minutes / 60, minutes % 60));
    }
    serializer.serialize_str(&text)
}

impl From<&ResultPage> for ResultPageJson {
    fn from(page: &ResultPage) -> ResultPageJson {
        ResultPageJson {
            results: PageResultsJson::from(&page.results),
            returned: page.returned,
            total_matches: page.total_matches,
            truncated: page.truncated == Completeness::Truncated,
        }
    }
}

impl From<&PageResults> for PageResultsJson {
    fn from(results: &PageResults) -> PageResultsJson {
        // Go writes each invalid UTF-8 byte of a string as U+FFFD.
        let path_text = |path: &ResultPath| FileContent::from(path.0.clone()).to_text();
        let line_text = |line: &LineText| FileContent::from(line.0.clone()).to_text();
        match results {
            PageResults::Names(names) => {
                PageResultsJson::Names(names.iter().map(path_text).collect())
            }
            PageResults::Repos(repos) => {
                PageResultsJson::Repos(repos.iter().map(RepoDetailJson::from).collect())
            }
            PageResults::Lines(files) => PageResultsJson::Lines(
                files
                    .iter()
                    .map(|(path, ranges)| {
                        let ranges = ranges
                            .0
                            .iter()
                            .map(|(key, text)| (key.clone(), line_text(text)))
                            .collect();
                        (path_text(path), ranges)
                    })
                    .collect(),
            ),
        }
    }
}

impl From<&RepoDetail> for RepoDetailJson {
    fn from(detail: &RepoDetail) -> RepoDetailJson {
        RepoDetailJson {
            name: detail.name.0.clone(),
            branches: detail.branches.iter().map(RepoBranchJson::from).collect(),
            latest_commit_date: *detail.latest_commit_date.as_datetime(),
            index_time: *detail.index_time.as_datetime(),
        }
    }
}

impl From<&RepoBranch> for RepoBranchJson {
    fn from(branch: &RepoBranch) -> RepoBranchJson {
        RepoBranchJson {
            name: branch.name.0.clone(),
            version: branch.version.0.clone(),
        }
    }
}
