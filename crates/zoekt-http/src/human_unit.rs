use std::fmt;

/// A byte count with a K/M/G suffix once it exceeds ten of that unit (Go Funcmap HumanUnit).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HumanUnit(pub(crate) u64);

impl fmt::Display for HumanUnit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const KIB: u64 = 1 << 10;
        const MIB: u64 = 1 << 20;
        const GIB: u64 = 1 << 30;
        let orig = self.0;
        let (value, suffix) = if orig > 10 * GIB {
            (orig / GIB, "G")
        } else if orig > 10 * MIB {
            (orig / MIB, "M")
        } else if orig > 10 * KIB {
            (orig / KIB, "K")
        } else {
            (orig, "")
        };
        write!(f, "{value}{suffix}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_counts_have_no_suffix() {
        assert_eq!(HumanUnit(0).to_string(), "0");
        assert_eq!(HumanUnit(999).to_string(), "999");
    }

    #[test]
    fn exactly_ten_kib_stays_in_bytes() {
        assert_eq!(HumanUnit(10 * 1024).to_string(), "10240");
    }

    #[test]
    fn just_over_ten_kib_is_shown_in_kib() {
        assert_eq!(HumanUnit(10 * 1024 + 1).to_string(), "10K");
    }

    #[test]
    fn exactly_ten_mib_is_shown_in_kib() {
        assert_eq!(HumanUnit(10 << 20).to_string(), "10240K");
    }

    #[test]
    fn just_over_ten_mib_is_shown_in_mib() {
        assert_eq!(HumanUnit((10 << 20) + 1).to_string(), "10M");
    }

    #[test]
    fn just_over_ten_gib_is_shown_in_gib() {
        assert_eq!(HumanUnit((10 << 30) + 1).to_string(), "10G");
    }

    #[test]
    fn units_truncate_toward_zero() {
        assert_eq!(HumanUnit(20 * 1024 + 1023).to_string(), "20K");
    }

    #[test]
    fn largest_count_is_shown_in_gib() {
        assert_eq!(HumanUnit(u64::MAX).to_string(), "17179869183G");
    }
}
