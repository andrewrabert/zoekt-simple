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
