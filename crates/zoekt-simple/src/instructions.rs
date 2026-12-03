use std::path::{Path, PathBuf};

/// Text appended to the base MCP instructions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExtraInstructions(String);

/// The MCP instructions of one index: the base text alone, or the base text
/// followed by configured extra instructions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum McpInstructions {
    Base,
    Extended(ExtraInstructions),
}

#[derive(Debug, thiserror::Error)]
#[error("read instructions file {}", .path.display())]
pub struct InstructionsError {
    path: PathBuf,
    source: std::io::Error,
}

impl ExtraInstructions {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl McpInstructions {
    /// Go resolveInstructions: inline text wins, otherwise the file's
    /// contents, otherwise nothing. Empty text counts as nothing.
    pub(crate) fn resolve(text: &str, file: &Path) -> Result<McpInstructions, InstructionsError> {
        if !text.is_empty() {
            return Ok(McpInstructions::Extended(ExtraInstructions(
                text.to_owned(),
            )));
        }
        if file.as_os_str().is_empty() {
            return Ok(McpInstructions::Base);
        }
        let data = std::fs::read(file).map_err(|source| InstructionsError {
            path: file.to_path_buf(),
            source,
        })?;
        if data.is_empty() {
            return Ok(McpInstructions::Base);
        }
        Ok(McpInstructions::Extended(ExtraInstructions(
            String::from_utf8_lossy(&data).into_owned(),
        )))
    }
}
