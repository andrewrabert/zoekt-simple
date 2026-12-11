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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pairs_in_order_and_gets_first_value() {
        let values = QueryValues::from("b=2&a=1&a=0&c&d=x+y%20z&h=");
        assert_eq!(values.get("a"), "1");
        assert_eq!(values.get("b"), "2");
        assert_eq!(values.get("c"), "");
        assert_eq!(values.get("d"), "x y z");
        assert_eq!(values.get("missing"), "");
    }

    #[test]
    fn skips_malformed_empty_and_semicolon_pairs() {
        let values = QueryValues::from("e=%zz&f;g=1&&ok=1");
        assert_eq!(values, QueryValues(vec![("ok".to_owned(), "1".to_owned())]));
    }

    #[test]
    fn encodes_sorted_by_key_keeping_value_order() {
        let values = QueryValues::from("b=2&a=1&a=0&c&d=x+y%20z&h=");
        assert_eq!(values.to_string(), "a=1&a=0&b=2&c=&d=x+y+z&h=");
    }

    #[test]
    fn encodes_reserved_characters_as_query_components() {
        let values: QueryValues = [("k&=".to_owned(), "a b+c/".to_owned())]
            .into_iter()
            .collect();
        assert_eq!(values.to_string(), "k%26%3D=a+b%2Bc%2F");
    }

    #[test]
    fn empty_query_has_no_values() {
        assert_eq!(QueryValues::from(""), QueryValues::default());
        assert_eq!(QueryValues::default().to_string(), "");
    }

    #[test]
    fn too_many_parameters_yields_none() {
        let at_limit = vec!["a=1"; 10_000].join("&");
        assert_eq!(QueryValues::from(at_limit.as_str()).get("a"), "1");
        let over_limit = vec!["a=1"; 10_001].join("&");
        assert_eq!(
            QueryValues::from(over_limit.as_str()),
            QueryValues::default()
        );
    }
}
