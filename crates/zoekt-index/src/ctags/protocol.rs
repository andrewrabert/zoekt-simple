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

    fn response(json: &str) -> Response {
        Response::from(serde_json::from_str::<Reply>(json).expect("decodes"))
    }

    fn lines(input: &[u8]) -> Vec<Vec<u8>> {
        let mut reader = ReplyLines::new(input);
        let mut found = Vec::new();
        loop {
            match reader.next_line().expect("reads") {
                ReplyLine::Line(line) | ReplyLine::Long(line) => found.push(line.to_vec()),
                ReplyLine::End => return found,
            }
        }
    }

    /// A reader whose every read fails.
    struct Broken;

    impl io::Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("broken pipe"))
        }
    }

    #[test]
    fn decodes_completed_reply() {
        assert_eq!(
            response(r#"{"_type":"completed","command":"generate-tags"}"#),
            Response::Completed
        );
    }

    #[test]
    fn decodes_tag_reply_with_scope_as_parent() {
        assert_eq!(
            response(
                r#"{"_type":"tag","name":"Run","path":"a.go","language":"Go","line":12,"kind":"func","scope":"Server","scopeKind":"struct","file":true}"#
            ),
            Response::Tag(Tag {
                name: "Run".to_owned(),
                line: 12,
                kind: "func".to_owned(),
                parent: "Server".to_owned(),
                parent_kind: "struct".to_owned(),
            })
        );
    }

    #[test]
    fn decodes_tag_reply_missing_fields_as_empty() {
        assert_eq!(
            response(r#"{"_type":"tag","name":"x"}"#),
            Response::Tag(Tag {
                name: "x".to_owned(),
                line: 0,
                kind: String::new(),
                parent: String::new(),
                parent_kind: String::new(),
            })
        );
    }

    #[test]
    fn decodes_error_severity_from_fatal_flag() {
        assert_eq!(
            response(r#"{"_type":"error","message":"boom","fatal":true}"#),
            Response::Error {
                message: "boom".to_owned(),
                severity: ErrorSeverity::Fatal,
            }
        );
        assert_eq!(
            response(r#"{"_type":"error","message":"meh"}"#),
            Response::Error {
                message: "meh".to_owned(),
                severity: ErrorSeverity::Recoverable,
            }
        );
    }

    #[test]
    fn keeps_other_reply_types() {
        assert_eq!(
            response(r#"{"_type":"program","name":"Universal Ctags","version":"6.0"}"#),
            Response::Other("program".to_owned())
        );
        assert_eq!(response("{}"), Response::Other(String::new()));
    }

    #[test]
    fn rejects_non_object_replies() {
        assert!(serde_json::from_str::<Reply>("not json").is_err());
        assert!(serde_json::from_str::<Reply>(r#"{"line":"twelve"}"#).is_err());
    }

    #[test]
    fn reads_lines_skipping_empty_ones_and_trimming_carriage_returns() {
        assert_eq!(
            lines(b"one\r\n\n\r\ntwo\nlast"),
            [b"one".to_vec(), b"two".to_vec(), b"last".to_vec()]
        );
    }

    #[test]
    fn stays_ended_after_the_input_ends() {
        let mut reader = ReplyLines::new(&b"x\n"[..]);
        assert_eq!(reader.next_line().expect("reads"), ReplyLine::Line(b"x"));
        assert_eq!(reader.next_line().expect("reads"), ReplyLine::End);
        assert_eq!(reader.next_line().expect("reads"), ReplyLine::End);
    }

    #[test]
    fn marks_lines_that_overflow_the_read_buffer_as_long() {
        let short = vec![b'a'; READ_BUFFER_SIZE - 1];
        let long = vec![b'b'; READ_BUFFER_SIZE];
        let input = [short.as_slice(), b"\n", long.as_slice(), b"\n"].concat();
        let mut reader = ReplyLines::new(input.as_slice());
        assert_eq!(
            reader.next_line().expect("reads"),
            ReplyLine::Line(short.as_slice())
        );
        assert_eq!(
            reader.next_line().expect("reads"),
            ReplyLine::Long(long.as_slice())
        );
    }

    #[test]
    fn skips_lines_longer_than_the_limit() {
        let huge = vec![b'h'; MAX_LINE_SIZE + 1];
        let input = [huge.as_slice(), b"\nafter\n"].concat();
        assert_eq!(lines(&input), [b"after".to_vec()]);
    }

    #[test]
    fn keeps_a_line_exactly_at_the_limit() {
        let max = vec![b'm'; MAX_LINE_SIZE];
        let input = [max.as_slice(), b"\n"].concat();
        assert_eq!(lines(&input), [max]);
    }

    #[test]
    fn limited_reader_skips_long_lines_until_reset() {
        let long = vec![b'b'; READ_BUFFER_SIZE];
        let input = [long.as_slice(), b"\nshort\n", long.as_slice(), b"\n"].concat();
        let mut reader = ReplyLines::new(input.as_slice());
        reader.limit_long_lines();
        assert_eq!(
            reader.next_line().expect("reads"),
            ReplyLine::Line(b"short")
        );
        reader.reset_line_limit();
        assert_eq!(
            reader.next_line().expect("reads"),
            ReplyLine::Long(long.as_slice())
        );
    }

    #[test]
    fn read_error_ends_the_stream() {
        let mut reader = ReplyLines::new(io::BufReader::new(Broken));
        assert_eq!(
            reader.next_line().map_err(|error| error.to_string()),
            Err("broken pipe".to_owned())
        );
        assert_eq!(reader.next_line().expect("ended"), ReplyLine::End);
    }

    #[test]
    fn writes_generate_tags_request() {
        let line = serde_json::to_string(&Request::generate_tags("dir/a.rs", 42)).expect("encodes");
        assert_eq!(
            line,
            r#"{"command":"generate-tags","filename":"dir/a.rs","size":42}"#
        );
    }
}
