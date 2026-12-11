//! Go scoring (index/score.go and scoreSymbolKind / findSymbol in
//! index/contentprovider.go).

use std::collections::HashMap;

use crate::category::{CategoryPriority, StoredCategory};
use crate::corpus::DocId;
use crate::ctags::kind::SymbolKind;
use crate::doc_section::ByteSection;
use crate::eval::byte_class::ByteClass;
use crate::eval::candidate::{CandidateMatch, MatchSource, ScoreWeight};
use crate::eval::content::ContentProvider;
use crate::eval::newlines::LineIndex;
use crate::eval::sections::SectionOverlap;
use crate::file_match::{FileMatch, FileName, MatchSite, Matches, RawScore, Symbol, SymbolInfo};
use crate::match_tree::MatchTree;
use crate::match_tree::known::Known;
use crate::options::{Bm25FileLength, DebugScore, Scoring, SearchOptions};
use crate::position::LineNumber;
use crate::shard::data::Shard;

const SCORE_PARTIAL_WORD_MATCH: f64 = 50.0;
const SCORE_WORD_MATCH: f64 = 500.0;
const SCORE_BASE: f64 = 7000.0;
const SCORE_PARTIAL_BASE: f64 = 4000.0;
const SCORE_SYMBOL: f64 = 7000.0;
const SCORE_PARTIAL_SYMBOL: f64 = 4000.0;
const SCORE_KIND_MATCH: f64 = 100.0;
const SCORE_FACTOR_ATOM_MATCH: f64 = 400.0;
const SCORE_LINE_ORDER_FACTOR: f64 = 1.0;
const SCORE_REPO_RANK_FACTOR: f64 = 100.0;
const SCORE_FILE_ORDER_FACTOR: f64 = 10.0;
const SCORE_OFFSET: f64 = 10_000_000.0;

// BM25 parameters: Lucene's defaults.
const BM25_K: f64 = 1.2;
const BM25_B: f64 = 0.75;

const IMPORTANT_TERM_BOOST: i64 = 5;
const LOW_PRIORITY_FILE_PENALTY: i64 = 5;

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct LineScore {
    pub(crate) score: f64,
    pub(crate) debug: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct ChunkScore {
    pub(crate) score: f64,
    pub(crate) debug: String,
    pub(crate) best_line: LineNumber,
}

/// The line a set of candidates is on: Go passes -1 for the file name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MatchLine {
    FileName,
    Content(LineNumber),
}

/// Go findSymbol's (section, symbol, ok).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SymbolLookup {
    Found {
        section: ByteSection,
        symbol: SymbolInfo,
    },
    Outside,
}

