//! Credential values that must not show up in logs or debug output.

use std::fmt;
use std::path::{Path, PathBuf};

/// A credential value (token, password). Its Debug output is redacted.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Secret(String);

/// A file holding a credential, passed to a mirror subcommand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SecretFile {
    Path(PathBuf),
    Unset,
}

/// How a code host API client authenticates.
#[derive(Debug, Clone)]
pub(crate) enum ApiAuth {
    Token(Secret),
    Anonymous,
}

impl Secret {
    /// Reads a credential file and trims surrounding whitespace, as Go's
    /// `strings.TrimSpace(string(os.ReadFile(path)))`.
    pub(crate) fn read_trimmed(path: &Path) -> std::io::Result<Secret> {
        let content = std::fs::read(path)?;
        Ok(Secret(String::from_utf8_lossy(&content).trim().to_owned()))
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl From<String> for Secret {
    fn from(value: String) -> Secret {
        Secret(value)
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_redacts_the_credential() {
        let secret = Secret::from("hunter2".to_owned());
        assert_eq!(format!("{secret:?}"), "Secret(***)");
        assert_eq!(
            format!("{:?}", ApiAuth::Token(secret)),
            "Token(Secret(***))"
        );
    }

    #[test]
    fn exposes_the_wrapped_value() {
        assert_eq!(Secret::from("tok".to_owned()).expose(), "tok");
    }

    #[test]
    fn reads_a_credential_file_with_surrounding_whitespace_trimmed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("token");
        std::fs::write(&path, " \n\tghp_abc def\r\n\n").expect("write");
        let secret = Secret::read_trimmed(&path).expect("read");
        assert_eq!(secret.expose(), "ghp_abc def");
    }

    #[test]
    fn reads_invalid_utf8_lossily() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("token");
        std::fs::write(&path, b"a\xffb\n").expect("write");
        let secret = Secret::read_trimmed(&path).expect("read");
        assert_eq!(secret.expose(), "a\u{fffd}b");
    }

    #[test]
    fn missing_credential_file_is_not_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        let error = Secret::read_trimmed(&dir.path().join("absent")).expect_err("missing");
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    }
}
