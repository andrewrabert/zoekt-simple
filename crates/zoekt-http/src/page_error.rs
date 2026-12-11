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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error_chain::ErrorChain;
    use zoekt_index::FileName;

    fn names(names: &[&str]) -> AmbiguousFiles {
        AmbiguousFiles(
            names
                .iter()
                .map(|name| FileName::from(name.as_bytes().to_vec()))
                .collect(),
        )
    }

    #[test]
    fn no_ambiguous_files_render_as_empty_brackets() {
        assert_eq!(names(&[]).to_string(), "[]");
    }

    #[test]
    fn ambiguous_files_render_space_separated_in_brackets() {
        assert_eq!(names(&["a.go"]).to_string(), "[a.go]");
        assert_eq!(
            names(&["a.go", "b/c.go", "d"]).to_string(),
            "[a.go b/c.go d]"
        );
    }

    #[test]
    fn ambiguous_result_names_the_matching_files() {
        let err = PageError::Ambiguous(names(&["x", "y"]));
        assert_eq!(err.to_string(), "ambiguous result: [x y]");
    }

    #[test]
    fn fixed_messages_match_go() {
        assert_eq!(PageError::NoQuery.to_string(), "no query found");
        assert_eq!(
            PageError::ContextLines.to_string(),
            "number of context lines must be between 0 and 10"
        );
    }

    #[test]
    fn wrapped_errors_show_their_own_message() {
        let parse = "\"abc".parse::<zoekt_query::Q>().unwrap_err();
        let err = PageError::from(parse);
        assert_eq!(ErrorChain(&err).to_string(), "unterminated quoted string");

        let sort = "bogus".parse::<crate::repo_order::RepoOrder>().unwrap_err();
        assert_eq!(
            PageError::from(sort).to_string(),
            "unknown sort key \"bogus\", allowed [rev]name, [rev]time or [rev]size"
        );

        let search = PageError::from(zoekt_index::SearchError::Overloaded);
        assert_eq!(
            search.to_string(),
            "search rejected because the server is overloaded"
        );
    }
}
