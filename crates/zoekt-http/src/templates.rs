use askama::Template;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
// Used by the template code askama generates in this module.
#[allow(unused_imports)]
use zoekt_index::DebugScore;

use crate::error_chain::ErrorChain;
#[allow(unused_imports)]
use crate::escape::Escaper;
use crate::plain_error::PlainError;
use crate::print::PrintInput;
use crate::repo_list::RepoListInput;
#[allow(unused_imports)]
use crate::results::Occurrence;
use crate::results::ResultInput;
use crate::search_box::SearchBoxInput;
#[allow(unused_imports)]
use crate::snippet::ContextSide;

/// The shared `<head>` of every page (zoekt-simple's ui.TemplateText["head"]).
pub const HEAD_HTML: &str = include_str!("../templates/head.html");

/// Go sniffs the type of each page; every HTML page starts with whitespace and `<html`.
const HTML: &str = "text/html; charset=utf-8";

/// The front page (Go template "search").
#[derive(Template)]
#[template(path = "search.html", escape = "none")]
pub(crate) struct SearchBoxPage {
    pub(crate) input: SearchBoxInput,
}

/// Go template "about".
#[derive(Template)]
#[template(path = "about.html", escape = "none")]
pub(crate) struct AboutPage {
    pub(crate) input: SearchBoxInput,
}

/// Go template "results".
#[derive(Template)]
#[template(path = "results.html", escape = "none")]
pub(crate) struct ResultsPage {
    pub(crate) input: ResultInput,
}

/// Go template "repolist".
#[derive(Template)]
#[template(path = "repolist.html", escape = "none")]
pub(crate) struct RepoListPage {
    pub(crate) input: RepoListInput,
}

/// Go template "print".
#[derive(Template)]
#[template(path = "print.html", escape = "none")]
pub(crate) struct PrintPage {
    pub(crate) input: PrintInput,
}

/// Go template "robots".
#[derive(Template)]
#[template(path = "robots.txt", escape = "none")]
pub(crate) struct RobotsPage;

/// A rendered page, or Go's 418 with the template execution error.
macro_rules! page_response {
    ($page:ty, $content_type:expr) => {
        impl IntoResponse for $page {
            fn into_response(self) -> Response {
                match self.render() {
                    Ok(body) => (
                        [(header::CONTENT_TYPE, $content_type)],
                        crate::escape::restore_raw_bytes(body),
                    )
                        .into_response(),
                    Err(err) => {
                        PlainError::new(StatusCode::IM_A_TEAPOT, ErrorChain(&err).to_string())
                            .into_response()
                    }
                }
            }
        }
    };
}

page_response!(SearchBoxPage, HTML);
page_response!(AboutPage, HTML);
page_response!(ResultsPage, HTML);
page_response!(RepoListPage, HTML);
page_response!(PrintPage, HTML);
page_response!(RobotsPage, "text/plain; charset=utf-8");

#[cfg(test)]
mod tests {
    use super::*;
    use zoekt_index::{
        BranchName, CommitId, FileName, GoVec, LineNumber, NanoDuration, RepoMetadata, RepoName,
        RepoStats, RepoUrl, Stats, Timestamp,
    };

    use crate::last_input::{AutoFocus, LastInput, MaxResults, QueryText};
    use crate::repo_list::{BranchRow, CommitUrl, RepoRow};
    use crate::results::{FileUrl, Fragment, LineUrl, ResultFile, ResultId, ResultLine};
    use crate::snippet::Snippet;

    async fn body(response: Response) -> (Option<String>, Vec<u8>) {
        assert_eq!(response.status(), StatusCode::OK);
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .map(|value| value.to_str().unwrap().to_owned());
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec();
        (content_type, body)
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack
            .windows(needle.len())
            .any(|window| window == needle)
    }

    fn last(query: &str, num: i64) -> LastInput {
        LastInput {
            query: QueryText::from(query),
            num: MaxResults(num),
            auto_focus: AutoFocus::Focused,
            ..Default::default()
        }
    }

    fn snippet(text: &[u8]) -> Snippet {
        Snippet::from(text)
    }

    fn search_box(query: &str) -> SearchBoxInput {
        SearchBoxInput {
            last: last(query, 50),
            stats: RepoStats {
                repos: 2,
                documents: 3,
                index_bytes: 20 * 1024 + 5,
                content_bytes: 5,
                ..Default::default()
            },
            uptime: NanoDuration(1_500_000_000),
        }
    }

