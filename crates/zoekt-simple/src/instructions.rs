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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_text_wins_over_the_file() {
        let resolved =
            McpInstructions::resolve("use r:core", Path::new("/nonexistent/instructions.md"))
                .unwrap();
        assert_eq!(
            resolved,
            McpInstructions::Extended(ExtraInstructions("use r:core".to_owned()))
        );
    }

    #[test]
    fn no_text_and_no_file_is_the_base_text() {
        assert_eq!(
            McpInstructions::resolve("", Path::new("")).unwrap(),
            McpInstructions::Base
        );
    }

    #[test]
    fn reads_extra_instructions_from_the_file() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("extra.md");
        std::fs::write(&path, "Prefer lang:go\n").unwrap();
        let resolved = McpInstructions::resolve("", &path).unwrap();
        let McpInstructions::Extended(extra) = resolved else {
            panic!("expected extended instructions, got {resolved:?}");
        };
        assert_eq!(extra.as_str(), "Prefer lang:go\n");
    }

    #[test]
    fn an_empty_file_is_the_base_text() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("empty.md");
        std::fs::write(&path, "").unwrap();
        assert_eq!(
            McpInstructions::resolve("", &path).unwrap(),
            McpInstructions::Base
        );
    }

    #[test]
    fn invalid_utf8_in_the_file_is_replaced() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("bin.md");
        std::fs::write(&path, b"a\xffb").unwrap();
        assert_eq!(
            McpInstructions::resolve("", &path).unwrap(),
            McpInstructions::Extended(ExtraInstructions("a\u{FFFD}b".to_owned()))
        );
    }

    #[test]
    fn an_unreadable_file_names_its_path() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("missing.md");
        let err = McpInstructions::resolve("", &path).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("read instructions file {}", path.display())
        );
        assert_eq!(err.source.kind(), std::io::ErrorKind::NotFound);
    }
}
