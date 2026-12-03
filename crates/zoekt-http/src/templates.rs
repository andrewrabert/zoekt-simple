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
