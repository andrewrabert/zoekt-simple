//! One universal-ctags child process in interactive mode (go-ctags'
//! ctagsProcess).

use std::borrow::Cow;
use std::collections::HashSet;
use std::io::{self, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;

use crate::ctags::CtagsError;
use crate::ctags::command::UniversalCtags;
use crate::ctags::protocol::{ErrorSeverity, Reply, ReplyLine, ReplyLines, Request, Response};
use crate::ctags::tag::Tag;
use crate::file_match::FileName;
use crate::go_json::GoJsonFormatter;

/// --pattern-length-limit (go-ctags' default of 255).
const PATTERN_LENGTH_LIMIT: usize = 255;

/// universal-ctags' line buffer is 1024 bytes, including the C string's NUL.
const CTAGS_LINE_BUFFER_SIZE: usize = 1024;

/// The longest reply line that is read; also the smallest per-parse budget
/// for long lines.
const MAX_LINE_SIZE: usize = 1 << 20;

/// A parse keeps at most this many times the content size in bytes from long
/// reply lines (but at least MAX_LINE_SIZE).
const OUTPUT_RATIO_LIMIT: usize = 10;

/// Parents at least this long are shared between the tags of one file, and a
/// long line pays only once for a shared parent.
const MIN_SHARED_PARENT_LEN: usize = 256;

/// go-ctags reads replies through a buffer of this size.
const READ_BUFFER_SIZE: usize = 4096;

const CTAGS_ARGS: [&str; 82] = [
    r#"--langmap=java:+.apex.cls.trigger"#,
    r#"--regex-java=/^[ \t]*(private|protected|global|public|webservice)?[ \t]*(static)?[ \t]*[a-zA-Z0-9_\.]+[ \t]*(<[ \t]*[a-zA-Z0-9_\.]+[ \t]*,[ \t]*[a-zA-Z0-9_\.]+[ \t]*>[ \t]*)?([a-zA-Z0-9_]+)[ \t]*[{][ \t]*(get|set)/\4/P,properties/i"#,
    r#"--regex-java=/^[ \t]*(private|protected|global|public)?[ \t]*((with|without) sharing)?[ \t]*(abstract|virtual)?[ \t]*class[ \t]+([a-zA-Z0-9_]+)/\5/C,classes/i"#,
    r#"--map-C++=+.pc"#,
    r#"--map-C++=+.pcc"#,
    r#"--regex-clojure=/def ([A-Za-z0-9_!?+*<>=-]+)/\1/v,variable/"#,
    r#"--regex-clojure=/defmacro ([A-Za-z0-9_!?+*<>=-]+)/\1/m,macro/"#,
    r#"--regex-clojure=/defprotocol ([A-Za-z0-9_!?+*<>=-]+)/\1/p,protocol/"#,
    r#"--regex-clojure=/defrecord ([A-Za-z0-9_!?+*<>=-]+)/\1/r,record/"#,
    r#"--regex-clojure=/deftype ([A-Za-z0-9_!?+*<>=-]+)/\1/t,type/"#,
    r#"--regex-clojure=/s\/def ([A-Za-z0-9_!?+*<>=-]+)/\1/v,variable/"#,
    r#"--regex-clojure=/s\/defn ([A-Za-z0-9_!?+*<>=-]+)/\1/f,function/"#,
    r#"--regex-clojure=/s\/defmacro ([A-Za-z0-9_!?+*<>=-]+)/\1/m,macro/"#,
    r#"--regex-clojure=/s\/defprotocol ([A-Za-z0-9_!?+*<>=-]+)/\1/p,protocol/"#,
    r#"--regex-clojure=/s\/defrecord ([A-Za-z0-9_!?+*<>=-]+)/\1/r,record/"#,
    r#"--regex-clojure=/s\/deftype ([A-Za-z0-9_!?+*<>=-]+)/\1/t,type/"#,
    r#"--map-CSS=+.scss"#,
    r#"--map-CSS=+.less"#,
    r#"--map-CSS=+.sass"#,
    r#"--langdef=GraphQL"#,
    r#"--langmap=GraphQL:.graphql"#,
    r#"--regex-graphql=/^[ \t]*([_A-Za-z][_A-Za-z0-9]*)[\(:]/\1/v,field/"#,
    r#"--regex-graphql=/^[ \t]*enum[ \t]+([_A-Za-z][_0-9A-Za-z]*)/\1/e,enum/"#,
    r#"--regex-graphql=/^[ \t]*fragment[ \t]+([_A-Za-z][_0-9A-Za-z]*)/\1/f,fragment/"#,
    r#"--regex-graphql=/^[ \t]*input[ \t]+([_A-Za-z][_0-9A-Za-z]*)/\1/i,input/"#,
    r#"--regex-graphql=/^[ \t]*interface[ \t]+([_A-Za-z][_0-9A-Za-z]*)/\1/n,interface/"#,
    r#"--regex-graphql=/^[ \t]*mutation[ \t]+([_A-Za-z][_0-9A-Za-z]*)/\1/m,mutation/"#,
    r#"--regex-graphql=/^[ \t]*query[ \t]+([_A-Za-z][_0-9A-Za-z]*)/\1/q,query/"#,
    r#"--regex-graphql=/^[ \t]*type[ \t]+([_A-Za-z][_0-9A-Za-z]*)/\1/t,type/"#,
    r#"--regex-graphql=/^[ \t]*scalar[ \t]+([_A-Za-z][_0-9A-Za-z]*)/\1/t,type/"#,
    r#"--langdef=Groovy"#,
    r#"--langmap=Groovy:.groovy"#,
    r#"--regex-groovy=/^[ \t]*package[ \t]+([a-zA-Z0-9.-_]+)/\1/p,package/"#,
    r#"--regex-groovy=/^[ \t]*((private|public)[ \t]*)?(abstract|final|static)?[ \t]*class[ \t]+([A-Za-z0-9_]+)/\4/c,class/"#,
    r#"--regex-groovy=/^[ \t]*((private|public)[ \t]*)?interface[ \t]+([A-Za-z0-9_]+)/\3/n,interface/"#,
    r#"--regex-groovy=/^[ \t]*((private|public)[ \t]*)?trait[ \t]+([A-Za-z0-9_]+)/\3/t,trait/"#,
    r#"--regex-groovy=/^[ \t]*((private|public)[ \t]*)?enum[ \t]+([A-Za-z0-9_]+)/\3/e,enum/"#,
    r#"--regex-groovy=/^[ \t]*(public|private|protected[ \t]*)*([a-zA-Z0-9_]{3,})\([A-Za-z0-9 _,]*\)[ \t]+/\2/r,constructor/"#,
    r#"--regex-groovy=/^[ \t]*((abstract|final|public|private|protected|static)[ \t]*)*(def|void|byte|int|short|long|float|double|boolean|char|[A-Z][a-zA-Z0-9_]*(<(\w+(, \w+)*)?>)?)[ \t]+([a-zA-Z0-9_]+)\(/\7/m,method/"#,
    r#"--regex-groovy=/^[ \t]*((final|public|private|protected|static|synchronized)[ \t]*)*(def|byte|int|short|long|float|double|boolean|char|[A-Z][A-Za-z0-9_]*(<(\w+(, \w+)*)?>)?)[ \t]+([a-zA-Z0-9_]+)([ \t=]|$)/\7/v,field/"#,
    r#"--langdef=Jsonnet"#,
    r#"--langmap=Jsonnet:.jsonnet"#,
    r#"--langmap=Jsonnet:.libsonnet"#,
    r#"--regex-jsonnet=/^[ \t]*local ([A-Za-z0-9_]+)/\1/v,variable/"#,
    r#"--regex-jsonnet=/^[ \t]*([A-Za-z0-9_]+):::?/\1/m,member/"#,
    r#"--regex-jsonnet=/^[ \t]*([A-Za-z0-9_]+)\([^)]*\):::?/\1/f,function/"#,
    r#"--kinds-Markdown=-{hashtag}"#,
    r#"--langdef=scala"#,
    r#"--langmap=scala:.scala"#,
    r#"--regex-scala=/^[ \t]*((abstract|final|sealed|implicit|lazy)[ \t]*)*(private[^ ]*|protected)?[ \t]*class[ \t]+([a-zA-Z0-9_]+)/\4/c,class/"#,
    r#"--regex-scala=/^[ \t]*((abstract|final|sealed|implicit|lazy)[ \t]*)*(private[^ ]*|protected)?[ \t]*object[ \t]+([a-zA-Z0-9_]+)/\4/o,object/"#,
    r#"--regex-scala=/^[ \t]*((abstract|final|sealed|implicit|lazy)[ \t]*)*(private[^ ]*|protected)?[ \t]*((abstract|final|sealed|implicit|lazy)[ \t ]*)*case class[ \t ]+([a-zA-Z0-9_]+)/\6/c,class/"#,
    r#"--regex-scala=/^[ \t]*((abstract|final|sealed|implicit|lazy)[ \t]*)*(private[^ ]*|protected)?[ \t]*case object[ \t]+([a-zA-Z0-9_]+)/\4/o,object/"#,
    r#"--regex-scala=/^[ \t]*((abstract|final|sealed|implicit|lazy)[ \t]*)*(private[^ ]*|protected)?[ \t]*trait[ \t]+([a-zA-Z0-9_]+)/\4/i,interface/"#,
    r#"--regex-scala=/^[ \t]*type[ \t]+([a-zA-Z0-9_]+)/\1/T,type/"#,
    r#"--regex-scala=/^[ \t]*((abstract|final|sealed|implicit|lazy|override|private[^ ]*(\[[a-z]*\])*|protected)[ \t]*)*def[ \t]+([a-zA-Z0-9_]+)/\4/m,method/"#,
    r#"--regex-scala=/^[ \t]*((abstract|final|sealed|implicit|lazy|override|private[^ ]*|protected)[ \t]*)*val[ \t]+([a-zA-Z0-9_]+)/\3/v,variable/"#,
    r#"--regex-scala=/^[ \t]*((abstract|final|sealed|implicit|lazy|override|private[^ ]*|protected)[ \t]*)*var[ \t]+([a-zA-Z0-9_]+)/\3/v,variable/"#,
    r#"--regex-scala=/^[ \t]*package[ \t]+([a-zA-Z0-9_.]+)/\1/p,package/"#,
    r#"--langdef=swift"#,
    r#"--langmap=swift:.swift"#,
    r#"--regex-swift=/^[[:space:]]*((associatedtype|class|deinit|enum|extension|fileprivate|func|import|init|inout|internal|let|open|operator|private|protocol|public|static|struct|subscript|typealias|var|final)[[:space:]])*class[[:space:]]+([[:alnum:]_]+)/\3/c,class/"#,
    r#"--regex-swift=/^[[:space:]]*public[[:space:]]*((associatedtype|class|deinit|enum|extension|fileprivate|func|import|init|inout|internal|let|open|operator|private|protocol|public|static|struct|subscript|typealias|final)[[:space:]])*let[[:space:]]+([[:alnum:]_]+)/\3/C,constant/"#,
    r#"--regex-swift=/^[[:space:]]*public[[:space:]]*((associatedtype|class|deinit|enum|extension|fileprivate|func|import|init|inout|internal|let|open|operator|private|protocol|public|static|struct|subscript|typealias|final|lazy|mutating|nonmutating|optional|override|required|unowned|weak)[[:space:]])*var[[:space:]]+([[:alnum:]_]+)/\3/v,variable/"#,
    r#"--regex-swift=/^[[:space:]]*((associatedtype|class|deinit|enum|extension|fileprivate|func|import|init|inout|internal|let|open|operator|private|protocol|public|static|struct|subscript|typealias|var)[[:space:]])*enum[[:space:]]+([[:alnum:]_]+)/\3/e,enum/"#,
    r#"--regex-swift=/^[[:space:]]*((associatedtype|class|deinit|enum|extension|fileprivate|func|import|init|inout|internal|let|open|operator|private|protocol|public|static|struct|subscript|typealias|var|convenience|dynamic|final|mutating|nonmutating|optional|override|required)[[:space:]])*func[[:space:]]+([[:alnum:]_]+)/\3/f,function/"#,
    r#"--regex-swift=/^[[:space:]]*((associatedtype|class|deinit|enum|extension|fileprivate|func|import|init|inout|internal|let|open|operator|private|protocol|public|static|struct|subscript|typealias|var)[[:space:]])*protocol[[:space:]]+([[:alnum:]_]+)/\3/i,interface/"#,
    r#"--regex-swift=/^[[:space:]]*((associatedtype|class|deinit|enum|extension|fileprivate|func|import|init|inout|internal|let|open|operator|private|protocol|public|static|struct|subscript|typealias|var)[[:space:]])*struct[[:space:]]+([[:alnum:]_]+)/\3/s,struct/"#,
    r#"--regex-swift=/^[[:space:]]*((associatedtype|class|deinit|enum|extension|fileprivate|func|import|init|inout|internal|let|open|operator|private|protocol|public|static|struct|subscript|typealias|var)[[:space:]])*extension[[:space:]]+([[:alnum:]_]+)/\3/d,define/"#,
    r#"--regex-swift=/^[[:space:]]*((associatedtype|class|deinit|enum|extension|fileprivate|func|import|init|inout|internal|let|open|operator|private|protocol|public|static|struct|subscript|typealias|var)[[:space:]])*typealias[[:space:]]+([[:alnum:]_]+)/\3/a,alias/"#,
    r#"--langdef=tsx"#,
    r#"--langmap=tsx:.tsx"#,
    r#"--regex-tsx=/^[ \t]*(export[ \t]+([a-z]+[ \t]+)?)?class[ \t]+([a-zA-Z0-9_$]+)/\3/c,class/"#,
    r#"--regex-tsx=/^[ \t]*(declare[ \t]+)?namespace[ \t]+([a-zA-Z0-9_$]+)/\2/n,module/"#,
    r#"--regex-tsx=/^[ \t]*(export[ \t]+)?module[ \t]+([a-zA-Z0-9_$]+)/\2/n,module/"#,
    r#"--regex-tsx=/^[ \t]*(export[ \t]+)?(default[ \t]+)?(async[ \t]+)?function[ \t]+([a-zA-Z0-9_$]+)/\4/f,function/"#,
    r#"--regex-tsx=/^[ \t]*export[ \t]+(var|let|const)[ \t]+([a-zA-Z0-9_$]+)/\2/v,variable/"#,
    r#"--regex-tsx=/^[ \t]*(var|let|const)[ \t]+([a-zA-Z0-9_$]+)[ \t]*=[ \t]*function[ \t]*[*]?[ \t]*\(\)/\2/v,variable/"#,
    r#"--regex-tsx=/^[ \t]*(export[ \t]+)?(public|protected|private)[ \t]+(static[ \t]+)?(abstract[ \t]+)?(((get|set)[ \t]+)|(async[ \t]+[*]*[ \t]*))?([a-zA-Z1-9_$]+)/\9/m,member/"#,
    r#"--regex-tsx=/^[ \t]*(export[ \t]+)?interface[ \t]+([a-zA-Z0-9_$]+)/\2/i,interface/"#,
    r#"--regex-tsx=/^[ \t]*(export[ \t]+)?type[ \t]+([a-zA-Z0-9_$]+)/\2/t,type/"#,
    r#"--regex-tsx=/^[ \t]*(export[ \t]+)?enum[ \t]+([a-zA-Z0-9_$]+)/\2/e,enum/"#,
];

const SUPPORTED_LANGUAGES: [&str; 49] = [
    "Basic",
    "C",
    "C#",
    "C++",
    "CSS",
    "CUDA",
    "Clojure",
    "Cobol",
    "D",
    "Elixir",
    "Erlang",
    "Go",
    "GraphQL",
    "Groovy",
    "Java",
    "JavaScript",
    "Jsonnet",
    "Lisp",
    "Lua",
    "Markdown",
    "MatLab",
    "OCaml",
    "ObjectiveC",
    "PHP",
    "Pascal",
    "Perl",
    "Perl6",
    "Powershell",
    "Protobuf",
    "Python",
    "R",
    "Raku",
    "Ruby",
    "Rust",
    "Scheme",
    "Sh",
    "SystemVerilog",
    "Tcl",
    "Thrift",
    "VHDL",
    "Verilog",
    "Vim",
    "elm",
    "haskell",
    "kotlin",
    "scala",
    "swift",
    "tsx",
    "typescript",
];

/// A running universal-ctags process.
#[derive(Debug)]
pub(crate) struct CtagsProcess {
    killer: ProcessKiller,
    stdin: ChildStdin,
    replies: ReplyLines<BufReader<ChildStdout>>,
    /// ctags' private TMPDIR. It is removed when the process is dropped,
    /// after ctags has been killed.
    #[allow(
        dead_code,
        reason = "held so that the directory lives as long as ctags"
    )]
    tmp_dir: tempfile::TempDir,
}

