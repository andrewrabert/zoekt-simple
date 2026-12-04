//! go-enry's Naive Bayes classifier (classifier.go), trained on Linguist samples.

use std::cmp::Ordering;

use crate::language::{AliasKey, AliasLookup};
use crate::tokenizer::Tokens;

/// Log probabilities per language, sorted by language.
pub(crate) type LanguageTable = &'static [(&'static str, f64)];

/// Log probabilities per (language, token), sorted by language, then token.
pub(crate) type TokenTable = &'static [(&'static str, &'static [(&'static [u8], f64)])];

/// go-enry naiveBayes: log probabilities per language and per (language, token), each table
/// sorted by key.
#[derive(Debug)]
pub(crate) struct NaiveBayes {
    languages: LanguageTable,
    tokens: TokenTable,
    tokens_total: f64,
}

impl NaiveBayes {
    pub(crate) const fn new(
        languages: LanguageTable,
        tokens: TokenTable,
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
            languages.extend(self.languages.iter().map(|&(language, _)| language));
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
                let found = self
                    .languages
                    .binary_search_by(|&(known, _)| known.cmp(language))
                    .ok()?;
                let mut score = self.languages[found].1;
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
            .binary_search_by(|&(known, _)| known.cmp(language))
            .ok()
            .and_then(|found| {
                let tokens = self.tokens[found].1;
                tokens
                    .binary_search_by(|&(known, _)| known.cmp(token))
                    .ok()
                    .map(|at| tokens[at].1)
            })
            .unwrap_or_else(|| go_log(1.0 / self.tokens_total))
    }
}

/// Go math.Log (FreeBSD's e_log.c, as Go's pure-Go and amd64 versions compute it), so the
/// unseen-token probability is bit-identical to Go's.
#[expect(
    clippy::excessive_precision,
    reason = "the constants as e_log.c writes them"
)]
fn go_log(x: f64) -> f64 {
    const LN2_HI: f64 = 6.93147180369123816490e-01;
    const LN2_LO: f64 = 1.90821492927058770002e-10;
    const L1: f64 = 6.666666666666735130e-01;
    const L2: f64 = 3.999999999940941908e-01;
    const L3: f64 = 2.857142874366239149e-01;
    const L4: f64 = 2.222219843214978396e-01;
    const L5: f64 = 1.818357216161805012e-01;
    const L6: f64 = 1.531383769920937332e-01;
    const L7: f64 = 1.479819860511658591e-01;

    if x.is_nan() || x == f64::INFINITY {
        return x;
    }
    if x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 {
        return f64::NEG_INFINITY;
    }

    // math.Frexp: x = f1 * 2^ki with f1 in [0.5, 1).
    let (normal, shift) = if x < f64::MIN_POSITIVE {
        (x * (1u64 << 52) as f64, -52)
    } else {
        (x, 0)
    };
    let bits = normal.to_bits();
    let mut ki = shift + ((bits >> 52) & 0x7ff) as i64 - 1023 + 1;
    let mut f1 = f64::from_bits((bits & !(0x7ff << 52)) | ((1023 - 1) << 52));
    if f1 < std::f64::consts::FRAC_1_SQRT_2 {
        f1 *= 2.0;
        ki -= 1;
    }
    let f = f1 - 1.0;
    let k = ki as f64;

    let s = f / (2.0 + f);
    let s2 = s * s;
    let s4 = s2 * s2;
    let t1 = s2 * (L1 + s4 * (L3 + s4 * (L5 + s4 * L7)));
    let t2 = s4 * (L2 + s4 * (L4 + s4 * L6));
    let r = t1 + t2;
    let hfsq = 0.5 * f * f;
    k * LN2_HI - ((hfsq - (s * (hfsq + r) + k * LN2_LO)) - f)
}
