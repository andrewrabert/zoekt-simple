//! Lazily started ctags with a per-file timeout (Go internal/ctags
//! CTagsParser).

use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::ctags::CtagsError;
use crate::ctags::command::UniversalCtags;
use crate::ctags::process::CtagsProcess;
use crate::ctags::tag::Tag;
use crate::file_match::FileName;

/// How long one file may take. It is only hit when ctags hangs.
const PARSE_TIMEOUT: Duration = Duration::from_secs(60);

/// Starts ctags on first use and restarts it after a timeout. Only safe for
/// single-threaded use.
#[derive(Debug)]
pub(crate) struct CtagsParser {
    binary: UniversalCtags,
    state: ParserState,
    /// Parses that timed out: their process was killed, and they are joined
    /// on drop so that ctags is gone and its temporary files removed.
    closing: Vec<JoinHandle<()>>,
}

#[derive(Debug)]
enum ParserState {
    NotStarted,
    Ready(CtagsProcess),
}

impl CtagsParser {
    pub(crate) fn new(binary: UniversalCtags) -> CtagsParser {
        CtagsParser {
            binary,
            state: ParserState::NotStarted,
            closing: Vec::new(),
        }
    }

    /// Parses one file. After a timeout the process cannot be reused: it is
    /// killed and the next file starts a fresh one.
    pub(crate) fn parse(
        &mut self,
        name: &FileName,
        content: &[u8],
    ) -> Result<Vec<Tag>, CtagsError> {
        let mut process = match std::mem::replace(&mut self.state, ParserState::NotStarted) {
            ParserState::Ready(process) => process,
            ParserState::NotStarted => CtagsProcess::start(&self.binary)?,
        };
        let killer = process.killer();
        let (sender, receiver) = mpsc::channel();
        let file_name = name.clone();
        let file_content = content.to_vec();
        let worker = thread::spawn(move || {
            let result = process.parse(&file_name, &file_content);
            // The parser stops listening after a timeout; the process is then
            // dropped here, which kills it and removes its temporary files.
            let _ = sender.send((process, result));
        });
        match receiver.recv_timeout(PARSE_TIMEOUT) {
            Ok((process, result)) => {
                let _ = worker.join();
                self.state = ParserState::Ready(process);
                result
            }
            Err(RecvTimeoutError::Timeout) => {
                killer.kill();
                self.closing.push(worker);
                Err(CtagsError::Timeout { name: name.clone() })
            }
            Err(RecvTimeoutError::Disconnected) => match worker.join() {
                Err(panic) => std::panic::resume_unwind(panic),
                Ok(()) => Err(CtagsError::Timeout { name: name.clone() }),
            },
        }
    }
}

impl Drop for CtagsParser {
    fn drop(&mut self) {
        // Dropping the running process kills it.
        self.state = ParserState::NotStarted;
        for worker in self.closing.drain(..) {
            let _ = worker.join();
        }
    }
}
