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
    pub(crate) repo: RepoName,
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
        let repo_re: GoRegex = format!("^{}$", GoRegex::quote_meta(&self.repo.0)).parse()?;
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
            repo: RepoName(values.get("r").to_owned()),
            query_text: QueryText::from(values.get("q")),
            num: MaxResults::from(values.get("num")),
            branch,
            format: PrintFormat::from(values.get("format")),
        }
    }
}