impl ContentProvider<'_> {
    /// Go scoreLine: the best score among the candidates of one line, and
    /// the symbol info of candidates that came from a symbol tree (empty when
    /// there is none, else one entry per candidate).
    pub(crate) fn score_line(
        &mut self,
        matches: &[CandidateMatch],
        language: &str,
        line: MatchLine,
        opts: &SearchOptions,
    ) -> (LineScore, Vec<SymbolInfo>) {
        let debug = opts.debug_score == DebugScore::Record;
        if opts.scoring == Scoring::Bm25 {
            let (score, symbol_info) = self.score_line_bm25(matches, line);
            let debug = if debug {
                format!("tfScore:{score:.2}, ")
            } else {
                String::new()
            };
            return (LineScore { score, debug }, symbol_info);
        }

        let file_name = self.data(MatchSite::FileName);
        let mut symbol_info: Vec<SymbolInfo> = Vec::new();
        let mut best = LineScore::default();

        for (i, m) in matches.iter().enumerate() {
            let data = self.data(m.corpus);
            let mut score = 0.0;
            let mut what = String::new();
            let mut add_score = |w: &str, s: f64| {
                if s != 0.0 && debug {
                    what.push_str(&format!("{w}:{s:.2}, "));
                }
                score += s;
            };

            let start = m.byte_offset.0 as usize;
            let end = m.end().0 as usize;
            let start_boundary = start < data.len()
                && (start == 0 || ByteClass::from(data[start - 1]) != ByteClass::from(data[start]));
            let end_boundary = end > 0
                && (end == data.len()
                    || ByteClass::from(data[end - 1]) != ByteClass::from(data[end]));

            if start_boundary && end_boundary {
                add_score("WordMatch", SCORE_WORD_MATCH);
            } else if start_boundary || end_boundary {
                add_score("PartialWordMatch", SCORE_PARTIAL_WORD_MATCH);
            }

            if m.corpus == MatchSite::FileName {
                let sep = data
                    .iter()
                    .rposition(|&b| b == b'/')
                    .map_or(-1, |p| p as i64);
                let start_match = start as i64 == sep + 1;
                let end_match = end == data.len();
                if start_match && end_match {
                    add_score("Base", SCORE_BASE);
                } else if start_match || end_match {
                    add_score("EdgeBase", (SCORE_BASE + SCORE_PARTIAL_BASE) / 2.0);
                } else if sep < start as i64 {
                    add_score("InnerBase", SCORE_PARTIAL_BASE);
                }
            } else if let SymbolLookup::Found { section, symbol } = self.find_symbol(m) {
                let start_match = section.start == m.byte_offset;
                let end_match = section.end == m.end();
                if start_match && end_match {
                    add_score("Symbol", SCORE_SYMBOL);
                } else if start_match || end_match {
                    add_score("EdgeSymbol", (SCORE_SYMBOL + SCORE_PARTIAL_SYMBOL) / 2.0);
                } else {
                    add_score("OverlapSymbol", SCORE_PARTIAL_SYMBOL);
                }

                if let SymbolInfo::Symbol(found) = symbol {
                    let kind = SymbolKind::from(found.kind.as_str());
                    let sym = section.clip(data);
                    add_score(
                        &format!("kind:{language}:{}", found.kind),
                        kind.score(language, file_name, sym),
                    );

                    // Symbol-tree candidates carry their symbol, with Sym
                    // filled in (findSymbol leaves it out).
                    if let SectionOverlap::Section(_) = m.symbol {
                        if symbol_info.is_empty() {
                            symbol_info = vec![SymbolInfo::NoSymbol; matches.len()];
                        }
                        symbol_info[i] = SymbolInfo::Symbol(Symbol {
                            sym: String::from_utf8_lossy(sym).into_owned(),
                            ..found
                        });
                    }
                }
            }

            // A weight other than 1 scales the score.
            let weight = match m.weight {
                ScoreWeight::Zero => 0.0,
                ScoreWeight::One => 1.0,
            };
            if !(weight == 1.0 || (weight - 1.0f64).abs() < 1e-9) {
                score *= weight;
                if debug {
                    what.push_str(&format!("boost:{weight:.2}, "));
                }
            }

            if score > best.score {
                best = LineScore { score, debug: what };
            }
        }

        if debug {
            let detail = best
                .debug
                .strip_suffix(", ")
                .unwrap_or(&best.debug)
                .to_owned();
            best.debug = format!("score:{:.2} <- {}", best.score, detail);
        }
        (best, symbol_info)
    }

    /// Go scoreChunk: score each line of the chunk and keep the best one.
    /// The first scored line wins even when it scores 0. The symbol info
    /// lines up with the candidates (empty when there is none).
    pub(crate) fn score_chunk(
        &mut self,
        matches: &[CandidateMatch],
        language: &str,
        opts: &SearchOptions,
    ) -> (ChunkScore, Vec<SymbolInfo>) {
        let mut best = LineScore::default();
        // Lines start at 1, so 0 means no line has been scored yet.
        let mut best_line: i64 = 0;
        let mut symbol_info: Vec<SymbolInfo> = Vec::new();
        let collect =
            |symbol_info: &mut Vec<SymbolInfo>, line_info: Vec<SymbolInfo>, start: usize| {
                if line_info.is_empty() {
                    return;
                }
                if symbol_info.is_empty() {
                    *symbol_info = vec![SymbolInfo::NoSymbol; matches.len()];
                }
                for (slot, info) in symbol_info[start..].iter_mut().zip(line_info) {
                    *slot = info;
                }
            };
        let match_line = |line: i64| {
            if line < 0 {
                MatchLine::FileName
            } else {
                MatchLine::Content(LineNumber(line as u32))
            }
        };

        let mut start = 0;
        let mut current_line: i64 = -1;
        for (i, m) in matches.iter().enumerate() {
            let line_number = match m.corpus {
                MatchSite::FileName => -1,
                MatchSite::Content => i64::from(self.newlines().at_offset(m.byte_offset).0),
            };
            if i != 0 && line_number != current_line {
                let (score, line_info) =
                    self.score_line(&matches[start..i], language, match_line(current_line), opts);
                collect(&mut symbol_info, line_info, start);
                if best_line == 0 || score.score > best.score {
                    best = score;
                    best_line = current_line;
                }
                start = i;
            }
            current_line = line_number;
        }

        let (score, line_info) =
            self.score_line(&matches[start..], language, match_line(current_line), opts);
        collect(&mut symbol_info, line_info, start);
        if best_line == 0 || score.score > best.score {
            best = score;
            best_line = current_line;
        }

        let debug = if opts.debug_score == DebugScore::Record {
            format!("{}, (line: {})", best.debug, best_line)
        } else {
            String::new()
        };
        (
            ChunkScore {
                score: best.score,
                debug,
                best_line: LineNumber(best_line as u32),
            },
            symbol_info,
        )
    }

    /// Go calculateTermFrequency: each candidate is a term (its lowered
    /// pattern). File name and symbol matches count 5 times; low priority
    /// files divide the counts by 5.
    pub(crate) fn term_frequencies(
        &mut self,
        matches: &[CandidateMatch],
        priority: CategoryPriority,
    ) -> HashMap<Vec<u8>, i64> {
        let mut frequencies: HashMap<Vec<u8>, i64> = HashMap::new();
        for m in matches {
            let term = match &m.source {
                MatchSource::Substring(pattern) => pattern.term().to_vec(),
                MatchSource::Regexp => Vec::new(),
            };
            let symbol_match = match (m.corpus, m.symbol) {
                (MatchSite::FileName, _) => false,
                (MatchSite::Content, SectionOverlap::Section(_)) => true,
                (MatchSite::Content, SectionOverlap::Outside) => {
                    self.sections().max_overlapping(m.byte_offset, m.len) != SectionOverlap::Outside
                }
            };
            let count = frequencies.entry(term).or_insert(0);
            if m.corpus == MatchSite::FileName || symbol_match {
                *count += IMPORTANT_TERM_BOOST;
            } else {
                *count += 1;
            }
        }

        if priority == CategoryPriority::Low {
            for count in frequencies.values_mut() {
                *count /= LOW_PRIORITY_FILE_PENALTY;
            }
        }
        frequencies
    }

    /// Go findSymbol: the symbol section the candidate came from or overlaps
    /// most, with its symbol data (Sym is not filled in).
    pub(crate) fn find_symbol(&mut self, candidate: &CandidateMatch) -> SymbolLookup {
        if candidate.corpus == MatchSite::FileName {
            return SymbolLookup::Outside;
        }
        let doc = self.doc();
        let shard = self.shard();
        let sections = self.sections();
        let index = match candidate.symbol {
            SectionOverlap::Section(index) => index,
            SectionOverlap::Outside => {
                match sections.max_overlapping(candidate.byte_offset, candidate.len) {
                    SectionOverlap::Section(index) => index,
                    SectionOverlap::Outside => return SymbolLookup::Outside,
                }
            }
        };
        let section = sections.get(index);
        let first = shard.file_end_symbol()[doc.0 as usize];
        SymbolLookup::Found {
            section,
            symbol: shard.symbol(first.wrapping_add(index.0)),
        }
    }

    /// Go scoreLineBM25: BM25 over the candidates of one line, assuming an
    /// average line length of 100 bytes. File names score 0.
    fn score_line_bm25(
        &mut self,
        matches: &[CandidateMatch],
        line: MatchLine,
    ) -> (f64, Vec<SymbolInfo>) {
        let MatchLine::Content(number) = line else {
            return (0.0, Vec::new());
        };

        let newlines = self.newlines();
        let line_length = newlines
            .line_start(LineIndex(i64::from(number.0) + 1))
            .0
            .wrapping_sub(newlines.line_start(LineIndex::from(number)).0);
        let length_ratio = f64::from(line_length) / 100.0;

        // File priority is ignored: this only ranks lines within one file.
        let frequencies = self.term_frequencies(matches, CategoryPriority::Normal);
        let (score, _) = ContentProvider::sum_tf_scores(length_ratio, &frequencies);

        let mut symbol_info: Vec<SymbolInfo> = Vec::new();
        for (i, m) in matches.iter().enumerate() {
            if let SectionOverlap::Section(_) = m.symbol
                && let SymbolLookup::Found {
                    section,
                    symbol: SymbolInfo::Symbol(found),
                } = self.find_symbol(m)
            {
                if symbol_info.is_empty() {
                    symbol_info = vec![SymbolInfo::NoSymbol; matches.len()];
                }
                let sym = section.clip(self.data(MatchSite::Content));
                symbol_info[i] = SymbolInfo::Symbol(Symbol {
                    sym: String::from_utf8_lossy(sym).into_owned(),
                    ..found
                });
            }
        }

        (ContentProvider::boost_score(score, matches), symbol_info)
    }

    /// Go sumTFScores: the BM25 term scores summed in ascending order of
    /// frequency, so the result does not depend on map order, and the sum of
    /// the frequencies.
    fn sum_tf_scores(length_ratio: f64, frequencies: &HashMap<Vec<u8>, i64>) -> (f64, i64) {
        let mut counts: Vec<i64> = frequencies.values().copied().collect();
        counts.sort_unstable();
        let mut score = 0.0;
        let mut sum = 0;
        for f in counts {
            sum += f;
            let f = f as f64;
            score += ((BM25_K + 1.0) * f) / (BM25_K * (1.0 - BM25_B + BM25_B * length_ratio) + f);
        }
        (score, sum)
    }

    /// Go boostScore: multiply by the largest candidate weight (at least 1)
    /// when it is not 1.
    fn boost_score(score: f64, matches: &[CandidateMatch]) -> f64 {
        let max_weight = matches.iter().fold(1.0f64, |max, m| {
            let weight = match m.weight {
                ScoreWeight::Zero => 0.0,
                ScoreWeight::One => 1.0,
            };
            if weight > max { weight } else { max }
        });
        if max_weight == 1.0 || (max_weight - 1.0).abs() < 1e-9 {
            score
        } else {
            score * max_weight
        }
    }
}

