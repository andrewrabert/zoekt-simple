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

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(credential: &str) -> ResolvedCredential {
        CredentialRef::from(credential.to_owned())
            .resolve()
            .expect("resolves")
    }

    fn secret(resolved: ResolvedCredential) -> String {
        match resolved {
            ResolvedCredential::Secret(secret) => secret.expose().to_owned(),
            ResolvedCredential::Empty => panic!("expected a secret"),
        }
    }

    #[test]
    fn empty_credential_resolves_to_empty() {
        assert!(matches!(
            CredentialRef::default().resolve(),
            Ok(ResolvedCredential::Empty)
        ));
    }

    #[test]
    fn literal_credential_is_used_verbatim() {
        assert_eq!(secret(resolved(" ghp_literal ")), " ghp_literal ");
    }

    #[test]
    fn environment_reference_is_expanded() {
        assert_eq!(
            secret(resolved("${CARGO_MANIFEST_DIR}")),
            env!("CARGO_MANIFEST_DIR")
        );
        assert_eq!(
            secret(resolved(
                "${ZOEKT_SIMPLE_TEST_VARIABLE_THAT_IS_NEVER_SET:-fallback}"
            )),
            "fallback"
        );
    }

    #[test]
    fn reference_to_unset_variable_is_empty() {
        assert!(matches!(
            resolved("${ZOEKT_SIMPLE_TEST_VARIABLE_THAT_IS_NEVER_SET}"),
            ResolvedCredential::Empty
        ));
    }

    #[test]
    fn file_url_reads_and_trims_the_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("token");
        std::fs::write(&path, "\n  s3cret\n").expect("write");
        assert_eq!(
            secret(resolved(&format!("file://{}", path.display()))),
            "s3cret"
        );
    }

    #[test]
    fn file_url_of_blank_file_is_empty() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("token");
        std::fs::write(&path, " \n\t").expect("write");
        assert!(matches!(
            resolved(&format!("file://{}", path.display())),
            ResolvedCredential::Empty
        ));
    }

    #[test]
    fn file_url_of_missing_file_is_a_read_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("absent");
        let error = CredentialRef::from(format!("file://{}", path.display()))
            .resolve()
            .expect_err("missing file");
        match error {
            CredentialError::Read { path: got, source } => {
                assert_eq!(got, path);
                assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
            }
            other => panic!("unexpected error {other:?}"),
        }
    }

    #[test]
    fn file_url_path_comes_from_the_expanded_text() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("token");
        std::fs::write(&path, "from-file").expect("write");
        let credential = format!(
            "file://${{ZOEKT_SIMPLE_TEST_VARIABLE_THAT_IS_NEVER_SET:-{}}}",
            path.display()
        );
        assert_eq!(secret(resolved(&credential)), "from-file");
    }

    #[test]
    fn write_temp_of_empty_credential_writes_nothing() {
        assert!(matches!(
            CredentialRef::default().write_temp(),
            Ok(TempCredential::Empty)
        ));
    }

    #[test]
    fn write_temp_holds_the_resolved_secret_until_dropped() {
        let temp = CredentialRef::from("abc123".to_owned())
            .write_temp()
            .expect("writes");
        let TempCredential::File(file) = temp else {
            panic!("expected a file");
        };
        let path = file.path().to_owned();
        assert!(
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("zoekt-cred-")),
            "{}",
            path.display()
        );
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "abc123");
        drop(file);
        assert!(!path.exists());
    }

    #[test]
    fn write_temp_propagates_resolution_errors() {
        let error = CredentialRef::from("file:///nonexistent/zoekt-simple/token".to_owned())
            .write_temp()
            .expect_err("missing file");
        assert!(matches!(error, CredentialError::Read { .. }), "{error:?}");
    }
}
