use zoekt_index::{BranchName, ContextLines, DebugScore, FileName, QueryValues, RepoName};
use zoekt_query::{
    Atom, Branch, BranchMatch, Case, Flags, GoRegex, Q, Regexp, RegexpQuery, Repo, ResultType,
    Scope,
};

use crate::last_input::{MaxResults, QueryText};
use crate::page_error::PageError;
use crate::repo_order::RepoOrder;
use crate::search_request::SearchRequest;

/// How /search answers (its `format` parameter).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResponseFormat {
    Html,
    Json,
}

/// How /print answers (its `format` parameter).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PrintFormat {
    Html,
    Raw,
}

/// A parsed /search request.
#[derive(Debug)]
pub(crate) struct SearchParams {
    pub(crate) format: ResponseFormat,
    pub(crate) target: SearchTarget,
}

/// A query made only of repository atoms lists repositories; any other query searches files.
#[derive(Debug)]
pub(crate) enum SearchTarget {
    Repos(RepoListRequest),
    Files(FileSearchRequest),
}

#[derive(Debug)]
pub(crate) struct RepoListRequest {
    pub(crate) query_text: QueryText,
    pub(crate) q: Q,
    pub(crate) order: RepoOrder,
    pub(crate) limit: RepoLimit,
}

#[derive(Debug)]
pub(crate) struct FileSearchRequest {
    pub(crate) query_text: QueryText,
    pub(crate) q: Q,
    pub(crate) num: MaxResults,
    pub(crate) context_lines: ContextLines,
    pub(crate) debug: DebugScore,
}

/// A parsed /print request.
#[derive(Debug)]
pub(crate) struct PrintRequest {
    pub(crate) file: FileName,
    pub(crate) repo: PrintRepo,
    pub(crate) query_text: QueryText,
    pub(crate) num: MaxResults,
    pub(crate) branch: BranchFilter,
    pub(crate) format: PrintFormat,
}

/// How many repositories the list shows.
#[derive(Debug)]
pub(crate) enum RepoLimit {
    All,
    First(MaxResults),
}

/// The print page's `r` parameter. Without one the page finds no file,
/// because no repository has an empty name.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PrintRepo {
    Named(RepoName),
    Missing,
}

/// The print page's `b` parameter.
#[derive(Debug)]
pub(crate) enum BranchFilter {
    AnyBranch,
    Exactly(BranchName),
}

impl FileSearchRequest {
    /// The options Go's serveSearchErr builds: a 10 s wall time, the requested
    /// context lines, the defaults, then the page size and debug flag.
    pub(crate) fn search_request(&self) -> SearchRequest {
        let mut opts = zoekt_index::SearchOptions {
            max_wall_time: zoekt_index::NanoDuration::from(std::time::Duration::from_secs(10)),
            num_context_lines: self.context_lines,
            ..Default::default()
        };
        opts.set_defaults();
        opts.max_doc_display_count = self.num.into();
        opts.debug_score = self.debug;
        SearchRequest::new(self.q.clone(), opts)
    }
}

impl PrintRequest {
    /// Exactly this file name, in exactly this repository, on exactly this branch when one is given.
    pub(crate) fn query(&self) -> Result<Q, PageError> {
        let file = String::from_utf8_lossy(self.file.as_bytes());
        let file_re = Regexp::parse(
            &format!("^{}$", GoRegex::quote_meta(&file)),
            Flags::default(),
        )?;
        let repo = match &self.repo {
            PrintRepo::Named(name) => name.as_str(),
            PrintRepo::Missing => "",
        };
        let repo_re: GoRegex = format!("^{}$", GoRegex::quote_meta(repo)).parse()?;
        let mut children = vec![
            Q::Regexp(RegexpQuery {
                regexp: file_re,
                case: Case::Sensitive,
                scope: Scope::FileName,
            }),
            Q::Repo(Repo { regex: repo_re }),
        ];
        if let BranchFilter::Exactly(branch) = &self.branch {
            children.push(Q::Branch(Branch {
                pattern: branch.0.clone(),
                matching: BranchMatch::Exact,
            }));
        }
        Ok(Q::And(children))
    }
}

impl From<&str> for ResponseFormat {
    fn from(format: &str) -> ResponseFormat {
        match format {
            "json" => ResponseFormat::Json,
            _ => ResponseFormat::Html,
        }
    }
}

impl From<&str> for PrintFormat {
    fn from(format: &str) -> PrintFormat {
        match format {
            "raw" => PrintFormat::Raw,
            _ => PrintFormat::Html,
        }
    }
}

/// Go: `strconv.Atoi(num)`; anything that fails or is not positive lists every repository.
impl From<&str> for RepoLimit {
    fn from(num: &str) -> RepoLimit {
        match num.parse::<i64>() {
            Ok(num) if num > 0 => RepoLimit::First(MaxResults(num)),
            _ => RepoLimit::All,
        }
    }
}

impl TryFrom<&QueryValues> for SearchParams {
    type Error = PageError;

