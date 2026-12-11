//! Go's `time.Duration`: signed nanoseconds, with Go's text form.

use std::fmt;

const NANOSECOND: u64 = 1;
const MICROSECOND: u64 = 1_000 * NANOSECOND;
const MILLISECOND: u64 = 1_000 * MICROSECOND;
const SECOND: u64 = 1_000 * MILLISECOND;
const MINUTE: u64 = 60 * SECOND;
const HOUR: u64 = 60 * MINUTE;

/// A signed nanosecond count (Go `time.Duration`). Negative values are kept
/// as Go keeps them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct NanoDuration(pub i64);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseDurationError {
    #[error("invalid duration {0:?}")]
    Invalid(String),
    #[error("missing unit in duration {0:?}")]
    MissingUnit(String),
    #[error("unknown unit {unit:?} in duration {input:?}")]
    UnknownUnit { unit: String, input: String },
}

impl NanoDuration {
    /// The duration as a `std::time::Duration`; negative durations become zero.
    pub fn saturating_std(&self) -> std::time::Duration {
        u64::try_from(self.0).map_or(std::time::Duration::ZERO, std::time::Duration::from_nanos)
    }

    /// Go `fmtFrac`: writes the low `precision` digits of `value` as a
    /// fraction (trailing zeros and a bare point omitted) into the end of
    /// `buf` before `end`; returns the new start and the remaining integer.
    fn format_fraction(buf: &mut [u8], end: usize, value: u64, precision: usize) -> (usize, u64) {
        let mut w = end;
        let mut v = value;
        let mut print = false;
        for _ in 0..precision {
            let digit = (v % 10) as u8;
            print = print || digit != 0;
            if print {
                w -= 1;
                buf[w] = digit + b'0';
            }
            v /= 10;
        }
        if print {
            w -= 1;
            buf[w] = b'.';
        }
        (w, v)
    }

    /// Go `fmtInt`: writes `value` in decimal into the end of `buf` before `end`.
    fn format_integer(buf: &mut [u8], end: usize, value: u64) -> usize {
        let mut w = end;
        let mut v = value;
        if v == 0 {
            w -= 1;
            buf[w] = b'0';
        } else {
            while v > 0 {
                w -= 1;
                buf[w] = (v % 10) as u8 + b'0';
                v /= 10;
            }
        }
        w
    }

    /// Go `leadingInt`: consumes leading decimal digits.
    fn leading_int(s: &str) -> Result<(u64, &str), ()> {
        let bytes = s.as_bytes();
        let mut x: u64 = 0;
        let mut i = 0;
        while i < bytes.len() {
            let c = bytes[i];
            if !c.is_ascii_digit() {
                break;
            }
            if x > (1u64 << 63) / 10 {
                return Err(());
            }
            x = x * 10 + u64::from(c - b'0');
            if x > 1u64 << 63 {
                return Err(());
            }
            i += 1;
        }
        Ok((x, &s[i..]))
    }

    /// Go `leadingFraction`: consumes leading decimal digits of a fraction,
    /// returning the digits, their scale and the rest.
    fn leading_fraction(s: &str) -> (u64, f64, &str) {
        let bytes = s.as_bytes();
        let mut i = 0;
        let mut x: u64 = 0;
        let mut scale: f64 = 1.0;
        let mut overflow = false;
        while i < bytes.len() {
            let c = bytes[i];
            if !c.is_ascii_digit() {
                break;
            }
            i += 1;
            if overflow {
                continue;
            }
            if x > ((1u64 << 63) - 1) / 10 {
                overflow = true;
                continue;
            }
            let y = x * 10 + u64::from(c - b'0');
            if y > 1u64 << 63 {
                overflow = true;
                continue;
            }
            x = y;
            scale *= 10.0;
        }
        (x, scale, &s[i..])
    }

