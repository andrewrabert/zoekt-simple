//! Character classes as Go's parser builds them: sorted lists of rune ranges.

use super::ast::{FlagState, Flags, MAX_RUNE, Rune};
use super::unicode::RangeTable;

/// The minimum rune involved in case folding (Go `minFold`).
const MIN_FOLD: u32 = 0x0041;
/// The maximum rune involved in case folding (Go `maxFold`).
const MAX_FOLD: u32 = 0x1_E943;

/// An inclusive range of runes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuneRange {
    pub(crate) lo: Rune,
    pub(crate) hi: Rune,
}

/// Go's `re.Rune` of an `OpCharClass` node, as range pairs.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct CharClass(pub(crate) Vec<RuneRange>);

impl CharClass {
    /// Go `appendLiteral`.
    pub(crate) fn push_literal(&mut self, rune: Rune, flags: Flags) {
        match flags.state(Flags::FOLD_CASE) {
            FlagState::Set => self.push_folded_range(rune, rune),
            FlagState::Clear => self.push_range(rune, rune),
        }
    }

    /// Go `appendRange`: extends the last or next-to-last range when it overlaps or abuts.
    pub(crate) fn push_range(&mut self, lo: Rune, hi: Rune) {
        let n = self.0.len();
        for back in 1..=2 {
            if n >= back {
                let range = &mut self.0[n - back];
                if lo.0 <= range.hi.0 + 1 && range.lo.0 <= hi.0 + 1 {
                    if lo < range.lo {
                        range.lo = lo;
                    }
                    if hi > range.hi {
                        range.hi = hi;
                    }
                    return;
                }
            }
        }
        self.0.push(RuneRange { lo, hi });
    }

    /// Go `appendFoldedRange`: the range plus every rune case-folding equivalent to one in it.
    pub(crate) fn push_folded_range(&mut self, lo: Rune, hi: Rune) {
        let (mut lo, mut hi) = (lo.0, hi.0);
        if lo <= MIN_FOLD && hi >= MAX_FOLD {
            // Range is full: folding can't add more.
            self.push_range(Rune(lo), Rune(hi));
            return;
        }
        if hi < MIN_FOLD || lo > MAX_FOLD {
            // Range is outside folding possibilities.
            self.push_range(Rune(lo), Rune(hi));
            return;
        }
        if lo < MIN_FOLD {
            self.push_range(Rune(lo), Rune(MIN_FOLD - 1));
            lo = MIN_FOLD;
        }
        if hi > MAX_FOLD {
            self.push_range(Rune(MAX_FOLD + 1), Rune(hi));
            hi = MAX_FOLD;
        }
        for c in lo..=hi {
            let c = Rune(c);
            self.push_range(c, c);
            let mut folded = c.simple_fold();
            while folded != c {
                self.push_range(folded, folded);
                folded = folded.simple_fold();
            }
        }
    }

    /// Go `appendClass`.
    pub(crate) fn push_class(&mut self, other: &CharClass) {
        for range in &other.0 {
            self.push_range(range.lo, range.hi);
        }
    }

    /// Go `appendFoldedClass`.
    pub(crate) fn push_folded_class(&mut self, other: &CharClass) {
        for range in &other.0 {
            self.push_folded_range(range.lo, range.hi);
        }
    }

    /// Go `appendNegatedClass`; `other` must be clean.
    pub(crate) fn push_negated_class(&mut self, other: &CharClass) {
        let mut next_lo = 0;
        for range in &other.0 {
            if next_lo < range.lo.0 {
                self.push_range(Rune(next_lo), Rune(range.lo.0 - 1));
            }
            next_lo = range.hi.0 + 1;
        }
        if next_lo <= MAX_RUNE {
            self.push_range(Rune(next_lo), Rune(MAX_RUNE));
        }
    }

    /// Go `appendTable`.
    pub(crate) fn push_table(&mut self, table: &RangeTable) {
        for &(lo, hi) in table.0 {
            self.push_range(Rune(lo), Rune(hi));
        }
    }

    /// Go `appendNegatedTable`.
    pub(crate) fn push_negated_table(&mut self, table: &RangeTable) {
        let mut next_lo = 0;
        for &(lo, hi) in table.0 {
            if next_lo < lo {
                self.push_range(Rune(next_lo), Rune(lo - 1));
            }
            next_lo = hi + 1;
        }
        if next_lo <= MAX_RUNE {
            self.push_range(Rune(next_lo), Rune(MAX_RUNE));
        }
    }

    /// Go `negateClass`; the class must be clean.
    pub(crate) fn negate(&mut self) {
        let mut negated = Vec::with_capacity(self.0.len() + 1);
        let mut next_lo = 0;
        for range in &self.0 {
            if next_lo < range.lo.0 {
                negated.push(RuneRange {
                    lo: Rune(next_lo),
                    hi: Rune(range.lo.0 - 1),
                });
            }
            next_lo = range.hi.0 + 1;
        }
        if next_lo <= MAX_RUNE {
            negated.push(RuneRange {
                lo: Rune(next_lo),
                hi: Rune(MAX_RUNE),
            });
        }
        self.0 = negated;
    }

    /// Go `cleanClass`: sorts the ranges, merges overlapping and abutting ones.
    pub(crate) fn clean(&mut self) {
        // Sort by lo increasing, hi decreasing to break ties.
        self.0
            .sort_unstable_by(|a, b| a.lo.cmp(&b.lo).then(b.hi.cmp(&a.hi)));
        let mut merged: Vec<RuneRange> = Vec::with_capacity(self.0.len());
        for &range in &self.0 {
            match merged.last_mut() {
                Some(last) if range.lo.0 <= last.hi.0 + 1 => {
                    if range.hi > last.hi {
                        last.hi = range.hi;
                    }
                }
                _ => merged.push(range),
            }
        }
        self.0 = merged;
    }

    /// Go `LowerRegexp` on a class: every range end in A-Z is lowered on its own.
    pub(crate) fn to_ascii_lowercase(&self) -> CharClass {
        let lower = |r: Rune| match char::from_u32(r.0) {
            Some(c) if c.is_ascii_uppercase() => Rune(r.0 + 32),
            _ => r,
        };
        CharClass(
            self.0
                .iter()
                .map(|range| RuneRange {
                    lo: lower(range.lo),
                    hi: lower(range.hi),
                })
                .collect(),
        )
    }
}