/// Kills the ctags process; shared with the parser so that a parse that
/// timed out can be stopped from outside.
#[derive(Debug, Clone)]
pub(crate) struct ProcessKiller(Arc<Mutex<Child>>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Posted {
    Sent,
    TooLong,
}

/// Whether a reply line fit in go-ctags' read buffer, and its length if not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineFit {
    Buffered,
    Long(usize),
}

impl CtagsProcess {
    /// Starts ctags and reads its startup replies up to the first one that is
    /// not an error. A fatal startup error fails the start.
    pub(crate) fn start(binary: &UniversalCtags) -> Result<CtagsProcess, CtagsError> {
        let bin = binary.command();
        let tmp_dir = tempfile::Builder::new()
            .prefix("go-ctags-")
            .tempdir()
            .map_err(CtagsError::Spawn)?;
        let mut child = Command::new(bin.as_path())
            .arg("--_interactive=default")
            .arg("--fields=*")
            .arg(format!("--pattern-length-limit={PATTERN_LENGTH_LIMIT}"))
            .args(CTAGS_ARGS)
            .arg(format!("--languages={}", SUPPORTED_LANGUAGES.join(",")))
            .env("TMPDIR", tmp_dir.path())
            .env("TMP", tmp_dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(CtagsError::Spawn)?;
        let pipes = (child.stdin.take(), child.stdout.take());
        let killer = ProcessKiller(Arc::new(Mutex::new(child)));
        let (Some(stdin), Some(stdout)) = pipes else {
            killer.kill();
            return Err(CtagsError::Spawn(io::Error::other(
                "ctags pipes are missing",
            )));
        };
        let mut process = CtagsProcess {
            killer,
            stdin,
            replies: ReplyLines::new(BufReader::with_capacity(READ_BUFFER_SIZE, stdout)),
            tmp_dir,
        };
        loop {
            let (response, _) = process.read()?;
            match response {
                Response::Error {
                    message,
                    severity: ErrorSeverity::Fatal,
                } => {
                    process.killer.kill();
                    return Err(CtagsError::StartFailed {
                        bin: bin.clone(),
                        message,
                    });
                }
                Response::Error {
                    severity: ErrorSeverity::Recoverable,
                    ..
                } => continue,
                Response::Completed | Response::Tag(_) | Response::Other(_) => return Ok(process),
            }
        }
    }

    /// Returns the tags of one file. Files that are not valid UTF-8, and files
    /// whose request line would not fit in ctags' line buffer, have no tags.
    pub(crate) fn parse(
        &mut self,
        name: &FileName,
        content: &[u8],
    ) -> Result<Vec<Tag>, CtagsError> {
        if std::str::from_utf8(content).is_err() {
            return Ok(Vec::new());
        }
        let filename = base_name(name.as_bytes());
        let filename = go_lossy(filename);
        let request = Request::generate_tags(&filename, content.len());
        if self.post(&request, content)? == Posted::TooLong {
            return Ok(Vec::new());
        }

        // Every child tag repeats its parent's full name, so long lines are
        // budgeted; lines that fit in the read buffer are always kept.
        let budget = MAX_LINE_SIZE.max(OUTPUT_RATIO_LIMIT * content.len());
        let mut used = 0;
        let mut parents: HashSet<String> = HashSet::new();
        self.replies.reset_line_limit();

        let mut tags = Vec::with_capacity(250);
        loop {
            let (response, fit) = self.read()?;
            match response {
                Response::Completed => return Ok(tags),
                Response::Error {
                    message,
                    severity: ErrorSeverity::Fatal,
                } => {
                    // ctags carries on after a fatal error, so the rest of this
                    // reply is still in the pipe: stop the process.
                    self.killer.kill();
                    return Err(CtagsError::Fatal {
                        name: name.clone(),
                        message,
                    });
                }
                Response::Error {
                    severity: ErrorSeverity::Recoverable,
                    ..
                } => {}
                Response::Tag(tag) => {
                    let interned = tag.parent.len() >= MIN_SHARED_PARENT_LEN;
                    let shared_len = if interned && parents.contains(&tag.parent) {
                        tag.parent.len()
                    } else {
                        0
                    };
                    if let LineFit::Long(len) = fit {
                        let cost = len.saturating_sub(shared_len);
                        if cost > budget - used {
                            self.replies.limit_long_lines();
                            continue;
                        }
                        used += cost;
                    }
                    if interned && shared_len == 0 {
                        parents.insert(tag.parent.clone());
                    }
                    tags.push(tag);
                }
                Response::Other(reply_type) => {
                    return Err(CtagsError::Unexpected {
                        reply_type,
                        name: name.clone(),
                    });
                }
            }
        }
    }

    pub(crate) fn killer(&self) -> ProcessKiller {
        self.killer.clone()
    }

    /// Writes the request line and the content. A request line that does not
    /// fit in ctags' line buffer is not sent.
    fn post(&mut self, request: &Request<'_>, content: &[u8]) -> Result<Posted, CtagsError> {
        let mut body = Vec::new();
        let mut serializer = serde_json::Serializer::with_formatter(&mut body, GoJsonFormatter);
        request
            .serialize(&mut serializer)
            .map_err(|error| CtagsError::Write(io::Error::other(error)))?;
        body.push(b'\n');
        if body.len() > CTAGS_LINE_BUFFER_SIZE - 1 {
            return Ok(Posted::TooLong);
        }
        self.stdin.write_all(&body).map_err(CtagsError::Write)?;
        self.stdin.write_all(content).map_err(CtagsError::Write)?;
        Ok(Posted::Sent)
    }

    /// Reads one reply. "(null)" lines are skipped, and so are long lines
    /// that are not tags. The end of the output stops the process and reads
    /// as an empty reply, as in go-ctags.
    fn read(&mut self) -> Result<(Response, LineFit), CtagsError> {
        loop {
            let line = match self.replies.next_line() {
                Ok(line) => line,
                Err(error) => {
                    self.killer.kill();
                    return Err(CtagsError::Read(error));
                }
            };
            let (bytes, fit) = match line {
                ReplyLine::End => {
                    self.killer.kill();
                    return Ok((Response::Other(String::new()), LineFit::Buffered));
                }
                ReplyLine::Line(bytes) => (bytes, LineFit::Buffered),
                ReplyLine::Long(bytes) => (bytes, LineFit::Long(bytes.len())),
            };
            if bytes == b"(null)" {
                continue;
            }
            let text = go_lossy(bytes);
            let decoded = crate::go_json::from_slice::<Reply>(text.as_bytes()).map(Response::from);
            match (decoded, fit) {
                (Ok(Response::Tag(tag)), fit) => return Ok((Response::Tag(tag), fit)),
                (_, LineFit::Long(_)) => continue,
                (Ok(response), LineFit::Buffered) => return Ok((response, LineFit::Buffered)),
                (Err(source), LineFit::Buffered) => {
                    let line = text.chars().take(200).collect();
                    return Err(CtagsError::Unmarshal { line, source });
                }
            }
        }
    }
}

impl Drop for CtagsProcess {
    fn drop(&mut self) {
        // Kill before tmp_dir is removed so that ctags cannot recreate files
        // in it.
        self.killer.kill();
    }
}

impl ProcessKiller {
    /// Kills ctags and waits for it to exit. Safe to call more than once.
    pub(crate) fn kill(&self) {
        let mut child = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Go's path.Base on raw bytes.
fn base_name(path: &[u8]) -> &[u8] {
    if path.is_empty() {
        return b".";
    }
    let mut end = path.len();
    while end > 0 && path[end - 1] == b'/' {
        end -= 1;
    }
    let trimmed = &path[..end];
    let base = match memchr::memrchr(b'/', trimmed) {
        Some(index) => &trimmed[index + 1..],
        None => trimmed,
    };
    if base.is_empty() { b"/" } else { base }
}

/// Bytes as text the way Go's JSON encoder and decoder see them: every byte
/// of an invalid UTF-8 sequence becomes U+FFFD.
fn go_lossy(bytes: &[u8]) -> Cow<'_, str> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) => {
            let mut text = String::with_capacity(bytes.len());
            let mut rest = bytes;
            while !rest.is_empty() {
                match std::str::from_utf8(rest) {
                    Ok(valid) => {
                        text.push_str(valid);
                        break;
                    }
                    Err(error) => {
                        let (valid, after) = rest.split_at(error.valid_up_to());
                        text.push_str(std::str::from_utf8(valid).unwrap_or_default());
                        let invalid = error.error_len().unwrap_or(after.len());
                        text.extend(std::iter::repeat_n(char::REPLACEMENT_CHARACTER, invalid));
                        rest = &after[invalid..];
                    }
                }
            }
            Cow::Owned(text)
        }
    }
}