    fn result_file(occurrence: Occurrence) -> ResultFile {
        ResultFile {
            file_name: FileName::from(b"a\xff.go".to_vec()),
            repo: RepoName::try_from("r".to_owned()).unwrap(),
            result_id: ResultId("r:a.go".to_owned()),
            language: "Go".to_owned(),
            occurrence,
            branches: GoVec::from(vec![BranchName("main".to_owned())]),
            matches: GoVec::from(vec![ResultLine {
                url: LineUrl("print?f=a.go#l7".to_owned()),
                file_name: FileName::from(b"a.go".to_vec()),
                line_num: LineNumber(7),
                fragments: GoVec::from(vec![Fragment {
                    pre: snippet(b"say <"),
                    matched: snippet(b"hello"),
                    post: snippet(b"> now\n"),
                }]),
                before: snippet(b"six\n"),
                after: Snippet::default(),
                score_debug: String::new(),
            }]),
            url: FileUrl("print?f=a.go".to_owned()),
            score_debug: String::new(),
        }
    }

    #[tokio::test]
    async fn robots_page_is_plain_text() {
        let (content_type, body) = body(RobotsPage.into_response()).await;
        assert_eq!(content_type.as_deref(), Some("text/plain; charset=utf-8"));
        assert_eq!(body, b"\nuser-agent: *\ndisallow: /search\n");
    }

    #[tokio::test]
    async fn search_box_page_shows_the_query_and_index_size() {
        let page = SearchBoxPage {
            input: search_box("hello world"),
        };
        let (content_type, body) = body(page.into_response()).await;
        assert_eq!(content_type.as_deref(), Some("text/html; charset=utf-8"));
        assert!(contains(&body, b"value=hello&#32;world"));
        assert!(contains(&body, b"Used 20K mem for"));
        assert!(contains(&body, b"3 documents (5)"));
        assert!(contains(&body, b"from 2 repositories."));
    }

    #[tokio::test]
    async fn search_box_without_query_has_no_value() {
        let (_, body) = body(
            SearchBoxPage {
                input: search_box(""),
            }
            .into_response(),
        )
        .await;
        assert!(!contains(&body, b"value="));
    }

    #[tokio::test]
    async fn about_page_shows_uptime_and_index_size() {
        let (content_type, body) = body(
            AboutPage {
                input: search_box(""),
            }
            .into_response(),
        )
        .await;
        assert_eq!(content_type.as_deref(), Some("text/html; charset=utf-8"));
        assert!(contains(&body, b"Uptime 1.5s"));
        assert!(contains(&body, b"Used 20K memory for"));
    }

    #[tokio::test]
    async fn print_page_numbers_each_escaped_line() {
        let input = PrintInput {
            repo: RepoName::try_from("r".to_owned()).unwrap(),
            name: FileName::from(b"a<b>.go".to_vec()),
            lines: vec![snippet(b"first <line>"), snippet(b"raw \xff byte")],
            last: last("q", 50),
        };
        let (content_type, body) = body(PrintPage { input }.into_response()).await;
        assert_eq!(content_type.as_deref(), Some("text/html; charset=utf-8"));
        assert!(contains(&body, b"<title>r:a&lt;b&gt;.go</title>"));
        assert!(contains(
            &body,
            b"<pre id=\"l1\" class=\"inline-pre\"><span class=\"noselect\"><a href=\"#l1\">1</a>: </span>first &lt;line&gt;</pre>"
        ));
        assert!(contains(
            &body,
            b"<a href=\"#l2\">2</a>: </span>raw \xff byte</pre>"
        ));
    }

    #[tokio::test]
    async fn results_page_shows_matches_with_context() {
        let input = ResultInput {
            last: last("a<b", 50),
            query_str: QueryText::from("a<b"),
            query: "substr:\"a<b\"".to_owned(),
            stats: Stats {
                match_count: 1,
                file_count: 1,
                ..Default::default()
            },
            duration: NanoDuration(0),
            file_matches: GoVec::from(vec![result_file(Occurrence::First)]),
        };
        let (content_type, body) = body(ResultsPage { input }.into_response()).await;
        assert_eq!(content_type.as_deref(), Some("text/html; charset=utf-8"));
        assert!(contains(&body, b"<title>Results for a&lt;b</title>"));
        assert!(contains(
            &body,
            b"encodeURIComponent(\"a\\u003cb\" + \" \" + atom)"
        ));
        assert!(contains(&body, b"\"num=\" +  50 ;"));
        assert!(contains(&body, b"Found 1 results in 1 files."));
        assert!(contains(&body, b"r:a\xff.go"));
        assert!(contains(
            &body,
            b"<span class=\"label label-default\">main</span>,"
        ));
        assert!(contains(&body, b"zoektAddQ('lang:&quot;Go&quot;')"));
        assert!(contains(
            &body,
            b"<a href=\"print?f=a.go#l7\"><u>7</u></a>:</span>"
        ));
        assert!(contains(&body, b"<u>6</u>:</span>"));
        assert!(contains(&body, b"say &lt;<b>hello</b>&gt; now<p"));
    }

