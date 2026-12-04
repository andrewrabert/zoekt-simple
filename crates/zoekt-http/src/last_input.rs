use std::fmt;

/// The query text exactly as the user typed it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct QueryText(pub(crate) String);

/// The number of results a page shows (Go's `num` parameter).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MaxResults(pub(crate) i64);

/// The state of the search form, carried from one page to the next (Go LastInput).
#[derive(Clone, Debug, Default)]
pub(crate) struct LastInput {
    pub(crate) query: QueryText,
    pub(crate) num: MaxResults,
    pub(crate) ctx: zoekt_index::ContextLines,
    pub(crate) auto_focus: AutoFocus,
    pub(crate) debug: zoekt_index::DebugScore,
}

/// Whether the page focuses the search box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AutoFocus {
    Focused,
    #[default]
    Unfocused,
}

impl MaxResults {
    /// Go's defaultNumResults.
    pub(crate) const DEFAULT: MaxResults = MaxResults(50);

    /// The count the "show more" link asks for (Go Funcmap More).
    pub(crate) fn more(self) -> MaxResults {
        MaxResults(self.0.wrapping_mul(3))
    }
}

impl From<&str> for QueryText {
    fn from(text: &str) -> QueryText {
        QueryText(text.to_owned())
    }
}

/// Go: `strconv.Atoi(num)`, falling back to the default when it fails or is not positive.
impl From<&str> for MaxResults {
    fn from(text: &str) -> MaxResults {
        match text.parse::<i64>() {
            Ok(num) if num > 0 => MaxResults(num),
            _ => MaxResults::DEFAULT,
        }
    }
}

impl From<MaxResults> for zoekt_index::DocLimit {
    fn from(num: MaxResults) -> zoekt_index::DocLimit {
        zoekt_index::DocLimit(num.0)
    }
}

impl fmt::Display for MaxResults {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
