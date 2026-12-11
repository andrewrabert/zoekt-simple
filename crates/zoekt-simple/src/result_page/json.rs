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

/// A value written as compact JSON.
pub(crate) struct JsonText<'a, T>(pub(crate) &'a T);

impl<T: serde::Serialize> std::fmt::Display for JsonText<'_, T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&serde_json::to_string(self.0).map_err(|_| std::fmt::Error)?)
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
            name: detail.name.as_str().to_owned(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result_page::{LineRanges, NumberedLine};

    fn go_time_text(rfc3339: &str) -> String {
        let time = chrono::DateTime::parse_from_rfc3339(rfc3339).unwrap();
        let mut out = Vec::new();
        go_time(&time, &mut serde_json::Serializer::new(&mut out)).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn page_json(page: &ResultPage) -> String {
        JsonText(&ResultPageJson::from(page)).to_string()
    }

    #[test]
    fn go_time_uses_z_for_utc_and_omits_a_zero_fraction() {
        assert_eq!(
            go_time_text("2024-01-02T03:04:05+00:00"),
            r#""2024-01-02T03:04:05Z""#
        );
    }

    #[test]
    fn go_time_trims_trailing_zeros_of_the_fraction() {
        assert_eq!(
            go_time_text("2024-01-02T03:04:05.120000Z"),
            r#""2024-01-02T03:04:05.12Z""#
        );
        assert_eq!(
            go_time_text("2024-01-02T03:04:05.000000001Z"),
            r#""2024-01-02T03:04:05.000000001Z""#
        );
    }

    #[test]
    fn go_time_writes_non_zero_offsets_as_hours_and_minutes() {
        assert_eq!(
            go_time_text("2024-01-02T03:04:05+05:30"),
            r#""2024-01-02T03:04:05+05:30""#
        );
        assert_eq!(
            go_time_text("2024-01-02T03:04:05-08:00"),
            r#""2024-01-02T03:04:05-08:00""#
        );
    }

    #[test]
    fn go_zero_time_is_year_one() {
        let zero = zoekt_index::Timestamp::default();
        let mut out = Vec::new();
        go_time(
            zero.as_datetime(),
            &mut serde_json::Serializer::new(&mut out),
        )
        .unwrap();
        assert_eq!(out, br#""0001-01-01T00:00:00Z""#);
    }

    #[test]
    fn names_page_is_a_list_of_strings() {
        let page = ResultPage::new(
            5,
            2,
            PageResults::Names(vec![
                ResultPath(b"a/b:x.go".to_vec()),
                ResultPath(b"a/b:bad\xff".to_vec()),
            ]),
        );
        assert_eq!(
            page_json(&page),
            r#"{"results":["a/b:x.go","a/b:bad�"],"returned":2,"total_matches":5,"truncated":true}"#
        );
    }

    #[test]
    fn empty_names_page_has_an_empty_list() {
        let page = ResultPage::new(0, 0, PageResults::Names(Vec::new()));
        assert_eq!(
            page_json(&page),
            r#"{"results":[],"returned":0,"total_matches":0,"truncated":false}"#
        );
    }

    #[test]
    fn lines_page_maps_files_to_line_ranges() {
        let ranges: LineRanges = vec![
            NumberedLine {
                number: 3,
                text: LineText(b"three".to_vec()),
            },
            NumberedLine {
                number: 4,
                text: LineText(b"f\xf0\x9f".to_vec()),
            },
            NumberedLine {
                number: 9,
                text: LineText(b"nine \"q\"".to_vec()),
            },
        ]
        .into_iter()
        .collect();
        let page = ResultPage::new(
            1,
            1,
            PageResults::Lines(BTreeMap::from([(ResultPath(b"r:f.go".to_vec()), ranges)])),
        );
        assert_eq!(
            page_json(&page),
            r#"{"results":{"r:f.go":{"3-4":"three\nf��","9":"nine \"q\""}},"returned":1,"total_matches":1,"truncated":false}"#
        );
    }

    #[test]
    fn repos_page_lists_details_with_go_times() {
        let detail = RepoDetail {
            name: zoekt_index::RepoName::try_from("h/o/r".to_owned()).unwrap(),
            branches: vec![RepoBranch {
                name: zoekt_index::BranchName("main".to_owned()),
                version: zoekt_index::CommitId("abc".to_owned()),
            }],
            latest_commit_date: chrono::DateTime::parse_from_rfc3339("2024-01-02T03:04:05+02:00")
                .unwrap()
                .into(),
            index_time: chrono::DateTime::parse_from_rfc3339("2024-03-04T05:06:07.5Z")
                .unwrap()
                .into(),
        };
        let page = ResultPage::new(1, 1, PageResults::Repos(vec![detail]));
        assert_eq!(
            page_json(&page),
            r#"{"results":[{"name":"h/o/r","branches":[{"name":"main","version":"abc"}],"latest_commit_date":"2024-01-02T03:04:05+02:00","index_time":"2024-03-04T05:06:07.5Z"}],"returned":1,"total_matches":1,"truncated":false}"#
        );
    }
}
