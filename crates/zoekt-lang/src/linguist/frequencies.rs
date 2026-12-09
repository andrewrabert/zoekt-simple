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