impl Shard {
    /// Go scoreFile: atom count, best line score, in-file ordering, then the
    /// repository rank and document order tiebreakers.
    pub(crate) fn score_file(
        &self,
        file: &mut FileMatch,
        doc: DocId,
        tree: &MatchTree<'_>,
        known: &Known,
        opts: &SearchOptions,
    ) {
        let atoms = tree.atom_count(known);
        if atoms > 0 {
            file.add_score(
                "atom",
                (1.0 - 1.0 / atoms as f64) * SCORE_FACTOR_ATOM_MATCH,
                RawScore::Raw(atoms as f64),
                opts.debug_score,
            );
        }

        let mut max_file_score = 0.0f64;
        match &mut file.matches {
            Matches::Lines(lines) => {
                let count = lines.len() as f64;
                for (i, line) in lines.iter_mut().enumerate() {
                    if max_file_score < line.score {
                        max_file_score = line.score;
                    }
                    // Order by position in the file.
                    line.score += SCORE_LINE_ORDER_FACTOR * (1.0 - (i as f64 / count));
                }
            }
            Matches::Chunks(chunks) => {
                let count = chunks.len() as f64;
                for (i, chunk) in chunks.iter_mut().enumerate() {
                    if max_file_score < chunk.score {
                        max_file_score = chunk.score;
                    }
                    chunk.score += SCORE_LINE_ORDER_FACTOR * (1.0 - (i as f64 / count));
                }
            }
        }

        file.add_score(
            "fragment",
            max_file_score,
            RawScore::Unrecorded,
            opts.debug_score,
        );

        // Truncate so the tiebreakers below cannot overlap the score.
        file.score = file.score.trunc();

        let repo_rank = self.doc_repo(doc).repository().rank.0;
        let boundaries = f64::from(self.num_docs()) + 1.0;
        let doc_order = 1.0 - f64::from(doc.0) / boundaries;

        if opts.debug_score == DebugScore::Record {
            let detail = file
                .debug
                .strip_suffix(", ")
                .unwrap_or(&file.debug)
                .to_owned();
            file.debug = format!(
                "score: {} (repo-rank: {}, file-rank: {:.2}) <- {}",
                file.score as i64, repo_rank, doc_order, detail
            );
        }

        file.score = SCORE_OFFSET * file.score
            + SCORE_REPO_RANK_FACTOR * f64::from(repo_rank)
            + SCORE_FILE_ORDER_FACTOR * doc_order;
    }

    /// Go scoreFileBM25: BM25 over all candidates of the file, with a
    /// constant idf.
    pub(crate) fn score_file_bm25(
        &self,
        file: &mut FileMatch,
        doc: DocId,
        matches: &[CandidateMatch],
        content: &mut ContentProvider<'_>,
        opts: &SearchOptions,
    ) {
        let priority = self.file_priority(doc, &file.file_name);
        let frequencies = content.term_frequencies(matches, priority);

        let num_docs = self.num_docs();
        let mut average_length = match opts.bm25_average_file_length {
            Bm25FileLength::Average(length) if length > 0.0 => length,
            Bm25FileLength::Average(_) | Bm25FileLength::ShardAverage => {
                f64::from(self.content_start(DocId(num_docs)).0) / f64::from(num_docs)
            }
        };
        // Guard against a division by zero.
        if average_length == 0.0 {
            average_length += 1.0;
        }

        let file_length = f64::from(self.content_len(doc));
        let length_ratio = file_length / average_length;

        let (bm25, sum_tf) = ContentProvider::sum_tf_scores(length_ratio, &frequencies);
        let score = ContentProvider::boost_score(bm25, matches);
        let boosted = score != bm25;
        file.score = score;

        if opts.debug_score == DebugScore::Record {
            file.debug = format!(
                "bm25-score: {:.2} (low-priority: {}) <- sum-termFrequencies: {}, length-ratio: {:.2}",
                score,
                priority == CategoryPriority::Low,
                sum_tf,
                length_ratio
            );
            if boosted {
                file.debug.push_str(" (boosted)");
            }
        }
    }

    /// Go isLowPriority: the stored category's priority, or for older shards
    /// without categories, enry's test/vendor check on the file name.
    fn file_priority(&self, doc: DocId, name: &FileName) -> CategoryPriority {
        match self.category(doc) {
            StoredCategory::Known(category) => category.priority(),
            StoredCategory::Missing => {
                let path = String::from_utf8_lossy(name.as_bytes());
                let traits = zoekt_lang::PathTraits::of(&path);
                if traits.test() == zoekt_lang::TestFile::Test
                    || traits.vendoring() == zoekt_lang::Vendoring::Vendored
                {
                    CategoryPriority::Low
                } else {
                    CategoryPriority::Normal
                }
            }
        }
    }
}