    fn try_from(values: &QueryValues) -> Result<SearchParams, PageError> {
        // Go strconv.ParseBool; a parse failure means false.
        let debug = match values.get("debug") {
            "1" | "t" | "T" | "TRUE" | "true" | "True" => DebugScore::Record,
            _ => DebugScore::Skip,
        };
        let query_text = values.get("q");
        if query_text.is_empty() {
            return Err(PageError::NoQuery);
        }
        let q: Q = query_text.parse()?;
        let query_text = QueryText::from(query_text);

        let mut repo_only = true;
        q.visit_atoms(&mut |atom| {
            repo_only &= matches!(atom, Atom::Query(Q::Repo(_)));
        });
        let repo_type = matches!(&q, Q::Type(t) if t.kind == ResultType::Repo);

        let target = if repo_only || repo_type {
            SearchTarget::Repos(RepoListRequest {
                query_text,
                q,
                order: values.get("order").parse()?,
                limit: RepoLimit::from(values.get("num")),
            })
        } else {
            let num = MaxResults::from(values.get("num"));
            let context_lines = match values.get("ctx") {
                "" => ContextLines(0),
                text => match text.parse::<i64>() {
                    Ok(lines) if (0..=10).contains(&lines) => ContextLines(lines),
                    _ => return Err(PageError::ContextLines),
                },
            };
            SearchTarget::Files(FileSearchRequest {
                query_text,
                q,
                num,
                context_lines,
                debug,
            })
        };
        Ok(SearchParams {
            format: ResponseFormat::from(values.get("format")),
            target,
        })
    }
}

