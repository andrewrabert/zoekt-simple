use std::{
    io::{self, BufRead, BufReader, BufWriter, Read, Write},
    process::{Child, ChildStdout, Command, ExitStatus, Stdio},
    thread::JoinHandle,
};

use bstr::{BString, ByteSlice};
use gix::ObjectId;
use zoekt_index::{Document, DocumentContent, Indexability, SkipReason};

use crate::{
    git_dir::GitDir,
    walk::{BlobLocation, FileKey},
};

/// git's blob:limit filter drops blobs of at least the limit, and zoekt
/// indexes files up to and including the 2 MiB size limit.
const FILTER: &str = "--filter=blob:limit=2097153";

/// Turns the cat-file path off for every file when set to a true value.
const DISABLE_VARIABLE: &str = "ZOEKT_DISABLE_CATFILE_BATCH";

/// The values Go's `strconv.ParseBool` reads as true.
const TRUE_VALUES: [&str; 6] = ["1", "t", "T", "TRUE", "true", "True"];

const WRITE_BUFFER: usize = 64 * 1024;
const READ_BUFFER: usize = 512 * 1024;

/// How the main repository's blobs are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MainRepoBlobs {
    CatFile,
    Gix,
}

/// A pipelined "git cat-file --batch --buffer" process: every id is written
/// to its stdin up front by a writer thread, and entries are read back one at
/// a time, in order.
#[derive(Debug)]
pub(crate) struct CatfileReader {
    child: Child,
    stdout: BufReader<ChildStdout>,
    stderr: CatfileStderr,
    /// Unread content bytes plus the trailing newline of the current entry.
    pending: u64,
    missing: usize,
}

