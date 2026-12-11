//! Which ctags binary to run, and the check that it is universal-ctags with
//! interactive mode (Go ctags.NewParserBinMap / checkBinary).

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The ctags executable to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtagsCommand(PathBuf);

/// Whether a ctags binary was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CtagsLocation {
    Found(CtagsCommand),
    NotFound,
}

/// A ctags binary that was checked to be universal-ctags built with
/// +interactive.
#[derive(Debug, Clone)]
pub(crate) struct UniversalCtags(CtagsCommand);

/// Why the configured ctags binary cannot be used.
#[derive(Debug, thiserror::Error)]
pub enum CtagsBinaryError {
    #[error("ctags binary not found for universal parser type")]
    NotFound,
    #[error("check whether {bin} is universal-ctags (--help output: {output:?})")]
    HelpFailed {
        bin: CtagsCommand,
        source: std::io::Error,
        output: String,
    },
    #[error("{bin} is not universal-ctags or lacks the +interactive feature")]
    NotInteractive { bin: CtagsCommand },
}

impl CtagsCommand {
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

impl From<PathBuf> for CtagsCommand {
    fn from(path: PathBuf) -> CtagsCommand {
        CtagsCommand(path)
    }
}

impl fmt::Display for CtagsCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.display())
    }
}

impl UniversalCtags {
    /// Runs `<bin> --help` and requires "+interactive" in its combined output,
    /// as Go's checkBinary does for the universal parser type.
    pub(crate) fn probe(location: &CtagsLocation) -> Result<UniversalCtags, CtagsBinaryError> {
        let CtagsLocation::Found(bin) = location else {
            return Err(CtagsBinaryError::NotFound);
        };
        let Output {
            status,
            stdout,
            stderr,
        } = Command::new(bin.as_path())
            .arg("--help")
            .output()
            .map_err(|source| CtagsBinaryError::HelpFailed {
                bin: bin.clone(),
                source,
                output: String::new(),
            })?;
        let mut combined = stdout;
        combined.extend_from_slice(&stderr);
        if !status.success() {
            return Err(CtagsBinaryError::HelpFailed {
                bin: bin.clone(),
                source: io::Error::other(status.to_string()),
                output: String::from_utf8_lossy(&combined).into_owned(),
            });
        }
        if memchr::memmem::find(&combined, b"+interactive").is_none() {
            return Err(CtagsBinaryError::NotInteractive { bin: bin.clone() });
        }
        Ok(UniversalCtags(bin.clone()))
    }

    pub(crate) fn command(&self) -> &CtagsCommand {
        &self.0
    }
}