    /// Go's `unitMap`.
    fn unit(name: &str) -> Option<u64> {
        match name {
            "ns" => Some(NANOSECOND),
            "us" | "\u{b5}s" | "\u{3bc}s" => Some(MICROSECOND),
            "ms" => Some(MILLISECOND),
            "s" => Some(SECOND),
            "m" => Some(MINUTE),
            "h" => Some(HOUR),
            _ => None,
        }
    }
}

impl From<std::time::Duration> for NanoDuration {
    /// Saturates at `i64::MAX` nanoseconds.
    fn from(duration: std::time::Duration) -> NanoDuration {
        NanoDuration(i64::try_from(duration.as_nanos()).unwrap_or(i64::MAX))
    }
}

impl std::ops::AddAssign for NanoDuration {
    /// Go's `+=` on durations: wrapping two's-complement addition.
    fn add_assign(&mut self, other: NanoDuration) {
        self.0 = self.0.wrapping_add(other.0);
    }
}

impl fmt::Display for NanoDuration {
    /// Go `Duration.String`, e.g. "72h3m0.5s", "1.2ms", "0s".
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut buf = [0u8; 32];
        let mut w = buf.len();
        let negative = self.0 < 0;
        let mut u = self.0.unsigned_abs();

        if u < SECOND {
            // Smaller units, like 1.2ms.
            w -= 1;
            buf[w] = b's';
            w -= 1;
            let precision;
            if u == 0 {
                buf[w] = b'0';
                return f.write_str(std::str::from_utf8(&buf[w..]).map_err(|_| fmt::Error)?);
            } else if u < MICROSECOND {
                precision = 0;
                buf[w] = b'n';
            } else if u < MILLISECOND {
                precision = 3;
                // U+00B5 micro sign, two bytes.
                w -= 1;
                buf[w] = 0xC2;
                buf[w + 1] = 0xB5;
            } else {
                precision = 6;
                buf[w] = b'm';
            }
            let (nw, nu) = NanoDuration::format_fraction(&mut buf, w, u, precision);
            w = NanoDuration::format_integer(&mut buf, nw, nu);
        } else {
            w -= 1;
            buf[w] = b's';
            let (nw, nu) = NanoDuration::format_fraction(&mut buf, w, u, 9);
            u = nu;
            // u is now integer seconds.
            w = NanoDuration::format_integer(&mut buf, nw, u % 60);
            u /= 60;
            // u is now integer minutes.
            if u > 0 {
                w -= 1;
                buf[w] = b'm';
                w = NanoDuration::format_integer(&mut buf, w, u % 60);
                u /= 60;
                // u is now integer hours; stop at hours.
                if u > 0 {
                    w -= 1;
                    buf[w] = b'h';
                    w = NanoDuration::format_integer(&mut buf, w, u);
                }
            }
        }

        if negative {
            w -= 1;
            buf[w] = b'-';
        }
        f.write_str(std::str::from_utf8(&buf[w..]).map_err(|_| fmt::Error)?)
    }
}

impl std::str::FromStr for NanoDuration {
    type Err = ParseDurationError;

