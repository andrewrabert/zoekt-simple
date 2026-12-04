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
