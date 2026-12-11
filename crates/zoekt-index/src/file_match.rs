//! Matches within one file (Go `zoekt.FileMatch` and friends).

use std::fmt::{self, Write as _};

use crate::go_utf8::GoRunes;
use crate::go_vec::GoVec;
use crate::options::DebugScore;
use crate::position::{ByteLen, ByteOffset, LineNumber, LineOffset, Location, Range};
use crate::repository::{BranchName, CommitId, RepoName, SubRepoPath};

/// A file path as raw bytes (Go strings may hold non-UTF-8 git paths).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct FileName(Vec<u8>);

impl FileName {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl From<Vec<u8>> for FileName {
    fn from(bytes: Vec<u8>) -> FileName {
        FileName(bytes)
    }
}

impl fmt::Display for FileName {
    /// Each invalid UTF-8 byte is shown as U+FFFD, as Go decodes it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        GoRunes::from(self.0.as_slice()).try_for_each(|c| f.write_char(c))
    }
}

/// CRC-64 checksum of a document's content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Checksum(pub [u8; 8]);

/// A ctags symbol (Go `zoekt.Symbol`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Symbol {
    pub sym: String,
    pub kind: String,
    pub parent: String,
    pub parent_kind: String,
}

/// A matching segment within a line.
#[derive(Debug, Clone, PartialEq)]
pub struct LineFragmentMatch {
    pub line_offset: LineOffset,
    pub offset: ByteOffset,
    pub match_length: ByteLen,
    pub symbol_info: SymbolInfo,
}

/// Go's `*Symbol`, nil when the match is not on a symbol.
#[derive(Debug, Clone, PartialEq)]
pub enum SymbolInfo {
    NoSymbol,
    Symbol(Symbol),
}

/// Whether a match is in the content or the file name (Go `FileName bool`);
/// also selects the corpus inside a shard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatchSite {
    Content,
    FileName,
}

impl fmt::Display for MatchSite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            MatchSite::Content => "content",
            MatchSite::FileName => "filename",
        })
    }
}

/// Go's `Before`/`After []byte`, nil when no context was requested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SurroundingLines {
    Absent,
    Lines(Vec<u8>),
}

/// Go's `ChunkMatch.Content []byte`, which can be nil.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunkContent {
    Absent,
    Bytes(Vec<u8>),
}

/// Go's `SymbolInfo []*Symbol`: nil, or one entry per range.
#[derive(Debug, Clone, PartialEq)]
pub enum ChunkSymbolInfo {
    Unset,
    PerRange(Vec<SymbolInfo>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct LineMatch {
    pub line: Vec<u8>,
    pub line_start: ByteOffset,
    pub line_end: ByteOffset,
    pub line_number: LineNumber,
    pub before: SurroundingLines,
    pub after: SurroundingLines,
    pub file_name: MatchSite,
    pub score: f64,
    pub debug_score: String,
    pub line_fragments: GoVec<LineFragmentMatch>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChunkMatch {
    pub debug_score: String,
    pub content: ChunkContent,
    pub ranges: GoVec<Range>,
    pub symbol_info: ChunkSymbolInfo,
    pub file_name: MatchSite,
    pub content_start: Location,
    pub score: f64,
    pub best_line_match: LineNumber,
}

/// Line matches or chunk matches, as the search options asked.
#[derive(Debug, Clone, PartialEq)]
pub enum Matches {
    Lines(Vec<LineMatch>),
    Chunks(Vec<ChunkMatch>),
}

/// All matches within one file.
#[derive(Debug, Clone, PartialEq)]
pub struct FileMatch {
    pub file_name: FileName,
    pub repository: RepoName,
    pub sub_repository: SubRepository,
    pub version: FileVersion,
    pub language: String,
    pub debug: String,
    pub branches: Vec<BranchName>,
    pub matches: Matches,
    pub content: FileContent,
    pub checksum: Checksum,
    pub score: f64,
    pub repository_priority: f64,
    pub repository_id: zoekt_query::RepoId,
}

/// The subrepository a file came from, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubRepository {
    Root,
    Sub { name: RepoName, path: SubRepoPath },
}

/// The commit holding the file (Go `Version`, empty when unbranched).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileVersion {
    Unbranched,
    Commit(CommitId),
}

/// The whole file content, when requested (Go `Content`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileContent {
    Omitted,
    Whole(Vec<u8>),
}

/// The raw value behind a score component (Go's `raw`, -1 when unrecorded).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum RawScore {
    Unrecorded,
    Raw(f64),
}