    #[tokio::test]
    async fn results_page_offers_more_when_showing_fewer_files_than_found() {
        let input = ResultInput {
            last: last("x y", 2),
            query_str: QueryText::from("x y"),
            query: String::new(),
            stats: Stats {
                match_count: 9,
                file_count: 5,
                ..Default::default()
            },
            duration: NanoDuration(0),
            file_matches: GoVec::from(vec![result_file(Occurrence::First)]),
        };
        let (_, body) = body(ResultsPage { input }.into_response()).await;
        assert!(contains(&body, b"showing top 1 files"));
        assert!(contains(
            &body,
            b"href=\"search?q=x%20y&num=6\">show more</a>"
        ));
    }

    #[tokio::test]
    async fn results_page_links_duplicates_to_the_first_result() {
        let input = ResultInput {
            last: last("q", 50),
            query_str: QueryText::from("q"),
            query: String::new(),
            stats: Stats::default(),
            duration: NanoDuration(0),
            file_matches: GoVec::from(vec![result_file(Occurrence::DuplicateOf(ResultId(
                "s:b.go".to_owned(),
            )))]),
        };
        let (_, body) = body(ResultsPage { input }.into_response()).await;
        assert!(contains(
            &body,
            b"<a class=\"label label-dup\" href=\"#s%3ab.go\">Duplicate result</a>"
        ));
        assert!(!contains(&body, b"<b>hello</b>"));
    }

    fn repo_row() -> RepoRow {
        RepoRow {
            name: RepoName::try_from("r<x>".to_owned()).unwrap(),
            url: RepoUrl("https://example.com/r".to_owned()),
            index_time: Timestamp::from(
                chrono::DateTime::parse_from_rfc3339("2024-05-06T07:08:09+02:00").unwrap(),
            ),
            branches: GoVec::from(vec![BranchRow {
                name: BranchName("main".to_owned()),
                version: CommitId("abc".to_owned()),
                url: CommitUrl("https://example.com/r/commit/abc".to_owned()),
            }]),
            files: 4,
            metadata: RepoMetadata::Unset,
            size: 100,
            memory_size: 200,
        }
    }

    #[tokio::test]
    async fn repo_list_page_shows_each_repository() {
        let input = RepoListInput {
            last: last("r:x", 5),
            stats: RepoStats {
                repos: 1,
                documents: 4,
                content_bytes: 100,
                ..Default::default()
            },
            repos: GoVec::from(vec![repo_row()]),
        };
        let (content_type, body) = body(RepoListPage { input }.into_response()).await;
        assert_eq!(content_type.as_deref(), Some("text/html; charset=utf-8"));
        assert!(contains(
            &body,
            b"Found 1 repositories (4 files, 100B content)"
        ));
        assert!(contains(
            &body,
            b"href=\"search?q=r%3ax&num=5&order=revname\""
        ));
        assert!(contains(
            &body,
            b"<td><a href=\"https://example.com/r\">r&lt;x&gt;</a></td>"
        ));
        assert!(contains(&body, b"<small>May 06, 2024 07:08</small>"));
        assert!(contains(
            &body,
            b"href=\"https://example.com/r/commit/abc\">main</a> </tt>&nbsp;"
        ));
        assert!(contains(&body, b"<small>4 files (100B)</small>"));
        assert!(contains(&body, b"<small>200B</td>"));
    }

    #[tokio::test]
    async fn repo_list_page_without_limit_omits_num_from_sort_links() {
        let input = RepoListInput {
            last: last("r:x", 0),
            stats: RepoStats::default(),
            repos: GoVec::default(),
        };
        let (_, body) = body(RepoListPage { input }.into_response()).await;
        assert!(contains(&body, b"href=\"search?q=r%3ax&order=name\""));
        assert!(contains(
            &body,
            b"Found 0 repositories (0 files, 0B content)"
        ));
    }

    #[tokio::test]
    async fn repo_without_url_or_commit_link_is_not_linked() {
        let mut row = repo_row();
        row.url = RepoUrl::default();
        row.branches[0].url = CommitUrl::default();
        let input = RepoListInput {
            last: last("r:x", 0),
            stats: RepoStats::default(),
            repos: GoVec::from(vec![row]),
        };
        let (_, body) = body(RepoListPage { input }.into_response()).await;
        assert!(contains(&body, b"<td>r&lt;x&gt;</td>"));
        assert!(contains(&body, b"main&nbsp;"));
    }

    #[test]
    fn shared_head_is_html() {
        assert!(HEAD_HTML.contains("<head>"));
    }
}
