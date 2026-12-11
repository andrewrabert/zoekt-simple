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

#[cfg(test)]
mod tests {
    use super::*;

    /// Cargo sets this for the test binary; tests only read the environment.
    const SET_VAR: &str = "CARGO_MANIFEST_DIR";
    const SET_VALUE: &str = env!("CARGO_MANIFEST_DIR");
    const UNSET_VAR: &str = "ZOEKT_SIMPLE_TEST_VARIABLE_THAT_IS_NEVER_SET";

    fn expand(text: &str) -> String {
        EnvTemplate::from(text).expand()
    }

    #[test]
    fn text_without_references_is_unchanged() {
        assert_eq!(expand(""), "");
        assert_eq!(expand("listen: :6070 $HOME {x}"), "listen: :6070 $HOME {x}");
    }

    #[test]
    fn substitutes_a_set_variable() {
        assert_eq!(
            expand(&format!("dir: ${{{SET_VAR}}}/data")),
            format!("dir: {SET_VALUE}/data")
        );
    }

    #[test]
    fn unset_variable_without_fallback_becomes_empty() {
        assert_eq!(expand(&format!("a${{{UNSET_VAR}}}b")), "ab");
    }

    #[test]
    fn unset_variable_uses_the_fallback() {
        assert_eq!(
            expand(&format!("${{{UNSET_VAR}:-/var/lib/zoekt}}")),
            "/var/lib/zoekt"
        );
        assert_eq!(expand(&format!("[${{{UNSET_VAR}:-}}]")), "[]");
    }

    #[test]
    fn set_variable_ignores_the_fallback() {
        assert_eq!(expand(&format!("${{{SET_VAR}:-other}}")), SET_VALUE);
    }

    #[test]
    fn fallback_keeps_everything_after_the_first_separator() {
        assert_eq!(expand(&format!("${{{UNSET_VAR}:-a:-b}}")), "a:-b");
    }

    #[test]
    fn expands_every_reference() {
        assert_eq!(
            expand(&format!(
                "${{{UNSET_VAR}:-x}}-${{{SET_VAR}}}-${{{UNSET_VAR}:-y}}"
            )),
            format!("x-{SET_VALUE}-y")
        );
    }

    #[test]
    fn empty_braces_are_left_alone() {
        assert_eq!(expand("a${}b"), "a${}b");
        assert_eq!(expand(&format!("${{}}${{{UNSET_VAR}:-z}}")), "${}z");
    }

    #[test]
    fn unterminated_reference_is_left_alone() {
        assert_eq!(expand("token: ${GITHUB_TOKEN"), "token: ${GITHUB_TOKEN");
    }

    #[test]
    fn nested_reference_ends_at_the_first_closing_brace() {
        assert_eq!(
            expand(&format!("${{{UNSET_VAR}:-${{{SET_VAR}}}}}")),
            "${CARGO_MANIFEST_DIR}"
        );
    }
}