impl From<&QueryValues> for PrintRequest {
    fn from(values: &QueryValues) -> PrintRequest {
        let branch = match values.get("b") {
            "" => BranchFilter::AnyBranch,
            name => BranchFilter::Exactly(BranchName(name.to_owned())),
        };
        PrintRequest {
            file: FileName::from(values.get("f").as_bytes().to_vec()),
            repo: RepoName::try_from(values.get("r").to_owned())
                .map_or(PrintRepo::Missing, PrintRepo::Named),
            query_text: QueryText::from(values.get("q")),
            num: MaxResults::from(values.get("num")),
            branch,
            format: PrintFormat::from(values.get("format")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zoekt_index::{MatchLimit, NanoDuration, SearchOptions};

    fn params(query: &str) -> Result<SearchParams, PageError> {
        SearchParams::try_from(&QueryValues::from(query))
    }

    fn files(query: &str) -> FileSearchRequest {
        match params(query).unwrap().target {
            SearchTarget::Files(request) => request,
            SearchTarget::Repos(request) => panic!("expected files, got {request:?}"),
        }
    }

    fn repos(query: &str) -> RepoListRequest {
        match params(query).unwrap().target {
            SearchTarget::Repos(request) => request,
            SearchTarget::Files(request) => panic!("expected repos, got {request:?}"),
        }
    }

    #[test]
    fn missing_query_is_rejected() {
        assert!(matches!(params("num=5"), Err(PageError::NoQuery)));
        assert!(matches!(params("q="), Err(PageError::NoQuery)));
    }

    #[test]
    fn unparsable_query_is_rejected() {
        assert!(matches!(params("q=%22abc"), Err(PageError::Parse(_))));
    }

    #[test]
    fn content_query_searches_files_with_defaults() {
        let request = files("q=needle");
        assert_eq!(request.query_text, QueryText::from("needle"));
        assert_eq!(request.num, MaxResults::DEFAULT);
        assert_eq!(request.context_lines, ContextLines(0));
        assert_eq!(request.debug, DebugScore::Skip);
        assert_eq!(
            request.q.to_string(),
            "needle".parse::<Q>().unwrap().to_string()
        );
    }

    #[test]
    fn file_search_reads_num_context_and_debug() {
        let request = files("q=needle&num=7&ctx=10&debug=true");
        assert_eq!(request.num, MaxResults(7));
        assert_eq!(request.context_lines, ContextLines(10));
        assert_eq!(request.debug, DebugScore::Record);
    }

    #[test]
    fn debug_accepts_go_true_spellings_only() {
        for text in ["1", "t", "T", "TRUE", "true", "True"] {
            assert_eq!(
                files(&format!("q=x&debug={text}")).debug,
                DebugScore::Record,
                "{text}"
            );
        }
        for text in ["", "0", "yes", "tRUE", "on"] {
            assert_eq!(
                files(&format!("q=x&debug={text}")).debug,
                DebugScore::Skip,
                "{text}"
            );
        }
    }

    #[test]
    fn context_lines_outside_zero_to_ten_are_rejected() {
        for ctx in ["11", "-1", "x", "1.0"] {
            assert!(
                matches!(
                    params(&format!("q=x&ctx={ctx}")),
                    Err(PageError::ContextLines)
                ),
                "{ctx}"
            );
        }
    }

    #[test]
    fn repo_only_query_lists_repositories() {
        let request = repos("q=r:foo");
        assert_eq!(request.query_text, QueryText::from("r:foo"));
        assert_eq!(request.order, "name".parse().unwrap());
        assert!(matches!(request.limit, RepoLimit::All));
    }

    #[test]
    fn several_repo_atoms_still_list_repositories() {
        repos("q=r:foo+-r:bar");
    }

    #[test]
    fn type_repo_query_lists_repositories() {
        repos("q=type:repo+needle");
    }

    #[test]
    fn repo_atom_with_content_searches_files() {
        files("q=r:foo+needle");
    }

    #[test]
    fn repo_list_reads_order_and_num() {
        let request = repos("q=r:foo&order=revsize&num=3");
        assert_eq!(request.order, "revsize".parse().unwrap());
        assert!(matches!(request.limit, RepoLimit::First(MaxResults(3))));
    }

    #[test]
    fn repo_list_ignores_invalid_context_lines() {
        repos("q=r:foo&ctx=99");
    }

    #[test]
    fn repo_list_with_unknown_order_is_rejected() {
        assert!(matches!(
            params("q=r:foo&order=bogus"),
            Err(PageError::SortKey(_))
        ));
    }

    #[test]
    fn format_json_answers_json_and_anything_else_html() {
        assert_eq!(
            params("q=x&format=json").unwrap().format,
            ResponseFormat::Json
        );
        assert_eq!(
            params("q=x&format=JSON").unwrap().format,
            ResponseFormat::Html
        );
        assert_eq!(params("q=x").unwrap().format, ResponseFormat::Html);
    }

    #[test]
    fn print_format_raw_answers_raw_and_anything_else_html() {
        assert_eq!(PrintFormat::from("raw"), PrintFormat::Raw);
        assert_eq!(PrintFormat::from("Raw"), PrintFormat::Html);
        assert_eq!(PrintFormat::from(""), PrintFormat::Html);
    }

    #[test]
    fn repo_limit_lists_all_unless_num_is_positive() {
        assert!(matches!(
            RepoLimit::from("4"),
            RepoLimit::First(MaxResults(4))
        ));
        for num in ["", "0", "-1", "four"] {
            assert!(matches!(RepoLimit::from(num), RepoLimit::All), "{num}");
        }
    }

    #[test]
    fn file_search_runs_with_ten_second_wall_time_and_page_size() {
        let request = files("q=needle&num=7&ctx=2&debug=1");
        let expected = SearchOptions {
            max_wall_time: NanoDuration(10_000_000_000),
            num_context_lines: ContextLines(2),
            shard_max_match_count: MatchLimit(100_000),
            total_max_match_count: MatchLimit(1_000_000),
            max_doc_display_count: zoekt_index::DocLimit(7),
            debug_score: DebugScore::Record,
            ..Default::default()
        };
        assert_eq!(
            format!("{:?}", request.search_request()),
            format!("{:?}", SearchRequest::new(request.q.clone(), expected))
        );
    }

    #[test]
    fn print_request_reads_its_parameters() {
        let request = PrintRequest::from(&QueryValues::from(
            "f=dir%2Fa.go&r=github.com%2Fx&q=needle&num=9&b=main&format=raw",
        ));
        assert_eq!(request.file.as_bytes(), b"dir/a.go");
        assert_eq!(
            request.repo,
            PrintRepo::Named(RepoName::try_from("github.com/x".to_owned()).unwrap())
        );
        assert_eq!(request.query_text, QueryText::from("needle"));
        assert_eq!(request.num, MaxResults(9));
        assert!(
            matches!(&request.branch, BranchFilter::Exactly(BranchName(name)) if name == "main")
        );
        assert_eq!(request.format, PrintFormat::Raw);
    }

    #[test]
    fn print_request_without_branch_matches_any_branch() {
        let request = PrintRequest::from(&QueryValues::from("f=a&r=b"));
        assert!(matches!(request.branch, BranchFilter::AnyBranch));
        assert_eq!(request.num, MaxResults::DEFAULT);
        assert_eq!(request.format, PrintFormat::Html);
    }

    #[test]
    fn print_query_matches_exactly_the_file_and_repository() {
        let request = PrintRequest::from(&QueryValues::from("f=a.go&r=github.com%2Fx"));
        assert_eq!(
            request.query().unwrap().to_string(),
            r#"(and case_file_regex:"(?:(?m:^)(?:a\\.go)(?m:$))" repo:^github\.com/x$)"#
        );
    }

    #[test]
    fn print_query_escapes_regex_metacharacters_and_pins_the_branch() {
        let request = PrintRequest::from(&QueryValues::from("f=a%2B%2B%28x%29.c&r=r.x&b=dev"));
        assert_eq!(
            request.query().unwrap().to_string(),
            r#"(and case_file_regex:"(?:(?m:^)(?:a\\+\\+\\(x\\)\\.c)(?m:$))" repo:^r\.x$ branch="dev")"#
        );
    }
}
