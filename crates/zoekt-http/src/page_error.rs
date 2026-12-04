use std::fmt;

use crate::repo_order::UnknownSortKey;

/// Why an HTML page could not be produced; shown as a 418 plain-text reply.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PageError {
    #[error("no query found")]
    NoQuery,
    #[error(transparent)]
    Parse(#[from] zoekt_query::ParseError),
    #[error("number of context lines must be between 0 and 10")]
    ContextLines,
    #[error(transparent)]
    SortKey(#[from] UnknownSortKey),
    #[error(transparent)]
    Search(#[from] zoekt_index::SearchError),
    #[error(transparent)]
    Regexp(#[from] zoekt_query::SyntaxError),
    #[error("ambiguous result: {0}")]
    Ambiguous(AmbiguousFiles),
    #[error(transparent)]
    CommitUrl(#[from] zoekt_index::TemplateExecError),
}

/// The files a print request matched when it needed exactly one.
#[derive(Debug)]
pub(crate) struct AmbiguousFiles(pub(crate) Vec<zoekt_index::FileName>);

/// Go's `%v` of a string slice: `[a b c]`.
impl fmt::Display for AmbiguousFiles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[")?;
        for (i, name) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(" ")?;
            }
            write!(f, "{name}")?;
        }
        f.write_str("]")
    }
}