#[derive(Debug)]
enum CatfileStderr {
    Collecting(JoinHandle<Vec<u8>>),
    Collected(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CatfileEntry {
    Found { size: u64 },
    Missing,
    Excluded,
}

#[derive(Debug, thiserror::Error)]
pub enum CatfileDocumentError {
    #[error("read git cat-file entry for {name:?}")]
    Next { name: BString, source: CatfileError },
    #[error("read blob {name:?}")]
    Read { name: BString, source: CatfileError },
}

#[derive(Debug, thiserror::Error)]
pub enum CatfileError {
    #[error("discard pending bytes")]
    Discard(#[source] CatfileReadError),
    #[error("read header")]
    Header(#[source] io::Error),
    #[error("unexpected header {0:?}")]
    UnexpectedHeader(BString),
    #[error("parse size from header {header:?}")]
    Size {
        header: BString,
        source: std::num::ParseIntError,
    },
    #[error("read trailing newline")]
    TrailingNewline(#[source] CatfileReadError),
    #[error(transparent)]
    Read(CatfileReadError),
}

#[derive(Debug, thiserror::Error)]
pub enum CatfileReadError {
    #[error(transparent)]
    Io(io::Error),
    #[error("unexpected end of git cat-file output")]
    Eof,
    #[error(transparent)]
    Exit(CatfileExitError),
}

#[derive(Debug, thiserror::Error)]
pub enum CatfileExitError {
    #[error("git cat-file exited with {status}: {stderr}")]
    Stderr { status: ExitStatus, stderr: String },
    #[error("git cat-file exited with {status}")]
    Silent { status: ExitStatus },
    #[error("wait for git cat-file")]
    Wait(#[source] io::Error),
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum CatfileProbeError {
    #[error("run git cat-file")]
    Spawn(#[source] io::Error),
    #[error(transparent)]
    Exit(CatfileExitError),
}

impl MainRepoBlobs {
    /// Uses git cat-file unless ZOEKT_DISABLE_CATFILE_BATCH is true or git
    /// does not support the size filter.
    pub(crate) fn select(repo_dir: &GitDir) -> MainRepoBlobs {
        let disabled = std::env::var(DISABLE_VARIABLE).unwrap_or_default();
        if TRUE_VALUES.contains(&disabled.as_str()) {
            tracing::info!("cat-file batch disabled via ZOEKT_DISABLE_CATFILE_BATCH=true");
            return MainRepoBlobs::Gix;
        }
        match CatfileReader::probe(repo_dir) {
            Ok(()) => MainRepoBlobs::CatFile,
            Err(error) => {
                tracing::warn!(%error, "git cat-file does not support --filter, using gix");
                MainRepoBlobs::Gix
            }
        }
    }
}

impl CatfileReader {
    /// Checks that git cat-file accepts the size filter (Go
    /// `checkCatfileFilterSupport`). A failure carries the first line of
    /// git's error output.
    pub(crate) fn probe(repo_dir: &GitDir) -> Result<(), CatfileProbeError> {
        let output = Command::new("git")
            .args(["cat-file", "--batch-check", FILTER])
            .current_dir(repo_dir.as_path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(CatfileProbeError::Spawn)?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim().split('\n').next().unwrap_or_default();
        Err(CatfileProbeError::Exit(if detail.is_empty() {
            CatfileExitError::Silent {
                status: output.status,
            }
        } else {
            CatfileExitError::Stderr {
                status: output.status,
                stderr: detail.to_owned(),
            }
        }))
    }

    /// Starts git cat-file and feeds it `ids` from a writer thread.
    pub(crate) fn new(repo_dir: &GitDir, ids: Vec<ObjectId>) -> io::Result<CatfileReader> {
        let mut child = Command::new("git")
            .args(["cat-file", "--batch", "--buffer", FILTER])
            .current_dir(repo_dir.as_path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let (Some(stdin), Some(stdout), Some(mut stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other("git cat-file pipes are not available"));
        };

        // The writer ends on its own: after the last id, or with a broken
        // pipe once git is gone. Closing stdin makes git flush its output.
        std::thread::spawn(move || {
            let mut writer = BufWriter::with_capacity(WRITE_BUFFER, stdin);
            for id in ids {
                if writeln!(writer, "{id}").is_err() {
                    return;
                }
            }
            let _ = writer.flush();
        });
        let collector = std::thread::spawn(move || {
            let mut collected = Vec::new();
            let _ = stderr.read_to_end(&mut collected);
            collected
        });

        Ok(CatfileReader {
            child,
            stdout: BufReader::with_capacity(READ_BUFFER, stdout),
            stderr: CatfileStderr::Collecting(collector),
            pending: 0,
            missing: 0,
        })
    }

    /// The document for the next entry, which belongs to `key` (Go
    /// `indexCatfileBlobs`). Missing and filtered blobs and blobs over the
    /// size limit are skipped documents; their content is never read.
    pub(crate) fn document(
        &mut self,
        key: &FileKey,
        location: &BlobLocation,
    ) -> Result<Document, CatfileDocumentError> {
        let name = || BString::from(key.full_path().as_bytes());
        let entry = self
            .next_entry()
            .map_err(|source| CatfileDocumentError::Next {
                name: name(),
                source,
            })?;
        let content = match entry {
            CatfileEntry::Missing => {
                // Partial clones omit filtered blobs; count them for one summary.
                self.missing += 1;
                DocumentContent::Skipped(SkipReason::TooLarge)
            }
            CatfileEntry::Excluded => DocumentContent::Skipped(SkipReason::TooLarge),
            CatfileEntry::Found { size } => match SkipReason::for_size(size) {
                Indexability::Skipped(reason) => DocumentContent::Skipped(reason),
                Indexability::Indexable => {
                    DocumentContent::Bytes(self.read_content(size).map_err(|source| {
                        CatfileDocumentError::Read {
                            name: name(),
                            source,
                        }
                    })?)
                }
            },
        };
        Ok(location.document_with(key, content))
    }

    /// How many requested blobs git reported missing.
    pub(crate) fn missing(&self) -> usize {
        self.missing
    }

    /// Skips what is left of the previous entry and reads the next header,
    /// "<id> <type> <size>", "<id> missing" or "<id> excluded".
    fn next_entry(&mut self) -> Result<CatfileEntry, CatfileError> {
        if self.pending > 0 {
            let discarded = io::copy(
                &mut Read::take(&mut self.stdout, self.pending),
                &mut io::sink(),
            )
            .map_err(|error| CatfileError::Discard(CatfileReadError::Io(error)))?;
            if discarded < self.pending {
                return Err(CatfileError::Discard(self.eof_error()));
            }
            self.pending = 0;
        }

        let mut line = Vec::new();
        self.stdout
            .read_until(b'\n', &mut line)
            .map_err(CatfileError::Header)?;
        let Some(header) = line.strip_suffix(b"\n") else {
            return Err(CatfileError::Read(self.eof_error()));
        };

        if header.ends_with(b" missing") {
            return Ok(CatfileEntry::Missing);
        }
        if header.ends_with(b" excluded") {
            return Ok(CatfileEntry::Excluded);
        }
        let Some(space) = header.rfind_byte(b' ') else {
            return Err(CatfileError::UnexpectedHeader(BString::from(header)));
        };
        let size = String::from_utf8_lossy(&header[space + 1..])
            .parse::<u64>()
            .map_err(|source| CatfileError::Size {
                header: BString::from(header),
                source,
            })?;
        self.pending = size.saturating_add(1);
        Ok(CatfileEntry::Found { size })
    }

    /// Reads the current entry's content and its trailing newline. An empty
    /// blob leaves its newline for the next header read, as Go's
    /// `io.ReadFull` never reads for an empty buffer.
    fn read_content(&mut self, size: u64) -> Result<Vec<u8>, CatfileError> {
        let mut content = Vec::with_capacity(usize::try_from(size).unwrap_or_default());
        let read = Read::take(&mut self.stdout, size)
            .read_to_end(&mut content)
            .map_err(|error| CatfileError::Read(CatfileReadError::Io(error)))?;
        let read = u64::try_from(read).unwrap_or(u64::MAX);
        self.pending = self.pending.saturating_sub(read);
        if read < size {
            return Err(CatfileError::Read(self.eof_error()));
        }
        if size > 0 {
            let mut newline = Vec::with_capacity(1);
            Read::take(&mut self.stdout, 1)
                .read_to_end(&mut newline)
                .map_err(|error| CatfileError::TrailingNewline(CatfileReadError::Io(error)))?;
            if newline.is_empty() {
                return Err(CatfileError::TrailingNewline(self.eof_error()));
            }
            self.pending = 0;
        }
        Ok(content)
    }

    /// Reaps git; a failed exit carries git's error output.
    fn wait(&mut self) -> Result<(), CatfileExitError> {
        let status = self.child.wait().map_err(CatfileExitError::Wait)?;
        if status.success() {
            return Ok(());
        }
        let stderr = self.stderr.text();
        let stderr = stderr.trim();
        if stderr.is_empty() {
            Err(CatfileExitError::Silent { status })
        } else {
            Err(CatfileExitError::Stderr {
                status,
                stderr: stderr.to_owned(),
            })
        }
    }

    /// The end of git's output: git's failure when it exited unsuccessfully,
    /// else a plain unexpected end (Go `processError`).
    fn eof_error(&mut self) -> CatfileReadError {
        match self.wait() {
            Ok(()) => CatfileReadError::Eof,
            Err(error) => CatfileReadError::Exit(error),
        }
    }
}

impl CatfileStderr {
    /// Everything git wrote to stderr; waits for the collector once.
    fn text(&mut self) -> String {
        let text = match std::mem::replace(self, CatfileStderr::Collected(String::new())) {
            CatfileStderr::Collecting(collector) => {
                String::from_utf8_lossy(&collector.join().unwrap_or_default()).into_owned()
            }
            CatfileStderr::Collected(text) => text,
        };
        *self = CatfileStderr::Collected(text.clone());
        text
    }
}

impl Drop for CatfileReader {
    /// Kills git first, so unread entries do not have to be drained, then
    /// reaps it (Go `Close`).
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = io::copy(&mut self.stdout, &mut io::sink());
        let _ = self.child.wait();
        let _ = self.stderr.text();
    }
}
