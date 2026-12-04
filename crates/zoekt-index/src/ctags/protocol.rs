//! The universal-ctags interactive protocol (go-ctags request, reply and
//! scanner): one JSON request line followed by the file content, answered by
//! JSON lines ending with a "completed" reply.

use std::io::{self, BufRead};

use crate::ctags::tag::Tag;

/// The longest reply line that is read; longer lines are skipped.
const MAX_LINE_SIZE: usize = 1 << 20;

/// go-ctags reads replies through a 4096-byte buffer. A line that does not fit
/// in it (newline included) is a long line.
const READ_BUFFER_SIZE: usize = 4096;

/// A request for the tags of one file.
#[derive(Debug, serde::Serialize)]
pub(crate) struct Request<'a> {
    command: &'static str,
    filename: &'a str,
    size: usize,
}

/// Whether a ctags error ends the process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ErrorSeverity {
    #[default]
    Recoverable,
    Fatal,
}

/// Whether a tag is visible outside its file (the reply's "file" field).
#[allow(
    dead_code,
    reason = "mirrors the reply's file field; Zoekt does not read it"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TagScope {
    #[default]
    Global,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReplyStream {
    Open,
    Finished,
}

/// One reply line. Long lines did not fit in go-ctags' read buffer; the
/// parser budgets the bytes it keeps from them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReplyLine<'a> {
    Line(&'a [u8]),
    Long(&'a [u8]),
    End,
}

/// The JSON object of one reply line.
#[allow(
    dead_code,
    reason = "the wire format carries fields Zoekt does not read"
)]
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Reply {
    #[serde(rename = "_type")]
    reply_type: String,
    name: String,
    version: String,
    command: String,
    message: String,
    fatal: bool,
    path: String,
    language: String,
    line: i64,
    kind: String,
    end: i64,
    scope: String,
    #[serde(rename = "scopeKind")]
    scope_kind: String,
    access: String,
    file: bool,
    signature: String,
    pattern: String,
}

/// A decoded reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Response {
    Completed,
    Error {
        message: String,
        severity: ErrorSeverity,
    },
    Tag(Tag),
    Other(String),
}

/// go-ctags' scanner: like bufio.Scanner, but skips lines longer than the
/// current limit and empty lines, trims "\r", and returns a final
/// unterminated line.
#[derive(Debug)]
pub(crate) struct ReplyLines<R> {
    reader: R,
    line: Vec<u8>,
    stream: ReplyStream,
    max_len: usize,
}

impl<'a> Request<'a> {
    pub(crate) fn generate_tags(filename: &'a str, size: usize) -> Request<'a> {
        Request {
            command: "generate-tags",
            filename,
            size,
        }
    }
}

impl From<Reply> for Response {
    fn from(reply: Reply) -> Response {
        let Reply {
            reply_type,
            message,
            fatal,
            name,
            line,
            kind,
            scope,
            scope_kind,
            ..
        } = reply;
        if reply_type == "completed" {
            Response::Completed
        } else if reply_type == "error" {
            let severity = if fatal {
                ErrorSeverity::Fatal
            } else {
                ErrorSeverity::Recoverable
            };
            Response::Error { message, severity }
        } else if reply_type == "tag" {
            Response::Tag(Tag {
                name,
                line,
                kind,
                parent: scope,
                parent_kind: scope_kind,
            })
        } else {
            Response::Other(reply_type)
        }
    }
}

impl<R: BufRead> ReplyLines<R> {
    pub(crate) fn new(reader: R) -> ReplyLines<R> {
        ReplyLines {
            reader,
            line: Vec::new(),
            stream: ReplyStream::Open,
            max_len: MAX_LINE_SIZE,
        }
    }

    /// Returns the next non-empty line that is not longer than the current
    /// limit. An I/O error ends the stream.
    pub(crate) fn next_line(&mut self) -> io::Result<ReplyLine<'_>> {
        loop {
            if self.stream == ReplyStream::Finished {
                return Ok(ReplyLine::End);
            }
            self.line.clear();
            // Length of the line without its newline, counting bytes that were
            // consumed but not copied.
            let mut len = 0;
            loop {
                let available = match self.reader.fill_buf() {
                    Ok(available) => available,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => {
                        self.stream = ReplyStream::Finished;
                        return Err(error);
                    }
                };
                if available.is_empty() {
                    self.stream = ReplyStream::Finished;
                    break;
                }
                let newline = memchr::memchr(b'\n', available);
                let chunk = match newline {
                    Some(index) => &available[..index],
                    None => available,
                };
                // Stop copying once the line is too long: it is skipped, but
                // still consumed so that the next line starts on a boundary.
                if self.line.len() <= self.max_len {
                    self.line.extend_from_slice(chunk);
                }
                len += chunk.len();
                let consumed = match newline {
                    Some(index) => index + 1,
                    None => available.len(),
                };
                self.reader.consume(consumed);
                if newline.is_some() {
                    break;
                }
            }
            if len > self.max_len {
                continue;
            }
            if self.line.last() == Some(&b'\r') {
                self.line.pop();
            }
            if self.line.is_empty() {
                continue;
            }
            return Ok(if len >= READ_BUFFER_SIZE {
                ReplyLine::Long(&self.line)
            } else {
                ReplyLine::Line(&self.line)
            });
        }
    }

    /// Skips every later long line without decoding it (go-ctags lowers the
    /// scanner limit below its buffer size once a parse's budget is spent).
    pub(crate) fn limit_long_lines(&mut self) {
        self.max_len = READ_BUFFER_SIZE - 1;
    }

    /// Restores the default line limit at the start of a parse.
    pub(crate) fn reset_line_limit(&mut self) {
        self.max_len = MAX_LINE_SIZE;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HTML characters are written raw, so a name of them still fits in
    /// ctags' line buffer (Go's escaping made this request about 1250 bytes).
    #[test]
    fn writes_html_characters_raw() {
        let name = format!("{}.go", "&".repeat(200));
        let line = serde_json::to_string(&Request::generate_tags(&name, 7)).expect("encodes");
        assert_eq!(
            line,
            format!(r#"{{"command":"generate-tags","filename":"{name}","size":7}}"#)
        );
    }
}