impl FileMatch {
    /// Go `AddScore`: adds `computed` to the score and, when debugging,
    /// appends "what(raw):computed, " to the debug string.
    pub(crate) fn add_score(
        &mut self,
        what: &str,
        computed: f64,
        raw: RawScore,
        debug_score: DebugScore,
    ) {
        if computed != 0.0 && debug_score == DebugScore::Record {
            self.debug.push_str(what);
            if let RawScore::Raw(raw) = raw {
                // strconv.FormatFloat(raw, 'f', -1, 64)
                let _ = write!(self.debug, "({})", GoFloat(raw, GoFloatFormat::Shortest));
            }
            // fmt "%.2f"
            let _ = write!(
                self.debug,
                ":{}, ",
                GoFloat(computed, GoFloatFormat::TwoDecimals)
            );
        }
        self.score += computed;
    }
}

/// A float written the way Go's 'f' formatting writes it.
struct GoFloat(f64, GoFloatFormat);

#[derive(Clone, Copy)]
enum GoFloatFormat {
    /// `strconv.FormatFloat(v, 'f', -1, 64)`: shortest exact digits, no exponent.
    Shortest,
    /// `fmt "%.2f"`.
    TwoDecimals,
}

impl fmt::Display for GoFloat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let GoFloat(value, format) = *self;
        if value.is_nan() {
            return f.write_str("NaN");
        }
        if value.is_infinite() {
            return f.write_str(if value > 0.0 { "+Inf" } else { "-Inf" });
        }
        match format {
            GoFloatFormat::Shortest => write!(f, "{value}"),
            GoFloatFormat::TwoDecimals => write!(f, "{value:.2}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_file() -> FileMatch {
        FileMatch {
            file_name: FileName::default(),
            repository: RepoName::try_from(String::from("repo")).unwrap(),
            sub_repository: SubRepository::Root,
            version: FileVersion::Unbranched,
            language: String::new(),
            debug: String::new(),
            branches: Vec::new(),
            matches: Matches::Lines(Vec::new()),
            content: FileContent::Omitted,
            checksum: Checksum::default(),
            score: 0.0,
            repository_priority: 0.0,
            repository_id: zoekt_query::RepoId::default(),
        }
    }

    #[test]
    fn file_name_displays_invalid_utf8_bytes_as_replacement_runes() {
        let name = FileName::from(b"dir/\xFFa\xC3\xA9.txt".to_vec());
        assert_eq!(name.to_string(), "dir/\u{FFFD}aé.txt");
        assert_eq!(name.as_bytes(), b"dir/\xFFa\xC3\xA9.txt");
    }

    #[test]
    fn match_site_displays_go_names() {
        assert_eq!(MatchSite::Content.to_string(), "content");
        assert_eq!(MatchSite::FileName.to_string(), "filename");
    }

    #[test]
    fn add_score_records_raw_and_computed_values_when_debugging() {
        let mut file = empty_file();
        file.add_score("atom", 2.5, RawScore::Raw(0.125), DebugScore::Record);
        file.add_score("fragment", 1.0, RawScore::Unrecorded, DebugScore::Record);
        assert_eq!(file.debug, "atom(0.125):2.50, fragment:1.00, ");
        assert_eq!(file.score, 3.5);
    }

    #[test]
    fn add_score_skips_debug_text_for_zero_contributions() {
        let mut file = empty_file();
        file.add_score("nothing", 0.0, RawScore::Raw(4.0), DebugScore::Record);
        assert_eq!(file.debug, "");
        assert_eq!(file.score, 0.0);
    }

    #[test]
    fn add_score_without_debugging_only_adds() {
        let mut file = empty_file();
        file.add_score("atom", 7.0, RawScore::Raw(1.0), DebugScore::Skip);
        assert_eq!(file.debug, "");
        assert_eq!(file.score, 7.0);
    }

    #[test]
    fn add_score_formats_floats_as_go_does() {
        let mut file = empty_file();
        file.add_score("a", 1.005, RawScore::Raw(0.1 + 0.2), DebugScore::Record);
        file.add_score(
            "b",
            f64::INFINITY,
            RawScore::Raw(f64::NAN),
            DebugScore::Record,
        );
        file.add_score("c", -1.0, RawScore::Raw(1e21), DebugScore::Record);
        assert_eq!(
            file.debug,
            "a(0.30000000000000004):1.00, b(NaN):+Inf, c(1000000000000000000000):-1.00, "
        );
    }
}
