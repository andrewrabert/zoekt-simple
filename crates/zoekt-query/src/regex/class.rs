//! Character classes as Go's parser builds them: sorted lists of rune ranges.

use super::ast::{FlagState, Flags, MAX_RUNE, Rune};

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
        for c in lo.0..=hi.0 {
            for &variant in Rune(c).case_orbit().runes() {
                self.push_range(variant, variant);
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

    /// The class Go parses from "(?i)" followed by this class's text. A class from 0 to the
    /// largest rune is written negated, so the runes it leaves out are the ones folded.
    pub(crate) fn case_folded(&self) -> CharClass {
        let mut folded = CharClass::default();
        match self.0.as_slice() {
            [first, .., last] if first.lo.0 == 0 && last.hi.0 == MAX_RUNE => {
                let mut excluded = self.clone();
                excluded.negate();
                folded.push_folded_class(&excluded);
                folded.clean();
                folded.negate();
            }
            _ => {
                folded.push_folded_class(self);
                folded.clean();
            }
        }
        folded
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

#[cfg(test)]
mod tests {
    use super::*;

    fn class(ranges: &[(char, char)]) -> CharClass {
        CharClass(
            ranges
                .iter()
                .map(|&(lo, hi)| RuneRange {
                    lo: Rune::from(lo),
                    hi: Rune::from(hi),
                })
                .collect(),
        )
    }

    fn raw(ranges: &[(u32, u32)]) -> CharClass {
        CharClass(
            ranges
                .iter()
                .map(|&(lo, hi)| RuneRange {
                    lo: Rune(lo),
                    hi: Rune(hi),
                })
                .collect(),
        )
    }

    #[test]
    fn push_range_merges_overlapping_range() {
        let mut c = class(&[('a', 'c')]);
        c.push_range(Rune::from('b'), Rune::from('e'));
        assert_eq!(c, class(&[('a', 'e')]));
    }

    #[test]
    fn push_range_merges_abutting_range() {
        let mut c = class(&[('d', 'f')]);
        c.push_range(Rune::from('a'), Rune::from('c'));
        assert_eq!(c, class(&[('a', 'f')]));
    }

    #[test]
    fn push_range_appends_disjoint_range() {
        let mut c = class(&[('a', 'c')]);
        c.push_range(Rune::from('x'), Rune::from('z'));
        assert_eq!(c, class(&[('a', 'c'), ('x', 'z')]));
    }

    #[test]
    fn push_range_merges_into_next_to_last_range() {
        let mut c = class(&[('a', 'c'), ('x', 'z')]);
        c.push_range(Rune::from('d'), Rune::from('d'));
        assert_eq!(c, class(&[('a', 'd'), ('x', 'z')]));
    }

    #[test]
    fn push_range_looks_back_only_two_ranges() {
        let mut c = class(&[('a', 'a'), ('m', 'm'), ('x', 'x')]);
        c.push_range(Rune::from('b'), Rune::from('b'));
        assert_eq!(c, class(&[('a', 'a'), ('m', 'm'), ('x', 'x'), ('b', 'b')]));
    }

    #[test]
    fn push_literal_folds_only_with_fold_flag() {
        let mut plain = CharClass::default();
        plain.push_literal(Rune::from('a'), Flags::PERL);
        assert_eq!(plain, class(&[('a', 'a')]));

        let mut folded = CharClass::default();
        folded.push_literal(Rune::from('a'), Flags::FOLD_CASE);
        assert_eq!(folded, class(&[('A', 'A'), ('a', 'a')]));
    }

    #[test]
    fn push_folded_range_adds_every_case_variant() {
        let mut c = CharClass::default();
        c.push_folded_range(Rune::from('k'), Rune::from('k'));
        assert_eq!(c, raw(&[(0x4B, 0x4B), (0x6B, 0x6B), (0x212A, 0x212A)]));
    }

    #[test]
    fn push_class_and_folded_class_append_ranges() {
        let mut c = class(&[('0', '9')]);
        c.push_class(&class(&[('a', 'b')]));
        assert_eq!(c, class(&[('0', '9'), ('a', 'b')]));

        let mut f = CharClass::default();
        f.push_folded_class(&class(&[('x', 'y')]));
        f.clean();
        assert_eq!(f, class(&[('X', 'Y'), ('x', 'y')]));
    }

    #[test]
    fn negate_complements_within_unicode_range() {
        let mut c = class(&[('b', 'y')]);
        c.negate();
        assert_eq!(c, raw(&[(0, 0x61), (0x7A, MAX_RUNE)]));
    }

    #[test]
    fn negate_empty_class_is_everything_and_back() {
        let mut c = CharClass::default();
        c.negate();
        assert_eq!(c, raw(&[(0, MAX_RUNE)]));
        c.negate();
        assert_eq!(c, CharClass::default());
    }

    #[test]
    fn push_negated_class_appends_complement() {
        let mut c = CharClass::default();
        c.push_negated_class(&raw(&[(0, 0x60), (0x7B, MAX_RUNE)]));
        assert_eq!(c, class(&[('a', 'z')]));
    }

    #[test]
    fn clean_sorts_and_merges() {
        let mut c = class(&[('x', 'z'), ('a', 'c'), ('b', 'd'), ('e', 'e'), ('a', 'a')]);
        c.clean();
        assert_eq!(c, class(&[('a', 'e'), ('x', 'z')]));
    }

    #[test]
    fn case_folded_adds_case_variants() {
        assert_eq!(
            class(&[('a', 'c')]).case_folded(),
            class(&[('A', 'C'), ('a', 'c')])
        );
    }

    #[test]
    fn case_folded_negated_class_excludes_all_variants() {
        // [^a] folds to [^Aa].
        let not_a = raw(&[(0, 0x60), (0x62, MAX_RUNE)]);
        assert_eq!(
            not_a.case_folded(),
            raw(&[(0, 0x40), (0x42, 0x60), (0x62, MAX_RUNE)])
        );
    }

    #[test]
    fn to_ascii_lowercase_lowers_only_ascii_uppercase_ends() {
        assert_eq!(
            class(&[('A', 'Z')]).to_ascii_lowercase(),
            class(&[('a', 'z')])
        );
        assert_eq!(
            class(&[('Δ', 'Δ')]).to_ascii_lowercase(),
            class(&[('Δ', 'Δ')])
        );
    }
}
