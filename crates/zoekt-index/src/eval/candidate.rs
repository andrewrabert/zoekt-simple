//! Go candidateMatch and its substring pattern (index/matchiter.go,
//! eval.go sortByOffsetSlice, matchtree.go breakOnNewlines, bits.go
//! toLower / caseFoldingEqualsRunes / hasEnoughRunes).

use std::cmp::Ordering;
use std::sync::Arc;

use crate::corpus::RuneOffset;
use crate::eval::error::CorruptIndex;
use crate::eval::sections::SectionOverlap;
use crate::file_match::MatchSite;
use crate::go_utf8::GoRunes;
use crate::position::{ByteLen, ByteOffset};

/// A substring pattern: the bytes to look for, their lowercase form (the
/// BM25 term and the rune extent for case-insensitive comparison) and the
/// case mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SubstrPattern {
    bytes: Vec<u8>,
    lowered: Vec<u8>,
    case: zoekt_query::Case,
}

/// Index of a symbol section within a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct SectionIndex(pub(crate) u32);

/// Go candidateMatch.scoreWeight: 0 on the filename fallback candidate, 1 on
/// every candidate a match tree produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScoreWeight {
    Zero,
    One,
}

/// The outcome of comparing a substring pattern at one offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubstrAt {
    Match(ByteLen),
    Mismatch,
}

/// Where a candidate came from: a substring tree (with its pattern) or a
/// regexp-like tree (regexp, word, symbol regexp), whose BM25 term is empty.
#[derive(Debug, Clone)]
pub(crate) enum MatchSource {
    Substring(Arc<SubstrPattern>),
    Regexp,
}

#[derive(Debug, Clone)]
pub(crate) struct CandidateMatch {
    pub(crate) source: MatchSource,
    pub(crate) corpus: MatchSite,
    pub(crate) rune_offset: RuneOffset,
    pub(crate) byte_offset: ByteOffset,
    pub(crate) len: ByteLen,
    pub(crate) symbol: SectionOverlap,
    pub(crate) weight: ScoreWeight,
}

/// Result of Go's caseFoldingEqualsRunes, folded with its truncation flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FoldMatch {
    Match(usize),
    Mismatch,
    Truncated,
}

impl SubstrPattern {
    pub(crate) fn new(pattern: &str, case: zoekt_query::Case) -> SubstrPattern {
        let mut lowered = Vec::with_capacity(pattern.len());
        let mut buf = [0u8; 4];
        for c in pattern.chars() {
            let lower = u32::from(zoekt_query::Rune::from(c).to_lower());
            let lower = char::from_u32(lower).unwrap_or(char::REPLACEMENT_CHARACTER);
            lowered.extend_from_slice(lower.encode_utf8(&mut buf).as_bytes());
        }
        SubstrPattern {
            bytes: pattern.as_bytes().to_vec(),
            lowered,
            case,
        }
    }

