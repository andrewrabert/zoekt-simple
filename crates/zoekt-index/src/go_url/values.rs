//! Go's `url.Values`: `ParseQuery`, `Get` and `Encode`.

use std::fmt;

use super::Encoding;

/// Query parameters in the order they appeared (Go `url.Values`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueryValues(Vec<(String, String)>);

impl QueryValues {
    /// Go's limit on the number of parameters (GODEBUG urlmaxqueryparams).
    const MAX_PARAMS: usize = 10_000;

    /// Go `Values.Get`: the first value for `key`, or "".
    pub fn get(&self, key: &str) -> &str {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map_or("", |(_, value)| value.as_str())
    }
}

impl From<&str> for QueryValues {
    /// Go `url.ParseQuery` with errors discarded, as `URL.Query` does:
    /// malformed pairs are skipped, and over 10000 parameters yields none.
    fn from(query: &str) -> QueryValues {
        let mut values = Vec::new();
        if query.matches('&').count() + 1 > QueryValues::MAX_PARAMS {
            return QueryValues(values);
        }
        for pair in query.split('&') {
            if pair.contains(';') || pair.is_empty() {
                continue;
            }
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let (Ok(key), Ok(value)) = (
                Encoding::QueryComponent.unescape(key),
                Encoding::QueryComponent.unescape(value),
            ) else {
                continue;
            };
            values.push((key, value));
        }
        QueryValues(values)
    }
}

impl FromIterator<(String, String)> for QueryValues {
    fn from_iter<I: IntoIterator<Item = (String, String)>>(iter: I) -> QueryValues {
        QueryValues(iter.into_iter().collect())
    }
}

impl fmt::Display for QueryValues {
    /// Go `Values.Encode`: "key=value" pairs sorted by key, each key's values
    /// in their original order.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut pairs: Vec<&(String, String)> = self.0.iter().collect();
        // Stable, so each key's values keep their order.
        pairs.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        for (i, (key, value)) in pairs.into_iter().enumerate() {
            if i > 0 {
                f.write_str("&")?;
            }
            write!(
                f,
                "{}={}",
                Encoding::QueryComponent.escape(key),
                Encoding::QueryComponent.escape(value)
            )?;
        }
        Ok(())
    }
}
