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
