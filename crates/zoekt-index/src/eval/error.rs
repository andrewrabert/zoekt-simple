//! Errors raised while evaluating a query on one shard (Go index/eval.go,
//! matchtree.go and contentprovider.go).

use crate::corpus::{CorpusOffset, DocId, RuneOffset};
use crate::file_match::MatchSite;
use crate::options::ListFieldError;
use crate::position::{ByteLen, ByteOffset};
use crate::repository::RepoName;
use crate::shard::data::DocDataError;
use crate::shard::file::ReadError;

/// Errors Go's newMatchTree returns to the caller of Search.
#[derive(Debug, thiserror::Error)]
pub enum MatchTreeError {
    #[error("missing subquery")]
    NilQuery,
    #[error("unsupported query type")]
    UnsupportedQuery { go_type: &'static str },
    #[error("type:repo must be resolved before searching a shard")]
    UnresolvedTypeRepo,
    #[error("compile regular expression {pattern:?}")]
    InvalidRegexp {
        pattern: String,
        source: zoekt_query::SyntaxError,
    },
    #[error(transparent)]
    Read(#[from] ReadError),
}

/// The panic payload of Go's contentProvider.panicCorrupt. RankedShard's
/// catch_unwind counts it as a crashed shard, as Go's recover does.
#[derive(Debug, thiserror::Error)]
#[error("corrupt shard {} while searching repository {:?}, document {}", .shard.display(), .repo.0, .doc.0)]
pub(crate) struct CorruptShard {
    shard: std::path::PathBuf,
    repo: RepoName,
    doc: DocId,
    #[source]
    kind: CorruptIndex,
}

impl CorruptShard {
    pub(crate) fn new(
        shard: std::path::PathBuf,
        repo: RepoName,
        doc: DocId,
        kind: CorruptIndex,
    ) -> CorruptShard {
        CorruptShard {
            shard,
            repo,
            doc,
            kind,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum CorruptIndex {
    #[error("read document sections")]
    DocSections(#[source] DocDataError),
    #[error("read newline offsets")]
    Newlines(#[source] DocDataError),
    #[error("read content")]
    Content(#[source] ReadError),
    #[error("match byte offset {} is after {corpus} size {}", .offset.0, .size.0)]
    MatchPastEnd {
        corpus: MatchSite,
        offset: ByteOffset,
        size: ByteLen,
    },
    #[error("case-sensitive match span [{start}:{end}] exceeds {corpus} size {}", .size.0)]
    CaseSensitiveSpan {
        corpus: MatchSite,
        start: u64,
        end: u64,
        size: ByteLen,
    },
    #[error("case-insensitive match at byte offset {} extends beyond {corpus} size {}", .offset.0, .size.0)]
    CaseInsensitiveTruncated {
        corpus: MatchSite,
        offset: ByteOffset,
        size: ByteLen,
    },
    #[error("{corpus} rune offset {} is after file size {}", .rune.0, .size.0)]
    RuneAfterFile {
        corpus: MatchSite,
        rune: RuneOffset,
        size: ByteLen,
    },
    #[error("{corpus} rune offset {} overflows the corpus rune offset", .rune.0)]
    RuneOverflow { corpus: MatchSite, rune: RuneOffset },
    #[error("{corpus} rune offset {} maps to byte offset {byte} past {corpus} data size {size}", .rune.0)]
    BytePastData {
        corpus: MatchSite,
        rune: RuneOffset,
        byte: u64,
        size: u64,
    },
    #[error("content rune offset {} cannot load bytes at offset {byte}", .rune.0)]
    ContentUnreadable {
        rune: RuneOffset,
        byte: u64,
        source: ReadError,
    },
    #[error("{corpus} rune offset {} has no bytes to decode at byte offset {byte}", .rune.0)]
    NoDecodeBytes {
        corpus: MatchSite,
        rune: RuneOffset,
        byte: u64,
    },
    #[error("{corpus} rune offset {} maps to byte offset {byte} before file start {}", .rune.0, .start.0)]
    BeforeFileStart {
        corpus: MatchSite,
        rune: RuneOffset,
        byte: u64,
        start: CorpusOffset,
    },
    #[error("{corpus} rune offset {} maps to byte offset {byte} after file end {}", .rune.0, .end.0)]
    AfterFileEnd {
        corpus: MatchSite,
        rune: RuneOffset,
        byte: u64,
        end: CorpusOffset,
    },
}

/// Go's log.Panicf paths inside Search, recovered as a crashed shard.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ShardCrash {
    #[error("match tree did not decide for repository {:?}, document {}", .repo.0, .doc.0)]
    Undecided { repo: RepoName, doc: DocId },
    #[error("corrupt index: subrepo index out of range for document {}", .doc.0)]
    CorruptSubRepo { doc: DocId },
    #[error("line matching made no progress at offset {}", .offset.0)]
    LineMatchLoop { offset: ByteOffset },
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum EvalError {
    #[error(transparent)]
    MatchTree(#[from] MatchTreeError),
    #[error(transparent)]
    ListField(#[from] ListFieldError),
    #[error(transparent)]
    Crash(#[from] ShardCrash),
}
