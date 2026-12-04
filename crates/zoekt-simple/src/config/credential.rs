//! Mirror credentials as written in the config: literal values, `${ENV}`
//! references and `file://` paths (Go resolveCredential /
//! writeCredentialFile).

use std::io::Write;
use std::path::{Path, PathBuf};

use super::env::EnvTemplate;
use crate::secret::Secret;

/// A credential as written in the config (may be empty).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CredentialRef(String);

/// A temporary file holding a resolved credential; removed on drop.
#[derive(Debug)]
pub(crate) struct CredentialFile(tempfile::TempPath);

#[derive(Debug)]
pub(crate) enum ResolvedCredential {
    Secret(Secret),
    Empty,
}

#[derive(Debug)]
pub(crate) enum TempCredential {
    File(CredentialFile),
    Empty,
}

#[derive(Debug, thiserror::Error)]
pub enum CredentialError {
    #[error("read credential file {}", path.display())]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("create temporary credential file")]
    CreateTemp(#[source] std::io::Error),
    #[error("write temporary credential file")]
    WriteTemp(#[source] std::io::Error),
}

impl CredentialRef {
    /// Go resolveCredential: expands environment references, then reads a
    /// `file://` path (trimming whitespace). An empty result is `Empty`.
    pub(crate) fn resolve(&self) -> Result<ResolvedCredential, CredentialError> {
        if self.0.is_empty() {
            return Ok(ResolvedCredential::Empty);
        }
        let expanded = EnvTemplate::from(self.0.as_str()).expand();
        let value = match expanded.strip_prefix("file://") {
            Some(path) => {
                let data = std::fs::read(path).map_err(|source| CredentialError::Read {
                    path: PathBuf::from(path),
                    source,
                })?;
                String::from_utf8_lossy(&data).trim().to_owned()
            }
            None => expanded,
        };
        if value.is_empty() {
            Ok(ResolvedCredential::Empty)
        } else {
            Ok(ResolvedCredential::Secret(Secret::from(value)))
        }
    }

    /// Go writeCredentialFile: resolves the credential and writes it to a
    /// fresh `zoekt-cred-*` file in the temporary directory.
    pub(crate) fn write_temp(&self) -> Result<TempCredential, CredentialError> {
        let secret = match self.resolve()? {
            ResolvedCredential::Secret(secret) => secret,
            ResolvedCredential::Empty => return Ok(TempCredential::Empty),
        };
        let mut file = tempfile::Builder::new()
            .prefix("zoekt-cred-")
            .tempfile()
            .map_err(CredentialError::CreateTemp)?;
        // On a write error the NamedTempFile is dropped, which removes it.
        file.write_all(secret.expose().as_bytes())
            .map_err(CredentialError::WriteTemp)?;
        Ok(TempCredential::File(CredentialFile(file.into_temp_path())))
    }
}

impl CredentialFile {
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl From<String> for CredentialRef {
    fn from(value: String) -> CredentialRef {
        CredentialRef(value)
    }
}
