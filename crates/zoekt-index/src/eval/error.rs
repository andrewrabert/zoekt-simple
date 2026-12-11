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
    #[error("compile regular expression")]
    InvalidRegexp(#[source] zoekt_query::SyntaxError),
    #[error(transparent)]
    Read(#[from] ReadError),
}

/// The repository of a document in a crash report. It is unknown when the
/// index does not record it, and the report then says "unknown".
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DocRepo {
    Named(RepoName),
    Unknown,
}

impl DocRepo {
    fn as_str(&self) -> &str {
        match self {
            DocRepo::Named(name) => name.as_str(),
            DocRepo::Unknown => "unknown",
        }
    }
}

/// The panic payload of Go's contentProvider.panicCorrupt. RankedShard's
/// catch_unwind counts it as a crashed shard, as Go's recover does.
#[derive(Debug, thiserror::Error)]
#[error("corrupt shard {} while searching repository {:?}, document {}", .shard.display(), .repo.as_str(), .doc.0)]
pub(crate) struct CorruptShard {
    shard: std::path::PathBuf,
    repo: DocRepo,
    doc: DocId,
    #[source]
    kind: CorruptIndex,
}

impl CorruptShard {
    pub(crate) fn new(
        shard: std::path::PathBuf,
        repo: DocRepo,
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
    #[error("match tree did not decide for repository {:?}, document {}", .repo.as_str(), .doc.0)]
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

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use super::*;
    use crate::shard::deltas::CorruptVarint;

    fn read_error() -> ReadError {
        ReadError::OutOfBounds {
            end: 40,
            len: 32,
            name: std::path::PathBuf::from("/shards/r.zoekt"),
        }
    }

    #[test]
    fn match_tree_errors_describe_the_query_problem() {
        assert_eq!(MatchTreeError::NilQuery.to_string(), "missing subquery");
        assert_eq!(
            MatchTreeError::UnsupportedQuery {
                go_type: "*query.Foo"
            }
            .to_string(),
            "unsupported query type"
        );
        assert_eq!(
            MatchTreeError::UnresolvedTypeRepo.to_string(),
            "type:repo must be resolved before searching a shard"
        );
    }

    #[test]
    fn invalid_regexp_keeps_the_syntax_error_as_source() {
        let syntax = zoekt_query::Regexp::parse("(", zoekt_query::Flags::PERL).unwrap_err();
        let expected = syntax.to_string();
        let err = MatchTreeError::InvalidRegexp(syntax);
        assert_eq!(err.to_string(), "compile regular expression");
        assert_eq!(err.source().unwrap().to_string(), expected);
    }

    #[test]
    fn read_errors_convert_transparently_into_match_tree_errors() {
        let err = MatchTreeError::from(read_error());
        assert!(matches!(err, MatchTreeError::Read(_)));
        assert_eq!(
            err.to_string(),
            "read past end of /shards/r.zoekt: offset 40, length 32"
        );
    }

    #[test]
    fn corrupt_shard_names_shard_repository_and_document() {
        let err = CorruptShard::new(
            std::path::PathBuf::from("/shards/r.zoekt"),
            DocRepo::Named(RepoName::try_from("github.com/a/b".to_owned()).unwrap()),
            DocId(3),
            CorruptIndex::Content(read_error()),
        );
        assert_eq!(
            err.to_string(),
            "corrupt shard /shards/r.zoekt while searching repository \"github.com/a/b\", document 3"
        );
        let kind = err.source().unwrap();
        assert_eq!(kind.to_string(), "read content");
        assert_eq!(
            kind.source().unwrap().to_string(),
            "read past end of /shards/r.zoekt: offset 40, length 32"
        );
    }

    #[test]
    fn corrupt_doc_data_keeps_the_decode_error_as_source() {
        let sections = CorruptIndex::DocSections(DocDataError::Decode(CorruptVarint));
        assert_eq!(sections.to_string(), "read document sections");
        assert_eq!(
            sections.source().unwrap().to_string(),
            "truncated or overflowing varint"
        );
        let newlines = CorruptIndex::Newlines(DocDataError::Read(read_error()));
        assert_eq!(newlines.to_string(), "read newline offsets");
        assert_eq!(
            newlines.source().unwrap().to_string(),
            "read past end of /shards/r.zoekt: offset 40, length 32"
        );
    }

    #[test]
    fn corrupt_match_spans_report_offsets_and_corpus_sizes() {
        let cases = [
            (
                CorruptIndex::MatchPastEnd {
                    corpus: MatchSite::Content,
                    offset: ByteOffset(12),
                    size: ByteLen(10),
                },
                "match byte offset 12 is after content size 10",
            ),
            (
                CorruptIndex::CaseSensitiveSpan {
                    corpus: MatchSite::FileName,
                    start: 4,
                    end: 9,
                    size: ByteLen(6),
                },
                "case-sensitive match span [4:9] exceeds filename size 6",
            ),
            (
                CorruptIndex::CaseInsensitiveTruncated {
                    corpus: MatchSite::Content,
                    offset: ByteOffset(5),
                    size: ByteLen(7),
                },
                "case-insensitive match at byte offset 5 extends beyond content size 7",
            ),
        ];
        for (err, message) in cases {
            assert_eq!(err.to_string(), message);
        }
    }

    #[test]
    fn corrupt_rune_offsets_report_where_the_lookup_failed() {
        let cases = [
            (
                CorruptIndex::RuneAfterFile {
                    corpus: MatchSite::Content,
                    rune: RuneOffset(20),
                    size: ByteLen(10),
                },
                "content rune offset 20 is after file size 10",
            ),
            (
                CorruptIndex::RuneOverflow {
                    corpus: MatchSite::FileName,
                    rune: RuneOffset(7),
                },
                "filename rune offset 7 overflows the corpus rune offset",
            ),
            (
                CorruptIndex::BytePastData {
                    corpus: MatchSite::Content,
                    rune: RuneOffset(3),
                    byte: 99,
                    size: 50,
                },
                "content rune offset 3 maps to byte offset 99 past content data size 50",
            ),
            (
                CorruptIndex::NoDecodeBytes {
                    corpus: MatchSite::FileName,
                    rune: RuneOffset(8),
                    byte: 30,
                },
                "filename rune offset 8 has no bytes to decode at byte offset 30",
            ),
            (
                CorruptIndex::BeforeFileStart {
                    corpus: MatchSite::Content,
                    rune: RuneOffset(1),
                    byte: 2,
                    start: CorpusOffset(5),
                },
                "content rune offset 1 maps to byte offset 2 before file start 5",
            ),
            (
                CorruptIndex::AfterFileEnd {
                    corpus: MatchSite::Content,
                    rune: RuneOffset(9),
                    byte: 15,
                    end: CorpusOffset(12),
                },
                "content rune offset 9 maps to byte offset 15 after file end 12",
            ),
        ];
        for (err, message) in cases {
            assert_eq!(err.to_string(), message);
        }
    }

    #[test]
    fn unreadable_content_keeps_the_read_error_as_source() {
        let err = CorruptIndex::ContentUnreadable {
            rune: RuneOffset(4),
            byte: 64,
            source: read_error(),
        };
        assert_eq!(
            err.to_string(),
            "content rune offset 4 cannot load bytes at offset 64"
        );
        assert!(err.source().is_some());
    }

    #[test]
    fn shard_crashes_describe_the_failed_invariant() {
        assert_eq!(
            ShardCrash::Undecided {
                repo: RepoName::try_from("r".to_owned()).unwrap(),
                doc: DocId(2),
            }
            .to_string(),
            "match tree did not decide for repository \"r\", document 2"
        );
        assert_eq!(
            ShardCrash::CorruptSubRepo { doc: DocId(5) }.to_string(),
            "corrupt index: subrepo index out of range for document 5"
        );
        assert_eq!(
            ShardCrash::LineMatchLoop {
                offset: ByteOffset(17),
            }
            .to_string(),
            "line matching made no progress at offset 17"
        );
    }

    #[test]
    fn eval_errors_wrap_their_causes_transparently() {
        let match_tree = EvalError::from(MatchTreeError::NilQuery);
        assert!(matches!(
            match_tree,
            EvalError::MatchTree(MatchTreeError::NilQuery)
        ));
        assert_eq!(match_tree.to_string(), "missing subquery");

        let list = EvalError::from(ListFieldError::Unknown(9));
        assert!(matches!(
            list,
            EvalError::ListField(ListFieldError::Unknown(9))
        ));
        assert_eq!(list.to_string(), "unknown repository list field 9");

        let crash = EvalError::from(ShardCrash::CorruptSubRepo { doc: DocId(1) });
        assert!(matches!(crash, EvalError::Crash(_)));
        assert_eq!(
            crash.to_string(),
            "corrupt index: subrepo index out of range for document 1"
        );
    }
}
