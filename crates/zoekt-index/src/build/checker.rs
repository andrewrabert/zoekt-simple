//! Detects content that is probably not source text (Go index DocChecker).

use std::collections::HashSet;

use crate::document::{Indexability, SkipReason};
use crate::ngram::Ngram;

/// The trigram size.
const NGRAM_SIZE: usize = 3;

/// Go Options.TrigramMax: the maximum number of distinct trigrams per
/// document.
const TRIGRAM_MAX: usize = 20000;

/// Checks documents, reusing its trigram set between them.
#[derive(Debug, Default)]
pub(crate) struct DocChecker {
    trigrams: HashSet<Ngram>,
}

impl DocChecker {
    /// Empty content is indexable. Otherwise content is skipped when it is
    /// shorter than a trigram, contains a NUL byte, or has more distinct
    /// trigrams than TRIGRAM_MAX.
    pub(crate) fn check(&mut self, content: &[u8]) -> Indexability {
        if content.is_empty() {
            return Indexability::Indexable;
        }
        if content.len() < NGRAM_SIZE {
            return Indexability::Skipped(SkipReason::TooSmall);
        }
        if memchr::memchr(0, content).is_some() {
            return Indexability::Skipped(SkipReason::Binary);
        }
        // Only count when the upper bound on trigrams exceeds the limit.
        if content.len() - NGRAM_SIZE < TRIGRAM_MAX {
            return Indexability::Indexable;
        }

        self.trigrams.clear();
        let mut current = ['\0'; 3];
        let mut rest = content;
        while !rest.is_empty() {
            // Go utf8.DecodeRune: an invalid byte decodes to U+FFFD, width 1.
            let window = &rest[..rest.len().min(4)];
            let (rune, size) = match std::str::from_utf8(window) {
                Ok(text) => text
                    .chars()
                    .next()
                    .map_or((char::REPLACEMENT_CHARACTER, 1), |c| (c, c.len_utf8())),
                Err(error) if error.valid_up_to() > 0 => {
                    let c = std::str::from_utf8(&window[..error.valid_up_to()])
                        .ok()
                        .and_then(|text| text.chars().next())
                        .unwrap_or(char::REPLACEMENT_CHARACTER);
                    (c, c.len_utf8())
                }
                Err(_) => (char::REPLACEMENT_CHARACTER, 1),
            };
            rest = &rest[size..];
            current = [current[1], current[2], rune];
            if current[0] == '\0' {
                // Start of the file.
                continue;
            }
            self.trigrams.insert(Ngram::from(current));
            if self.trigrams.len() > TRIGRAM_MAX {
                return Indexability::Skipped(SkipReason::TooManyTrigrams);
            }
        }
        Indexability::Indexable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pseudo-random text over an alphabet of 36 letters and digits.
    fn varied_text(len: usize) -> Vec<u8> {
        let alphabet = b"abcdefghijklmnopqrstuvwxyz0123456789";
        let mut state: u32 = 1;
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                alphabet[(state >> 16) as usize % alphabet.len()]
            })
            .collect()
    }

    #[test]
    fn empty_content_is_indexable() {
        assert_eq!(DocChecker::default().check(b""), Indexability::Indexable);
    }

    #[test]
    fn content_shorter_than_a_trigram_is_too_small() {
        let mut checker = DocChecker::default();
        assert_eq!(
            checker.check(b"ab"),
            Indexability::Skipped(SkipReason::TooSmall)
        );
        assert_eq!(checker.check(b"abc"), Indexability::Indexable);
    }

    #[test]
    fn nul_bytes_mark_content_binary() {
        assert_eq!(
            DocChecker::default().check(b"abc\0def"),
            Indexability::Skipped(SkipReason::Binary)
        );
    }

    #[test]
    fn too_many_distinct_trigrams_are_skipped() {
        assert_eq!(
            DocChecker::default().check(&varied_text(60_000)),
            Indexability::Skipped(SkipReason::TooManyTrigrams)
        );
    }

    #[test]
    fn short_content_cannot_exceed_the_trigram_limit() {
        // 20002 bytes hold at most 20000 trigrams.
        assert_eq!(
            DocChecker::default().check(&varied_text(20_002)),
            Indexability::Indexable
        );
    }

    #[test]
    fn long_repetitive_content_is_indexable() {
        let mut checker = DocChecker::default();
        assert_eq!(checker.check(&[b'a'; 50_000]), Indexability::Indexable);
        assert_eq!(checker.check(&[0xFF; 50_000]), Indexability::Indexable);
        assert_eq!(
            checker.check("\u{e9}t\u{e9}".repeat(20_000).as_bytes()),
            Indexability::Indexable
        );
    }

    #[test]
    fn counts_start_afresh_for_each_document() {
        let mut checker = DocChecker::default();
        let varied = varied_text(60_000);
        assert_eq!(
            checker.check(&varied),
            Indexability::Skipped(SkipReason::TooManyTrigrams)
        );
        assert_eq!(checker.check(&[b'a'; 50_000]), Indexability::Indexable);
    }
}