    /// Go `time.ParseDuration`: `[-+]?([0-9]*(\.[0-9]*)?[a-z]+)+`.
    fn from_str(input: &str) -> Result<NanoDuration, ParseDurationError> {
        let invalid = || ParseDurationError::Invalid(input.to_owned());
        let mut s = input;
        let mut d: u64 = 0;
        let mut negative = false;

        if let Some(c) = s.as_bytes().first().copied()
            && (c == b'-' || c == b'+')
        {
            negative = c == b'-';
            s = &s[1..];
        }
        if s == "0" {
            return Ok(NanoDuration(0));
        }
        if s.is_empty() {
            return Err(invalid());
        }
        while !s.is_empty() {
            let first = s.as_bytes()[0];
            if !(first == b'.' || first.is_ascii_digit()) {
                return Err(invalid());
            }
            // Consume [0-9]*
            let before = s.len();
            let (mut v, rest) = NanoDuration::leading_int(s).map_err(|()| invalid())?;
            s = rest;
            let pre = before != s.len();

            // Consume (\.[0-9]*)?
            let mut post = false;
            let mut fraction: u64 = 0;
            let mut scale: f64 = 1.0;
            if let Some(rest) = s.strip_prefix('.') {
                let before = rest.len();
                let (f, sc, rest) = NanoDuration::leading_fraction(rest);
                fraction = f;
                scale = sc;
                s = rest;
                post = before != s.len();
            }
            if !pre && !post {
                return Err(invalid());
            }

            // Consume unit.
            let unit_len = s
                .as_bytes()
                .iter()
                .position(|&c| c == b'.' || c.is_ascii_digit())
                .unwrap_or(s.len());
            if unit_len == 0 {
                return Err(ParseDurationError::MissingUnit(input.to_owned()));
            }
            let name = &s[..unit_len];
            s = &s[unit_len..];
            let unit = NanoDuration::unit(name).ok_or_else(|| ParseDurationError::UnknownUnit {
                unit: name.to_owned(),
                input: input.to_owned(),
            })?;
            if v > (1u64 << 63) / unit {
                return Err(invalid());
            }
            v *= unit;
            if fraction > 0 {
                // float64 is needed to be nanosecond accurate for fractions of hours.
                v = v.wrapping_add((fraction as f64 * (unit as f64 / scale)) as u64);
                if v > 1u64 << 63 {
                    return Err(invalid());
                }
            }
            d = d.wrapping_add(v);
            if d > 1u64 << 63 {
                return Err(invalid());
            }
        }
        if negative {
            return Ok(NanoDuration((d as i64).wrapping_neg()));
        }
        if d > (1u64 << 63) - 1 {
            return Err(invalid());
        }
        Ok(NanoDuration(d as i64))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_like_go() {
        let cases: [(i64, &str); 14] = [
            (0, "0s"),
            (1, "1ns"),
            (1_100, "1.1\u{b5}s"),
            (2_200_000, "2.2ms"),
            (3_300_000_000, "3.3s"),
            (4 * 60 * 1_000_000_000 + 5_000_000_000, "4m5s"),
            (4 * 60 * 1_000_000_000 + 5_001_000_000, "4m5.001s"),
            (
                5 * 3_600_000_000_000 + 6 * 60_000_000_000 + 7_001_000_000,
                "5h6m7.001s",
            ),
            (8 * 60_000_000_000 + 1, "8m0.000000001s"),
            (3_600_000_000_000, "1h0m0s"),
            (-1, "-1ns"),
            (-1_500_000_000, "-1.5s"),
            (i64::MAX, "2562047h47m16.854775807s"),
            (i64::MIN, "-2562047h47m16.854775808s"),
        ];
        for (nanos, text) in cases {
            assert_eq!(NanoDuration(nanos).to_string(), text, "{nanos}ns");
        }
    }

    #[test]
    fn parses_like_go() {
        let cases: [(&str, i64); 28] = [
            ("0", 0),
            ("-0", 0),
            ("+0", 0),
            ("5s", 5_000_000_000),
            ("+5s", 5_000_000_000),
            ("-5s", -5_000_000_000),
            ("5.6s", 5_600_000_000),
            ("5.s", 5_000_000_000),
            (".5s", 500_000_000),
            ("1.004s", 1_004_000_000),
            ("100.00100s", 100_001_000_000),
            ("10ns", 10),
            ("11us", 11_000),
            ("12\u{b5}s", 12_000),
            ("12\u{3bc}s", 12_000),
            ("13ms", 13_000_000),
            ("15m", 900_000_000_000),
            ("16h", 57_600_000_000_000),
            ("3h30m", 12_600_000_000_000),
            ("10.5s4m", 250_500_000_000),
            ("-2m3.4s", -123_400_000_000),
            ("1h2m3s4ms5us6ns", 3_723_004_005_006),
            ("39h9m14.425s", 140_954_425_000_000),
            ("0.3333333333333333333h", 1_200_000_000_000),
            ("9007199254740993ns", 9_007_199_254_740_993),
            ("9223372036854775807ns", i64::MAX),
            ("9223372036854775.807us", i64::MAX),
            ("-9223372036854775808ns", i64::MIN),
        ];
        for (text, nanos) in cases {
            assert_eq!(
                text.parse::<NanoDuration>(),
                Ok(NanoDuration(nanos)),
                "{text}"
            );
        }
    }

    #[test]
    fn rejects_malformed_durations() {
        for text in ["", "-", "+", "s", ".", "-.", ".s", "+.s", "x5s"] {
            assert_eq!(
                text.parse::<NanoDuration>(),
                Err(ParseDurationError::Invalid(text.to_owned())),
                "{text:?}"
            );
        }
    }

    #[test]
    fn rejects_numbers_without_unit() {
        for text in ["3", "-3", "1.5", "1s2", "1.1.1s"] {
            assert_eq!(
                text.parse::<NanoDuration>(),
                Err(ParseDurationError::MissingUnit(text.to_owned())),
                "{text:?}"
            );
        }
    }

    #[test]
    fn rejects_unknown_units() {
        assert_eq!(
            "1d".parse::<NanoDuration>(),
            Err(ParseDurationError::UnknownUnit {
                unit: "d".to_owned(),
                input: "1d".to_owned()
            })
        );
        assert_eq!(
            "1s-2s".parse::<NanoDuration>(),
            Err(ParseDurationError::UnknownUnit {
                unit: "s-".to_owned(),
                input: "1s-2s".to_owned()
            })
        );
        assert_eq!(
            "2sec".parse::<NanoDuration>(),
            Err(ParseDurationError::UnknownUnit {
                unit: "sec".to_owned(),
                input: "2sec".to_owned()
            })
        );
    }

    #[test]
    fn rejects_overflowing_durations() {
        for text in [
            "9223372036854775808ns",
            "9223372036854775810ns",
            "-9223372036854775809ns",
            "3000000h",
            "99999999999999999999s",
        ] {
            assert_eq!(
                text.parse::<NanoDuration>(),
                Err(ParseDurationError::Invalid(text.to_owned())),
                "{text}"
            );
        }
    }

    #[test]
    fn displays_parse_errors_with_quoted_input() {
        assert_eq!(
            ParseDurationError::Invalid("x".to_owned()).to_string(),
            "invalid duration \"x\""
        );
        assert_eq!(
            ParseDurationError::MissingUnit("3".to_owned()).to_string(),
            "missing unit in duration \"3\""
        );
        assert_eq!(
            ParseDurationError::UnknownUnit {
                unit: "d".to_owned(),
                input: "1d".to_owned()
            }
            .to_string(),
            "unknown unit \"d\" in duration \"1d\""
        );
    }

    #[test]
    fn formatted_durations_parse_back() {
        for nanos in [1, 1_100, 2_200_000, 3_723_004_005_006, i64::MAX, -42] {
            let text = NanoDuration(nanos).to_string();
            assert_eq!(
                text.parse::<NanoDuration>(),
                Ok(NanoDuration(nanos)),
                "{text}"
            );
        }
    }

    #[test]
    fn negative_durations_saturate_to_zero_std_duration() {
        assert_eq!(NanoDuration(-1).saturating_std(), std::time::Duration::ZERO);
        assert_eq!(
            NanoDuration(1_500).saturating_std(),
            std::time::Duration::from_nanos(1_500)
        );
    }

    #[test]
    fn std_durations_saturate_at_i64_max() {
        assert_eq!(
            NanoDuration::from(std::time::Duration::from_millis(3)),
            NanoDuration(3_000_000)
        );
        assert_eq!(
            NanoDuration::from(std::time::Duration::MAX),
            NanoDuration(i64::MAX)
        );
    }

    #[test]
    fn addition_wraps_like_go() {
        let mut total = NanoDuration(i64::MAX);
        total += NanoDuration(1);
        assert_eq!(total, NanoDuration(i64::MIN));
        let mut total = NanoDuration(5);
        total += NanoDuration(-7);
        assert_eq!(total, NanoDuration(-2));
    }
}
