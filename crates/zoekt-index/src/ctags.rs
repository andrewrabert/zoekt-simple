//! Symbol extraction with universal-ctags: Go internal/ctags, the go-ctags
//! interactive protocol and index/ctags.go.

pub(crate) mod command;
pub(crate) mod kind;
pub(crate) mod monitor;
pub(crate) mod parser;
pub(crate) mod process;
pub(crate) mod protocol;
pub(crate) mod sections;
pub(crate) mod symbolize;
pub(crate) mod tag;

use crate::ctags::command::CtagsCommand;
use crate::file_match::FileName;

/// A failure talking to a universal-ctags process.
#[derive(Debug, thiserror::Error)]
pub enum CtagsError {
    #[error(transparent)]
    Spawn(std::io::Error),
    #[error("failed to start {bin}: {message}")]
    StartFailed { bin: CtagsCommand, message: String },
    #[error(transparent)]
    Read(std::io::Error),
    #[error(transparent)]
    Write(std::io::Error),
    #[error("decode ctags reply {line:?}")]
    Unmarshal {
        line: String,
        source: serde_json::Error,
    },
    #[error("fatal ctags error for {name}: {message}")]
    Fatal { name: FileName, message: String },
    #[error("unexpected ctags response {reply_type:?} for {name}")]
    Unexpected { reply_type: String, name: FileName },
    #[error("ctags timed out after 1 minute parsing {name}")]
    Timeout { name: FileName },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displays_per_file_failures_with_the_file_name() {
        let name = FileName::from(b"src/\xFFmain.c".to_vec());
        assert_eq!(
            CtagsError::Fatal {
                name: name.clone(),
                message: "oops".to_owned()
            }
            .to_string(),
            "fatal ctags error for src/\u{FFFD}main.c: oops"
        );
        assert_eq!(
            CtagsError::Unexpected {
                reply_type: "program".to_owned(),
                name: name.clone()
            }
            .to_string(),
            "unexpected ctags response \"program\" for src/\u{FFFD}main.c"
        );
        assert_eq!(
            CtagsError::Timeout { name }.to_string(),
            "ctags timed out after 1 minute parsing src/\u{FFFD}main.c"
        );
    }

    #[test]
    fn displays_undecodable_reply_line() {
        let source = serde_json::from_str::<serde_json::Value>("{").expect_err("invalid json");
        let error = CtagsError::Unmarshal {
            line: "{".to_owned(),
            source,
        };
        assert_eq!(error.to_string(), "decode ctags reply \"{\"");
    }
}
