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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positive_num_is_kept() {
        assert_eq!(MaxResults::from("25"), MaxResults(25));
        assert_eq!(MaxResults::from("+7"), MaxResults(7));
    }

    #[test]
    fn missing_or_invalid_num_falls_back_to_fifty() {
        for text in ["", "0", "-3", "abc", " 5", "1.5", "99999999999999999999"] {
            assert_eq!(MaxResults::from(text), MaxResults::DEFAULT, "{text:?}");
        }
        assert_eq!(MaxResults::DEFAULT, MaxResults(50));
    }

    #[test]
    fn more_asks_for_three_times_as_many() {
        assert_eq!(MaxResults(50).more(), MaxResults(150));
        assert_eq!(MaxResults(0).more(), MaxResults(0));
    }

    #[test]
    fn more_wraps_like_go_int_overflow() {
        assert_eq!(MaxResults(i64::MAX).more(), MaxResults(i64::MAX - 2));
    }

    #[test]
    fn displays_as_its_number() {
        assert_eq!(MaxResults(42).to_string(), "42");
    }

    #[test]
    fn converts_into_a_doc_limit() {
        assert_eq!(
            zoekt_index::DocLimit::from(MaxResults(12)),
            zoekt_index::DocLimit(12)
        );
    }

    #[test]
    fn query_text_is_kept_verbatim() {
        assert_eq!(QueryText::from(" a  b "), QueryText(" a  b ".to_owned()));
    }

    #[test]
    fn default_form_state_is_empty_and_unfocused() {
        let last = LastInput::default();
        assert_eq!(last.query, QueryText::default());
        assert_eq!(last.num, MaxResults(0));
        assert_eq!(last.ctx, zoekt_index::ContextLines(0));
        assert_eq!(last.auto_focus, AutoFocus::Unfocused);
        assert_eq!(last.debug, zoekt_index::DebugScore::Skip);
    }
}
