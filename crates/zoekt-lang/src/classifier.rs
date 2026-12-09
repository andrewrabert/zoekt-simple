//! go-enry's Naive Bayes classifier (classifier.go), trained on Linguist samples.

use std::cmp::Ordering;

use crate::gostd;
use crate::language::{AliasKey, AliasLookup};
use crate::tokenizer::Tokens;

/// Log probability per language, in language name order.
pub(crate) type LanguageTable = phf::OrderedMap<&'static str, f64>;

/// Log probability per token, per language.
pub(crate) type TokenTable = phf::Map<&'static str, phf::Map<&'static [u8], f64>>;

/// go-enry naiveBayes: log probabilities per language and per (language, token).
#[derive(Debug)]
pub(crate) struct NaiveBayes {
    languages: &'static LanguageTable,
    tokens: &'static TokenTable,
    tokens_total: f64,
}

impl NaiveBayes {
    pub(crate) const fn new(
        languages: &'static LanguageTable,
        tokens: &'static TokenTable,
        tokens_total: f64,
    ) -> NaiveBayes {
        NaiveBayes {
            languages,
            tokens,
            tokens_total,
        }
    }

    /// go-enry naiveBayes.classify: the known candidates (resolved through the alias table),
    /// sorted by decreasing probability. Go ranks a map, so equal scores come out in random
    /// order there; here they keep candidate order, one of the orders Go can produce.
    pub(crate) fn classify(
        &self,
        content: &[u8],
        candidates: &[&'static str],
    ) -> Vec<&'static str> {
        let mut languages: Vec<&'static str> = Vec::with_capacity(candidates.len());
        if candidates.is_empty() {
            languages.extend(self.languages.keys().copied());
        } else {
            for &candidate in candidates {
                let language = match AliasKey::from(candidate).linguist_language() {
                    AliasLookup::Linguist(language) => language,
                    AliasLookup::Unknown => candidate,
                };
                if !languages.contains(&language) {
                    languages.push(language);
                }
            }
        }

        let tokens = Tokens::from(content);
        let scored_tokens = !content.is_empty() && tokens.iter().next().is_some();

        let mut scored: Vec<(&'static str, f64)> = languages
            .into_iter()
            .filter_map(|language| {
                let mut score = *self.languages.get(language)?;
                if scored_tokens {
                    let mut sum = 0.0;
                    for token in tokens.iter() {
                        sum += self.token_log_probability(token, language);
                    }
                    score += sum;
                }
                Some((language, score))
            })
            .collect();
        // sort.Stable(byScore): decreasing score.
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));
        scored.into_iter().map(|(language, _)| language).collect()
    }

    /// go-enry naiveBayes.tokenProbability: the trained log probability, or log(1/tokensTotal)
    /// for a token never seen with this language.
    fn token_log_probability(&self, token: &[u8], language: &str) -> f64 {
        self.tokens
            .get(language)
            .and_then(|tokens| tokens.get(token))
            .copied()
            .unwrap_or_else(|| gostd::go_log(1.0 / self.tokens_total))
    }
}