impl SymbolKind {
    /// Go scoreSymbolKind: a boost for the symbol's kind, specialized per
    /// language (go-enry language names, ctags kinds).
    pub(crate) fn score(self, language: &str, file_name: &[u8], symbol: &[u8]) -> f64 {
        use SymbolKind as K;

        // Generic ranking, overridden per language below.
        let mut factor = match self {
            K::Type => 8.0, // scip-ctags regression workaround
            K::Class => 10.0,
            K::Struct => 9.5,
            K::Enum => 9.0,
            K::Interface => 8.0,
            K::Function | K::Method => 7.0,
            K::Field => 5.5,
            K::Constant => 5.0,
            K::Variable => 4.0,
            _ => 1.0,
        };

        match language {
            "Java" | "java" => match self {
                K::Class => factor = 10.0,
                K::Enum => factor = 9.0,
                K::Interface => factor = 8.0,
                K::Method => factor = 7.0,
                K::Field => factor = 6.0,
                K::EnumConstant => factor = 5.0,
                _ => {}
            },
            "Kotlin" | "kotlin" => match self {
                K::Class => factor = 10.0,
                K::Interface => factor = 9.0,
                K::Method => factor = 8.0,
                K::TypeAlias => factor = 7.0,
                K::Constant => factor = 6.0,
                K::Variable => factor = 5.0,
                _ => {}
            },
            "Go" | "go" => {
                match self {
                    K::Type => factor = 9.0,
                    K::Interface => factor = 10.0,
                    K::Struct => factor = 9.0,
                    K::TypeAlias => factor = 9.0,
                    K::MethodSpec => factor = 8.5,
                    K::Method | K::Function => factor = 8.0,
                    K::Field => factor = 7.0,
                    K::Constant => factor = 6.0,
                    K::Variable => factor = 5.0,
                    _ => {}
                }

                // Boost exported Go symbols (token.IsExported).
                let first = match symbol.utf8_chunks().next() {
                    Some(chunk) => chunk
                        .valid()
                        .chars()
                        .next()
                        .unwrap_or(char::REPLACEMENT_CHARACTER),
                    None => char::REPLACEMENT_CHARACTER,
                };
                if zoekt_query::Rune::from(first).case() == zoekt_query::RuneCase::Upper {
                    factor += 0.5;
                }

                if file_name.ends_with(b"_test.go") {
                    factor *= 0.8;
                }
            }
            "C++" | "c++" => match self {
                K::Class => factor = 10.0,
                K::Enum => factor = 9.0,
                K::Function => factor = 8.0,
                K::Struct => factor = 7.0,
                K::Union => factor = 6.0,
                K::TypeAlias => factor = 5.0,
                K::Field => factor = 4.0,
                K::Variable => factor = 3.0,
                _ => {}
            },
            "Scala" | "scala" => match self {
                K::Class => factor = 10.0,
                K::Interface => factor = 9.0,
                K::Object => factor = 8.0,
                K::Function => factor = 7.0,
                K::Type => factor = 6.0,
                K::Variable => factor = 5.0,
                K::Package => factor = 4.0,
                _ => {}
            },
            "Python" | "python" => match self {
                K::Class => factor = 10.0,
                K::Function | K::Method => factor = 8.0,
                K::Field => factor = 4.0,
                K::Variable => factor = 3.0,
                K::Local => factor = 2.0,
                _ => {}
            },
            "Ruby" | "ruby" => match self {
                K::Class => factor = 10.0,
                K::Method => factor = 9.0,
                K::MethodAlias => factor = 8.0,
                K::Module => factor = 7.0,
                K::SingletonMethod => factor = 6.0,
                K::Constant => factor = 5.0,
                K::Accessor => factor = 4.0,
                _ => {}
            },
            "PHP" | "php" => match self {
                K::Class => factor = 10.0,
                K::Interface => factor = 9.0,
                K::Function => factor = 8.0,
                K::Trait => factor = 7.0,
                K::Define => factor = 6.0,
                K::Namespace => factor = 5.0,
                K::MethodAlias => factor = 4.0,
                K::Variable => factor = 3.0,
                K::Local => factor = 3.0,
                _ => {}
            },
            "GraphQL" | "graphql" => {
                if self == K::Type {
                    factor = 10.0;
                }
            }
            "Markdown" | "markdown" => match self {
                // Headers are a good signal in docs, but rank below code.
                K::Chapter => factor = 4.0,
                K::Section => factor = 3.0,
                K::Subsection => factor = 2.0,
                _ => {}
            },
            _ => {}
        }

        factor * SCORE_KIND_MATCH
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::context::SearchContext;
    use crate::corpus::RuneOffset;
    use crate::document::{Document, DocumentContent, DocumentSymbol, Indexability, ShardDocument};
    use crate::eval::candidate::{SectionIndex, SubstrPattern};
    use crate::go_vec::GoVec;
    use crate::metadata::ShardId;
    use crate::position::{ByteLen, ByteOffset};
    use crate::repository::{
        BranchName, CommitId, Rank, RepoName, Repository, RepositoryBranch, SubRepoPath,
    };
    use crate::shard::file::IndexFile;
    use crate::shard::shard_builder::ShardBuilder;
    use crate::time::Timestamp;

    /// A loaded shard of repository "repo" (rank 3) holding the given
    /// (name, content, symbols) documents in order; each symbol is a
    /// (start, end, kind) byte section of the content.
    #[allow(clippy::type_complexity)]
    fn shard(documents: &[(&str, &str, &[(u32, u32, &str)])]) -> (tempfile::TempDir, Shard) {
        let repository = Repository {
            id: zoekt_query::RepoId::from(7),
            name: RepoName("repo".to_owned()),
            branches: GoVec(vec![RepositoryBranch {
                name: BranchName("main".to_owned()),
                version: CommitId("abc123".to_owned()),
            }]),
            rank: Rank(3),
            ..Repository::default()
        };
        let mut builder = ShardBuilder::new(
            repository,
            Timestamp::default(),
            ShardId("shard".to_owned()),
        )
        .unwrap();
        for (name, content, symbols) in documents {
            let document = Document {
                name: FileName::from(name.as_bytes().to_vec()),
                sub_repo_path: SubRepoPath::default(),
                branches: vec![BranchName("main".to_owned())],
                content: DocumentContent::Bytes(content.as_bytes().to_vec()),
            };
            let mut document = ShardDocument::classify(document, Indexability::Indexable);
            document.symbols = symbols
                .iter()
                .map(|&(start, end, kind)| DocumentSymbol {
                    section: ByteSection {
                        start: ByteOffset(start),
                        end: ByteOffset(end),
                    },
                    symbol: Symbol {
                        sym: content[start as usize..end as usize].to_owned(),
                        kind: kind.to_owned(),
                        ..Symbol::default()
                    },
                })
                .collect();
            builder.add(document).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("repo_v16.00000.zoekt");
        builder
            .write(std::fs::File::create(&path).unwrap())
            .unwrap();
        let shard = Shard::load(IndexFile::open(&path).unwrap()).unwrap();
        (dir, shard)
    }

    fn candidate(corpus: MatchSite, offset: u32, len: u32) -> CandidateMatch {
        CandidateMatch {
            source: MatchSource::Regexp,
            corpus,
            rune_offset: RuneOffset(offset),
            byte_offset: ByteOffset(offset),
            len: ByteLen(len),
            symbol: SectionOverlap::Outside,
            weight: ScoreWeight::One,
        }
    }

    fn debug_opts() -> SearchOptions {
        SearchOptions {
            debug_score: DebugScore::Record,
            ..SearchOptions::default()
        }
    }

    fn search(shard: &Shard, query: &str, opts: &SearchOptions) -> crate::result::SearchResult {
        let q: zoekt_query::Q = query.parse().unwrap();
        shard
            .search(&SearchContext::background(), &q, opts)
            .unwrap()
    }

    /// "package a\n\nfunc Foo() {}\n" with the function symbol Foo at 16..19.
    const GO_FUNC: &str = "package a\n\nfunc Foo() {}\n";

    #[test]
    fn whole_word_match_scores_a_word_match() {
        let (_dir, shard) = shard(&[("a.txt", "beta needle\n", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (score, symbols) = provider.score_line(
            &[candidate(MatchSite::Content, 5, 6)],
            "",
            MatchLine::Content(LineNumber(1)),
            &debug_opts(),
        );
        assert_eq!(
            score,
            LineScore {
                score: 500.0,
                debug: "score:500.00 <- WordMatch:500.00".to_owned(),
            }
        );
        assert!(symbols.is_empty());
    }

    #[test]
    fn match_with_one_word_boundary_scores_a_partial_word_match() {
        let (_dir, shard) = shard(&[("a.txt", "beta needles\n", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (score, _) = provider.score_line(
            &[candidate(MatchSite::Content, 5, 6)],
            "",
            MatchLine::Content(LineNumber(1)),
            &debug_opts(),
        );
        assert_eq!(score.score, 50.0);
        assert_eq!(score.debug, "score:50.00 <- PartialWordMatch:50.00");
    }

    #[test]
    fn match_inside_a_word_scores_nothing() {
        let (_dir, shard) = shard(&[("a.txt", "xneedlex\n", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (score, _) = provider.score_line(
            &[candidate(MatchSite::Content, 1, 6)],
            "",
            MatchLine::Content(LineNumber(1)),
            &debug_opts(),
        );
        assert_eq!(score.score, 0.0);
        assert_eq!(score.debug, "score:0.00 <- ");
    }

    #[test]
    fn camel_case_hump_is_a_word_boundary() {
        let (_dir, shard) = shard(&[("a.txt", "fooBar", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (score, _) = provider.score_line(
            &[candidate(MatchSite::Content, 3, 3)],
            "",
            MatchLine::Content(LineNumber(1)),
            &SearchOptions::default(),
        );
        assert_eq!(score.score, 500.0);
        assert_eq!(score.debug, "");
    }

    #[test]
    fn line_score_is_the_best_candidate_score() {
        let (_dir, shard) = shard(&[("a.txt", "needles needle\n", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (score, _) = provider.score_line(
            &[
                candidate(MatchSite::Content, 0, 6),
                candidate(MatchSite::Content, 8, 6),
            ],
            "",
            MatchLine::Content(LineNumber(1)),
            &SearchOptions::default(),
        );
        assert_eq!(score.score, 500.0);
    }

    #[test]
    fn zero_weight_candidate_scores_nothing() {
        let (_dir, shard) = shard(&[("a.txt", "beta needle\n", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (score, _) = provider.score_line(
            &[CandidateMatch {
                weight: ScoreWeight::Zero,
                ..candidate(MatchSite::Content, 5, 6)
            }],
            "",
            MatchLine::Content(LineNumber(1)),
            &SearchOptions::default(),
        );
        assert_eq!(score.score, 0.0);
    }

    #[test]
    fn file_name_match_of_the_whole_base_name_scores_base() {
        let (_dir, shard) = shard(&[("src/needle", "x", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (score, _) = provider.score_line(
            &[candidate(MatchSite::FileName, 4, 6)],
            "",
            MatchLine::FileName,
            &debug_opts(),
        );
        assert_eq!(score.score, 7500.0);
        assert_eq!(
            score.debug,
            "score:7500.00 <- WordMatch:500.00, Base:7000.00"
        );
    }

    #[test]
    fn file_name_match_at_one_base_name_edge_scores_edge_base() {
        let (_dir, shard) = shard(&[("src/main.needle", "x", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (score, _) = provider.score_line(
            &[candidate(MatchSite::FileName, 9, 6)],
            "",
            MatchLine::FileName,
            &debug_opts(),
        );
        assert_eq!(score.score, 6000.0);
        assert_eq!(
            score.debug,
            "score:6000.00 <- WordMatch:500.00, EdgeBase:5500.00"
        );
    }

    #[test]
    fn file_name_match_inside_the_base_name_scores_inner_base() {
        let (_dir, shard) = shard(&[("src/xneedlex.go", "x", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (score, _) = provider.score_line(
            &[candidate(MatchSite::FileName, 5, 6)],
            "",
            MatchLine::FileName,
            &SearchOptions::default(),
        );
        assert_eq!(score.score, 4000.0);
    }

    #[test]
    fn file_name_match_in_a_directory_scores_no_base_bonus() {
        let (_dir, shard) = shard(&[("needle/a.go", "x", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (score, _) = provider.score_line(
            &[candidate(MatchSite::FileName, 0, 6)],
            "",
            MatchLine::FileName,
            &SearchOptions::default(),
        );
        assert_eq!(score.score, 500.0);
    }

    #[test]
    fn symbol_candidate_scores_symbol_and_kind_and_reports_the_symbol() {
        let (_dir, shard) = shard(&[("a.go", GO_FUNC, &[(16, 19, "function")])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (score, symbols) = provider.score_line(
            &[CandidateMatch {
                symbol: SectionOverlap::Section(SectionIndex(0)),
                ..candidate(MatchSite::Content, 16, 3)
            }],
            "Go",
            MatchLine::Content(LineNumber(3)),
            &debug_opts(),
        );
        // Word match, whole symbol, exported Go function (8 + 0.5) * 100.
        assert_eq!(score.score, 500.0 + 7000.0 + 850.0);
        assert_eq!(
            score.debug,
            "score:8350.00 <- WordMatch:500.00, Symbol:7000.00, kind:Go:function:850.00"
        );
        assert_eq!(
            symbols,
            vec![SymbolInfo::Symbol(Symbol {
                sym: "Foo".to_owned(),
                kind: "function".to_owned(),
                parent: String::new(),
                parent_kind: String::new(),
            })]
        );
    }

    #[test]
    fn content_candidate_overlapping_a_symbol_scores_it_without_reporting_it() {
        let (_dir, shard) = shard(&[("a.go", GO_FUNC, &[(16, 19, "function")])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (score, symbols) = provider.score_line(
            &[candidate(MatchSite::Content, 16, 3)],
            "Go",
            MatchLine::Content(LineNumber(3)),
            &SearchOptions::default(),
        );
        assert_eq!(score.score, 8350.0);
        assert!(symbols.is_empty());
    }

    #[test]
    fn match_at_one_symbol_edge_scores_edge_symbol() {
        let (_dir, shard) = shard(&[("a.go", GO_FUNC, &[(16, 19, "function")])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (score, _) = provider.score_line(
            &[candidate(MatchSite::Content, 16, 2)],
            "Go",
            MatchLine::Content(LineNumber(3)),
            &SearchOptions::default(),
        );
        assert_eq!(score.score, 50.0 + 5500.0 + 850.0);
    }

    #[test]
    fn match_inside_a_symbol_scores_overlap_symbol() {
        let (_dir, shard) = shard(&[("a.go", GO_FUNC, &[(16, 19, "function")])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (score, _) = provider.score_line(
            &[candidate(MatchSite::Content, 17, 1)],
            "Go",
            MatchLine::Content(LineNumber(3)),
            &SearchOptions::default(),
        );
        assert_eq!(score.score, 50.0 + 4000.0 + 850.0);
    }

    #[test]
    fn find_symbol_returns_the_overlapped_section_without_its_text() {
        let (_dir, shard) = shard(&[("a.go", GO_FUNC, &[(16, 19, "function")])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        assert_eq!(
            provider.find_symbol(&candidate(MatchSite::Content, 17, 4)),
            SymbolLookup::Found {
                section: ByteSection {
                    start: ByteOffset(16),
                    end: ByteOffset(19),
                },
                symbol: SymbolInfo::Symbol(Symbol {
                    sym: String::new(),
                    kind: "function".to_owned(),
                    parent: String::new(),
                    parent_kind: String::new(),
                }),
            }
        );
    }

    #[test]
    fn find_symbol_outside_sections_or_in_file_names_is_outside() {
        let (_dir, shard) = shard(&[("a.go", GO_FUNC, &[(16, 19, "function")])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        assert_eq!(
            provider.find_symbol(&candidate(MatchSite::Content, 0, 7)),
            SymbolLookup::Outside
        );
        assert_eq!(
            provider.find_symbol(&CandidateMatch {
                symbol: SectionOverlap::Section(SectionIndex(0)),
                ..candidate(MatchSite::FileName, 0, 1)
            }),
            SymbolLookup::Outside
        );
    }

    #[test]
    fn find_symbol_uses_the_symbols_of_the_current_document() {
        let (_dir, shard) = shard(&[
            ("a.go", GO_FUNC, &[(16, 19, "function")]),
            ("b.go", "type T struct{}\n", &[(5, 6, "struct")]),
        ]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(1));
        let SymbolLookup::Found { section, symbol } =
            provider.find_symbol(&candidate(MatchSite::Content, 5, 1))
        else {
            panic!("T is a symbol");
        };
        assert_eq!(section.start, ByteOffset(5));
        let SymbolInfo::Symbol(symbol) = symbol else {
            panic!("T has symbol data");
        };
        assert_eq!(symbol.kind, "struct");
    }

    #[test]
    fn chunk_score_is_its_best_line() {
        let (_dir, shard) = shard(&[("a.txt", "a\nneedles\nb\nneedle\n", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (score, symbols) = provider.score_chunk(
            &[
                candidate(MatchSite::Content, 2, 6),
                candidate(MatchSite::Content, 12, 6),
            ],
            "",
            &debug_opts(),
        );
        assert_eq!(
            score,
            ChunkScore {
                score: 500.0,
                debug: "score:500.00 <- WordMatch:500.00, (line: 4)".to_owned(),
                best_line: LineNumber(4),
            }
        );
        assert!(symbols.is_empty());
    }

    #[test]
    fn chunk_scoring_nothing_reports_its_first_line() {
        let (_dir, shard) = shard(&[("a.txt", "a\nxneedlex\nxneedlex\n", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (score, _) = provider.score_chunk(
            &[
                candidate(MatchSite::Content, 3, 6),
                candidate(MatchSite::Content, 12, 6),
            ],
            "",
            &SearchOptions::default(),
        );
        assert_eq!(score.score, 0.0);
        assert_eq!(score.best_line, LineNumber(2));
        assert_eq!(score.debug, "");
    }

    #[test]
    fn chunk_symbol_info_lines_up_with_its_candidates() {
        let content = "x\nfunc Foo() {}\n";
        let (_dir, shard) = shard(&[("a.go", content, &[(7, 10, "function")])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let (_, symbols) = provider.score_chunk(
            &[
                candidate(MatchSite::Content, 0, 1),
                CandidateMatch {
                    symbol: SectionOverlap::Section(SectionIndex(0)),
                    ..candidate(MatchSite::Content, 7, 3)
                },
            ],
            "Go",
            &SearchOptions::default(),
        );
        assert_eq!(symbols.len(), 2);
        assert_eq!(symbols[0], SymbolInfo::NoSymbol);
        let SymbolInfo::Symbol(foo) = &symbols[1] else {
            panic!("the second candidate is the symbol Foo");
        };
        assert_eq!(foo.sym, "Foo");
    }

    #[test]
    fn term_frequencies_count_each_lowered_pattern() {
        let (_dir, shard) = shard(&[("a.txt", "Needle needle x\n", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let pattern = Arc::new(SubstrPattern::new("NEEDLE", zoekt_query::Case::Insensitive));
        let frequencies = provider.term_frequencies(
            &[
                CandidateMatch {
                    source: MatchSource::Substring(pattern.clone()),
                    ..candidate(MatchSite::Content, 0, 6)
                },
                CandidateMatch {
                    source: MatchSource::Substring(pattern),
                    ..candidate(MatchSite::Content, 7, 6)
                },
                candidate(MatchSite::Content, 14, 1),
            ],
            CategoryPriority::Normal,
        );
        assert_eq!(
            frequencies,
            HashMap::from([(b"needle".to_vec(), 2), (Vec::new(), 1)])
        );
    }

    #[test]
    fn file_name_and_symbol_matches_count_five_times() {
        let (_dir, shard) = shard(&[("a.go", GO_FUNC, &[(16, 19, "function")])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let foo = Arc::new(SubstrPattern::new("foo", zoekt_query::Case::Insensitive));
        let go = Arc::new(SubstrPattern::new("go", zoekt_query::Case::Insensitive));
        let frequencies = provider.term_frequencies(
            &[
                CandidateMatch {
                    source: MatchSource::Substring(go),
                    ..candidate(MatchSite::FileName, 2, 2)
                },
                CandidateMatch {
                    source: MatchSource::Substring(foo.clone()),
                    symbol: SectionOverlap::Section(SectionIndex(0)),
                    ..candidate(MatchSite::Content, 16, 3)
                },
                CandidateMatch {
                    source: MatchSource::Substring(foo),
                    ..candidate(MatchSite::Content, 17, 1)
                },
            ],
            CategoryPriority::Normal,
        );
        assert_eq!(
            frequencies,
            HashMap::from([(b"go".to_vec(), 5), (b"foo".to_vec(), 10)])
        );
    }

    #[test]
    fn low_priority_files_divide_term_frequencies_by_five() {
        let (_dir, shard) = shard(&[("a.txt", "needle needle needle\n", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let pattern = Arc::new(SubstrPattern::new("needle", zoekt_query::Case::Sensitive));
        let needle = |offset| CandidateMatch {
            source: MatchSource::Substring(pattern.clone()),
            ..candidate(MatchSite::Content, offset, 6)
        };
        let all = [needle(0), needle(7), needle(14)];
        assert_eq!(
            provider.term_frequencies(&all, CategoryPriority::Low),
            HashMap::from([(b"needle".to_vec(), 0)])
        );
        let name = CandidateMatch {
            source: MatchSource::Substring(pattern.clone()),
            ..candidate(MatchSite::FileName, 0, 1)
        };
        assert_eq!(
            provider.term_frequencies(&[name.clone(), name, needle(0)], CategoryPriority::Low),
            HashMap::from([(b"needle".to_vec(), 2)])
        );
    }

    #[test]
    fn bm25_line_score_uses_the_line_length() {
        let (_dir, shard) = shard(&[("a.txt", "alpha\nbeta needle\n", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let opts = SearchOptions {
            scoring: Scoring::Bm25,
            debug_score: DebugScore::Record,
            ..SearchOptions::default()
        };
        let (score, symbols) = provider.score_line(
            &[candidate(MatchSite::Content, 11, 6)],
            "",
            MatchLine::Content(LineNumber(2)),
            &opts,
        );
        // Line length 12: tf 1 gives 2.2 / (1.2 * (0.25 + 0.75 * 0.12) + 1).
        assert!((score.score - 1.5625).abs() < 1e-12, "{}", score.score);
        assert_eq!(score.debug, "tfScore:1.56, ");
        assert!(symbols.is_empty());
    }

    #[test]
    fn bm25_line_score_saturates_with_repeated_terms() {
        let (_dir, shard) = shard(&[("a.txt", "needle needle\n", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let pattern = Arc::new(SubstrPattern::new("needle", zoekt_query::Case::Sensitive));
        let opts = SearchOptions {
            scoring: Scoring::Bm25,
            ..SearchOptions::default()
        };
        let (score, _) = provider.score_line(
            &[
                CandidateMatch {
                    source: MatchSource::Substring(pattern.clone()),
                    ..candidate(MatchSite::Content, 0, 6)
                },
                CandidateMatch {
                    source: MatchSource::Substring(pattern),
                    ..candidate(MatchSite::Content, 7, 6)
                },
            ],
            "",
            MatchLine::Content(LineNumber(1)),
            &opts,
        );
        // Line length 14: tf 2 gives 4.4 / (1.2 * (0.25 + 0.75 * 0.14) + 2).
        let expected = 4.4 / (1.2 * (0.25 + 0.75 * 0.14) + 2.0);
        assert!((score.score - expected).abs() < 1e-12, "{}", score.score);
        assert_eq!(score.debug, "");
    }

    #[test]
    fn bm25_file_name_line_scores_zero() {
        let (_dir, shard) = shard(&[("needle.txt", "x\n", &[])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let opts = SearchOptions {
            scoring: Scoring::Bm25,
            debug_score: DebugScore::Record,
            ..SearchOptions::default()
        };
        let (score, symbols) = provider.score_line(
            &[candidate(MatchSite::FileName, 0, 6)],
            "",
            MatchLine::FileName,
            &opts,
        );
        assert_eq!(score.score, 0.0);
        assert_eq!(score.debug, "tfScore:0.00, ");
        assert!(symbols.is_empty());
    }

    #[test]
    fn bm25_line_reports_symbols_of_symbol_candidates() {
        let (_dir, shard) = shard(&[("a.go", GO_FUNC, &[(16, 19, "function")])]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let opts = SearchOptions {
            scoring: Scoring::Bm25,
            ..SearchOptions::default()
        };
        let (score, symbols) = provider.score_line(
            &[CandidateMatch {
                symbol: SectionOverlap::Section(SectionIndex(0)),
                ..candidate(MatchSite::Content, 16, 3)
            }],
            "Go",
            MatchLine::Content(LineNumber(3)),
            &opts,
        );
        // A symbol match counts 5 times on a 14-byte line.
        let expected = 2.2 * 5.0 / (1.2 * (0.25 + 0.75 * 0.14) + 5.0);
        assert!((score.score - expected).abs() < 1e-12, "{}", score.score);
        assert_eq!(
            symbols,
            vec![SymbolInfo::Symbol(Symbol {
                sym: "Foo".to_owned(),
                kind: "function".to_owned(),
                parent: String::new(),
                parent_kind: String::new(),
            })]
        );
    }

    #[test]
    fn file_score_combines_fragment_repo_rank_and_doc_order() {
        let (_dir, shard) = shard(&[("a.txt", "a needle here\n", &[])]);
        let result = search(&shard, "needle", &debug_opts());
        let file = &result.files.0[0];
        // 500 for the word match, 100 per rank point, 10 for the first doc.
        assert_eq!(file.score, 500.0 * 10_000_000.0 + 300.0 + 10.0);
        assert_eq!(
            file.debug,
            "score: 500 (repo-rank: 3, file-rank: 1.00) <- fragment:500.00"
        );
    }

    #[test]
    fn file_score_rewards_matching_several_atoms() {
        let (_dir, shard) = shard(&[("a.txt", "a needle here\n", &[])]);
        let result = search(&shard, "needle here", &debug_opts());
        let file = &result.files.0[0];
        assert_eq!(file.score, 700.0 * 10_000_000.0 + 300.0 + 10.0);
        assert_eq!(
            file.debug,
            "score: 700 (repo-rank: 3, file-rank: 1.00) <- atom(2):200.00, fragment:500.00"
        );
    }

    #[test]
    fn later_documents_score_lower_on_ties() {
        let (_dir, shard) = shard(&[("a.txt", "needle\n", &[]), ("b.txt", "needle\n", &[])]);
        let result = search(&shard, "needle", &SearchOptions::default());
        let scores: Vec<(Vec<u8>, f64)> = result
            .files
            .0
            .iter()
            .map(|f| (f.file_name.as_bytes().to_vec(), f.score))
            .collect();
        assert_eq!(
            scores,
            vec![
                (b"a.txt".to_vec(), 5_000_000_000.0 + 300.0 + 10.0),
                (
                    b"b.txt".to_vec(),
                    5_000_000_000.0 + 300.0 + 10.0 * (1.0 - 1.0 / 3.0)
                ),
            ]
        );
    }

    #[test]
    fn earlier_lines_get_a_line_order_bonus() {
        let (_dir, shard) = shard(&[("a.txt", "needle\nx\nneedle\n", &[])]);
        let result = search(&shard, "needle", &SearchOptions::default());
        let Matches::Lines(lines) = &result.files.0[0].matches else {
            panic!("line matches were requested");
        };
        let scores: Vec<(u32, f64)> = lines.iter().map(|l| (l.line_number.0, l.score)).collect();
        assert_eq!(scores, vec![(1, 501.0), (3, 500.5)]);
    }

    #[test]
    fn bm25_file_score_of_an_average_length_file() {
        let (_dir, shard) = shard(&[("a.txt", "a needle here\n", &[])]);
        let opts = SearchOptions {
            scoring: Scoring::Bm25,
            debug_score: DebugScore::Record,
            ..SearchOptions::default()
        };
        let file = &search(&shard, "needle", &opts).files.0[0];
        assert_eq!(file.score, 1.0);
        assert_eq!(
            file.debug,
            "bm25-score: 1.00 (low-priority: false) <- sum-termFrequencies: 1, length-ratio: 1.00"
        );
    }

    #[test]
    fn bm25_file_score_uses_the_requested_average_length() {
        let (_dir, shard) = shard(&[("a.txt", "a needle here\n", &[])]);
        let opts = SearchOptions {
            scoring: Scoring::Bm25,
            bm25_average_file_length: Bm25FileLength::Average(28.0),
            ..SearchOptions::default()
        };
        let file = &search(&shard, "needle", &opts).files.0[0];
        assert!((file.score - 2.2 / 1.75).abs() < 1e-12, "{}", file.score);
    }

    #[test]
    fn bm25_file_score_of_a_low_priority_file_drops_rare_terms() {
        let (_dir, shard) = shard(&[("a_test.go", "package a\n\nvar needle = 1\n", &[])]);
        let opts = SearchOptions {
            scoring: Scoring::Bm25,
            debug_score: DebugScore::Record,
            ..SearchOptions::default()
        };
        let result = search(&shard, "needle", &opts);
        let file = &result.files.0[0];
        assert_eq!(file.score, 0.0);
        assert_eq!(
            file.debug,
            "bm25-score: 0.00 (low-priority: true) <- sum-termFrequencies: 0, length-ratio: 1.00"
        );
    }

    #[test]
    fn generic_symbol_kinds_rank_classes_first() {
        let cases = [
            (SymbolKind::Class, 1000.0),
            (SymbolKind::Struct, 950.0),
            (SymbolKind::Enum, 900.0),
            (SymbolKind::Interface, 800.0),
            (SymbolKind::Type, 800.0),
            (SymbolKind::Function, 700.0),
            (SymbolKind::Method, 700.0),
            (SymbolKind::Field, 550.0),
            (SymbolKind::Constant, 500.0),
            (SymbolKind::Variable, 400.0),
            (SymbolKind::Other, 100.0),
            (SymbolKind::Chapter, 100.0),
        ];
        for (kind, score) in cases {
            assert_eq!(kind.score("Rust", b"a.rs", b"x"), score, "{kind:?}");
        }
    }

    #[test]
    fn language_specific_symbol_kinds_override_the_generic_rank() {
        let cases = [
            ("Java", SymbolKind::Field, 600.0),
            ("java", SymbolKind::EnumConstant, 500.0),
            ("Kotlin", SymbolKind::Interface, 900.0),
            ("Kotlin", SymbolKind::TypeAlias, 700.0),
            ("C++", SymbolKind::Struct, 700.0),
            ("c++", SymbolKind::Union, 600.0),
            ("Scala", SymbolKind::Object, 800.0),
            ("Scala", SymbolKind::Package, 400.0),
            ("Python", SymbolKind::Method, 800.0),
            ("python", SymbolKind::Local, 200.0),
            ("Ruby", SymbolKind::Module, 700.0),
            ("Ruby", SymbolKind::SingletonMethod, 600.0),
            ("PHP", SymbolKind::Trait, 700.0),
            ("php", SymbolKind::Local, 300.0),
            ("GraphQL", SymbolKind::Type, 1000.0),
            ("Markdown", SymbolKind::Chapter, 400.0),
            ("markdown", SymbolKind::Subsection, 200.0),
            ("Markdown", SymbolKind::Class, 1000.0),
        ];
        for (language, kind, score) in cases {
            assert_eq!(
                kind.score(language, b"file", b"x"),
                score,
                "{language} {kind:?}"
            );
        }
    }

    #[test]
    fn go_symbol_kinds_boost_exported_names() {
        assert_eq!(SymbolKind::Function.score("Go", b"a.go", b"foo"), 800.0);
        assert_eq!(SymbolKind::Function.score("Go", b"a.go", b"Foo"), 850.0);
        assert_eq!(
            SymbolKind::Interface.score("go", b"a.go", b"Reader"),
            1050.0
        );
        assert_eq!(SymbolKind::Other.score("Go", b"a.go", b"x"), 100.0);
        assert_eq!(
            SymbolKind::Other.score("Go", b"a.go", "Ünicode".as_bytes()),
            150.0
        );
    }

    #[test]
    fn go_symbols_in_test_files_rank_lower() {
        let score = SymbolKind::Function.score("Go", b"pkg/a_test.go", b"Foo");
        assert!((score - 8.5 * 0.8 * 100.0).abs() < 1e-9, "{score}");
    }

    #[test]
    fn go_symbol_with_invalid_utf8_name_is_not_exported() {
        assert_eq!(SymbolKind::Variable.score("Go", b"a.go", b"\xffX"), 500.0);
        assert_eq!(SymbolKind::Variable.score("Go", b"a.go", b""), 500.0);
    }
}
