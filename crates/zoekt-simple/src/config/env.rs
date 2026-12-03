//! Go expandEnv: `${VAR}` and `${VAR:-fallback}` substitution.

use std::env;

/// Text in which `${...}` references are replaced by environment values.
pub(crate) struct EnvTemplate<'a>(&'a str);

impl EnvTemplate<'_> {
    /// Replaces every match of `\$\{([^}]+)\}` (leftmost, non-overlapping):
    /// `${NAME:-fallback}` gives NAME's value when NAME is set (even to the
    /// empty string), else the fallback; `${NAME}` gives NAME's value or "".
    pub(crate) fn expand(&self) -> String {
        let text = self.0;
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find("${") {
            let after = &rest[start + 2..];
            match after.find('}') {
                Some(end) if end > 0 => {
                    out.push_str(&rest[..start]);
                    let inner = &after[..end];
                    match inner.split_once(":-") {
                        Some((name, fallback)) => match env::var_os(name) {
                            Some(value) => out.push_str(&value.to_string_lossy()),
                            None => out.push_str(fallback),
                        },
                        None => {
                            if let Some(value) = env::var_os(inner) {
                                out.push_str(&value.to_string_lossy());
                            }
                        }
                    }
                    rest = &after[end + 1..];
                }
                Some(_) => {
                    // "${}" does not match; resume after the "$".
                    out.push_str(&rest[..start + 1]);
                    rest = &rest[start + 1..];
                }
                None => break,
            }
        }
        out.push_str(rest);
        out
    }
}

impl<'a> From<&'a str> for EnvTemplate<'a> {
    fn from(text: &'a str) -> EnvTemplate<'a> {
        EnvTemplate(text)
    }
}
