//! go-enry data/frequencies.go: the Naive Bayes classifier model (LanguagesLogProbabilities,
//! TokensLogProbabilities, TokensTotal), trained by build.rs on Linguist's samples/ into phf
//! maps.
#![allow(
    clippy::approx_constant,
    reason = "trained log probabilities, not constants"
)]

use crate::classifier::NaiveBayes;

/// go-enry defaultClassifier.
pub(crate) static CLASSIFIER: NaiveBayes = NaiveBayes::new(
    &LANGUAGES_LOG_PROBABILITIES,
    &TOKENS_LOG_PROBABILITIES,
    TOKENS_TOTAL,
);

include!(concat!(env!("OUT_DIR"), "/frequencies.rs"));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_is_trained() {
        const { assert!(TOKENS_TOTAL > 0.0) };
        assert!(
            LANGUAGES_LOG_PROBABILITIES
                .get("Python")
                .is_some_and(|p| *p < 0.0)
        );
        assert!(
            TOKENS_LOG_PROBABILITIES
                .get("Python")
                .is_some_and(|tokens| !tokens.is_empty())
        );
    }
}