    /// The pattern of Go's filename fallback candidate: the name itself, not
    /// lowered, case-insensitive.
    pub(crate) fn file_name(name: &[u8]) -> SubstrPattern {
        SubstrPattern {
            bytes: name.to_vec(),
            lowered: name.to_vec(),
            case: zoekt_query::Case::Insensitive,
        }
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The BM25 term (Go substrLowered).
    pub(crate) fn term(&self) -> &[u8] {
        &self.lowered
    }

    pub(crate) fn case(&self) -> zoekt_query::Case {
        self.case
    }

    pub(crate) fn rune_count(&self) -> u32 {
        GoRunes::from(self.bytes.as_slice()).count() as u32
    }

    /// Go candidateMatch.matchContent: compare the pattern with the corpus at
    /// offset. A match reports its byte length in the corpus.
    pub(crate) fn match_at(
        &self,
        content: &[u8],
        offset: ByteOffset,
        corpus: MatchSite,
    ) -> Result<SubstrAt, CorruptIndex> {
        let size = ByteLen(content.len() as u32);
        if offset.0 as usize > content.len() {
            return Err(CorruptIndex::MatchPastEnd {
                corpus,
                offset,
                size,
            });
        }
        let start = offset.0 as usize;
        match self.case {
            zoekt_query::Case::Sensitive => {
                let end = start as u64 + self.bytes.len() as u64;
                if end > content.len() as u64 {
                    return Err(CorruptIndex::CaseSensitiveSpan {
                        corpus,
                        start: start as u64,
                        end,
                        size,
                    });
                }
                if content[start..start + self.bytes.len()] == self.bytes[..] {
                    Ok(SubstrAt::Match(ByteLen(self.bytes.len() as u32)))
                } else {
                    Ok(SubstrAt::Mismatch)
                }
            }
            zoekt_query::Case::Insensitive => match self.fold_match(&content[start..]) {
                FoldMatch::Truncated => Err(CorruptIndex::CaseInsensitiveTruncated {
                    corpus,
                    offset,
                    size,
                }),
                FoldMatch::Match(len) => Ok(SubstrAt::Match(ByteLen(len as u32))),
                FoldMatch::Mismatch => Ok(SubstrAt::Mismatch),
            },
        }
    }

    /// Go caseFoldingEqualsRunes(pattern, mixed, lowered): compare with
    /// Unicode simple folding. mixed may be longer than the pattern.
    fn fold_match(&self, mixed: &[u8]) -> FoldMatch {
        let pattern = &self.bytes;
        let lowered = &self.lowered;
        let (mut pi, mut mi) = (0usize, 0usize);
        // pi - lower_delta is the matching byte offset in the lowered pattern.
        let mut lower_delta: isize = 0;
        let mismatch = |pi: usize, lower_delta: isize, mi: usize| {
            let extent = &lowered[(pi as isize - lower_delta) as usize..];
            if SubstrPattern::has_enough_runes(&mixed[mi..], extent) {
                FoldMatch::Mismatch
            } else {
                FoldMatch::Truncated
            }
        };

        while pi < pattern.len() && mi < mixed.len() {
            let (pb, mb) = (pattern[pi], mixed[mi]);
            if (pb | mb) < 0x80 {
                if !pb.eq_ignore_ascii_case(&mb) {
                    return mismatch(pi, lower_delta, mi);
                }
                pi += 1;
                mi += 1;
                continue;
            }

            let (pr, psz) = SubstrPattern::decode_rune(&pattern[pi..]);
            // toLower produces valid UTF-8; the leading byte gives the width.
            let lsz: isize = match lowered[(pi as isize - lower_delta) as usize] {
                b if b >= 0xf0 => 4,
                b if b >= 0xe0 => 3,
                b if b >= 0xc0 => 2,
                _ => 1,
            };
            lower_delta += psz as isize - lsz;
            pi += psz;
            let (mr, msz) = SubstrPattern::decode_rune(&mixed[mi..]);
            mi += msz;

            let (mut pr, mut mr) = (zoekt_query::Rune::from(pr), zoekt_query::Rune::from(mr));
            if pr == mr {
                continue;
            }
            if pr > mr {
                std::mem::swap(&mut pr, &mut mr);
            }
            let folded = if u32::from(mr) <= 0xff {
                // Lowercasing is enough when both runes are in Latin-1.
                pr.to_lower()
            } else {
                // SimpleFold returns the next larger rune of the orbit, or
                // wraps to the smallest.
                let mut r = pr.simple_fold();
                while r > pr && r < mr {
                    r = r.simple_fold();
                }
                r
            };
            if folded != mr {
                return mismatch(pi, lower_delta, mi);
            }
        }

        if pi == pattern.len() {
            FoldMatch::Match(mi)
        } else {
            FoldMatch::Truncated
        }
    }

    /// Go hasEnoughRunes: whether mixed holds at least as many runes as
    /// pattern.
    fn has_enough_runes(mut mixed: &[u8], mut pattern: &[u8]) -> bool {
        if mixed.len() / 4 >= pattern.len() {
            return true;
        }
        while !pattern.is_empty() {
            if mixed.is_empty() {
                return false;
            }
            pattern = &pattern[SubstrPattern::decode_rune(pattern).1..];
            mixed = &mixed[SubstrPattern::decode_rune(mixed).1..];
        }
        true
    }

    /// Go utf8.DecodeRune: an invalid byte decodes to U+FFFD with width 1,
    /// empty input to U+FFFD with width 0.
    fn decode_rune(data: &[u8]) -> (char, usize) {
        match data.utf8_chunks().next() {
            Some(chunk) => match chunk.valid().chars().next() {
                Some(c) => (c, c.len_utf8()),
                None => (char::REPLACEMENT_CHARACTER, 1),
            },
            None => (char::REPLACEMENT_CHARACTER, 0),
        }
    }
}

impl CandidateMatch {
    pub(crate) fn end(&self) -> ByteOffset {
        ByteOffset(self.byte_offset.0.wrapping_add(self.len.0))
    }

    /// Go sortByOffsetSlice.Less as a comparator: filename matches first,
    /// then by offset, longer matches first at the same offset.
    pub(crate) fn offset_order(&self, other: &CandidateMatch) -> Ordering {
        match (self.corpus, other.corpus) {
            (MatchSite::FileName, MatchSite::Content) => Ordering::Less,
            (MatchSite::Content, MatchSite::FileName) => Ordering::Greater,
            _ => self
                .byte_offset
                .cmp(&other.byte_offset)
                .then_with(|| other.len.cmp(&self.len)),
        }
    }

    /// Go breakOnNewlines: split the match at every newline of text inside
    /// it, dropping empty pieces.
    pub(crate) fn split_on_newlines(&self, text: &[u8]) -> Vec<CandidateMatch> {
        let mut pieces = Vec::new();
        let mut piece = self.clone();
        let end = self.byte_offset.0.wrapping_add(self.len.0);
        for i in self.byte_offset.0..end {
            if text[i as usize] == b'\n' {
                piece.len = ByteLen(i - piece.byte_offset.0);
                if piece.len.0 != 0 {
                    pieces.push(piece);
                }
                piece = self.clone();
                piece.byte_offset = ByteOffset(i + 1);
            }
        }
        piece.len = ByteLen(end.wrapping_sub(piece.byte_offset.0));
        if piece.len.0 != 0 {
            pieces.push(piece);
        }
        pieces
    }
}
