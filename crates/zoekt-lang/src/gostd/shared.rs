//! The Go standard library behavior (strings, bytes, math and unicode/utf8) that build.rs needs
//! too: the tokenizer's, for training the classifier, and the keys and probabilities of the
//! generated tables. build.rs includes this file as its `gostd` module, so every item here is
//! one build.rs uses.

/// Go `strings.ToLower`: `unicode.ToLower` applied to every rune (one rune out per rune in).
pub(crate) fn to_lower(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    s.chars()
        .map(|c| icu_casemap::CaseMapper::new().simple_lowercase(c))
        .collect()
}

/// Go's rune decoding of a byte slice (`utf8.DecodeRune` in a loop): (offset, width, rune), where
/// every byte that is not part of a valid UTF-8 sequence decodes as U+FFFD with width 1.
pub(crate) fn runes(s: &[u8]) -> Vec<(usize, usize, char)> {
    let mut decoded = Vec::with_capacity(s.len());
    let mut at = 0;
    for chunk in s.utf8_chunks() {
        for (i, c) in chunk.valid().char_indices() {
            decoded.push((at + i, c.len_utf8(), c));
        }
        at += chunk.valid().len();
        for _ in chunk.invalid() {
            decoded.push((at, 1, char::REPLACEMENT_CHARACTER));
            at += 1;
        }
    }
    decoded
}

/// Go `bytes.Fields`: the runs of non-space runes (`unicode.IsSpace`).
pub(crate) fn fields(s: &[u8]) -> Vec<&[u8]> {
    let mut fields = Vec::new();
    let mut start: Option<usize> = None;
    for (at, _, c) in runes(s) {
        match (c.is_whitespace(), start) {
            (true, Some(from)) => {
                fields.push(&s[from..at]);
                start = None;
            }
            (false, None) => start = Some(at),
            _ => {}
        }
    }
    if let Some(from) = start {
        fields.push(&s[from..]);
    }
    fields
}

/// Go `bytes.Split(s, nil)`: one slice per rune.
pub(crate) fn split_runes(s: &[u8]) -> Vec<&[u8]> {
    runes(s)
        .into_iter()
        .map(|(at, width, _)| &s[at..at + width])
        .collect()
}

/// Go math.Log (FreeBSD's e_log.c, as Go's pure-Go and amd64 versions compute it), so trained
/// and unseen-token probabilities are bit-identical to Go's.
#[expect(
    clippy::excessive_precision,
    reason = "the constants as e_log.c writes them"
)]
pub(crate) fn go_log(x: f64) -> f64 {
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
