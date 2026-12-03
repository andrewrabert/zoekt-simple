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
