//! The Go regexp/syntax parse tree.

use std::ops::BitOr;

use icu_casemap::{CaseMapCloser, CaseMapper, ClosureSink};
use icu_properties::CodePointMapData;
use icu_properties::props::{GeneralCategory, GeneralCategoryGroup};

use super::class::CharClass;

/// The largest Unicode code point (Go unicode.MaxRune).
pub(crate) const MAX_RUNE: u32 = 0x10_FFFF;

/// A node of a parsed regular expression (Go `*syntax.Regexp`).
///
/// Every node keeps the parse flags that were active when it was built, as Go
/// does; the index reads the fold-case flag of the root node whatever its op.
#[derive(Clone, Debug)]
pub struct Regexp {
    pub flags: Flags,
    pub node: Node,
}

/// One Go `syntax.Op` with its operands.
#[derive(Clone, Debug)]
pub enum Node {
    NoMatch,
    EmptyMatch,
    Literal(Literal),
    CharClass(CharClass),
    AnyCharNotNl,
    AnyChar,
    BeginLine,
    EndLine,
    BeginText,
    EndText,
    WordBoundary,
    NoWordBoundary,
    Capture {
        index: CaptureIndex,
        name: CaptureName,
        sub: Box<Regexp>,
    },
    Star(Box<Regexp>),
    Plus(Box<Regexp>),
    Quest(Box<Regexp>),
    Repeat {
        sub: Box<Regexp>,
        min: u32,
        max: RepeatMax,
    },
    Concat(Vec<Regexp>),
    Alternate(Vec<Regexp>),
}

/// Go `syntax.Flags`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Flags(pub(crate) u16);

/// A Go rune: a code point, possibly a surrogate or out of range when it came from an escape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rune(pub(crate) u32);

/// The runes that are case variants of one another (Go's `unicode.SimpleFold` orbit), from
/// ICU's case closure: in ascending order, the rune it was asked for included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseOrbit(Vec<Rune>);

/// The runes of a literal node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Literal(pub(crate) Vec<Rune>);

/// The 1-based index of a capturing group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureIndex(pub(crate) u32);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureName {
    Named(String),
    Unnamed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepeatMax {
    Bounded(u32),
    Unbounded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlagState {
    Set,
    Clear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuneCase {
    Upper,
    NotUpper,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Printability {
    Printable,
    Unprintable,
}

impl Flags {
    /// Case-insensitive match.
    pub const FOLD_CASE: Flags = Flags(1);
    /// Treat the pattern as a literal string.
    pub const LITERAL: Flags = Flags(1 << 1);
    /// Allow character classes like [^a-z] and [[:space:]] to match newline.
    pub const CLASS_NL: Flags = Flags(1 << 2);
    /// Allow . to match newline.
    pub const DOT_NL: Flags = Flags(1 << 3);
    /// Treat ^ and $ as only matching at beginning and end of text.
    pub const ONE_LINE: Flags = Flags(1 << 4);
    /// Make repetition operators default to non-greedy.
    pub const NON_GREEDY: Flags = Flags(1 << 5);
    /// Allow Perl extensions.
    pub const PERL_X: Flags = Flags(1 << 6);
    /// Allow \p{Han}, \P{Han} for Unicode group and negation.
    pub const UNICODE_GROUPS: Flags = Flags(1 << 7);
    /// An end-of-text node was written as $, not \z.
    pub const WAS_DOLLAR: Flags = Flags(1 << 8);
    /// The regexp contains no counted repetition.
    pub const SIMPLE: Flags = Flags(1 << 9);
    pub const MATCH_NL: Flags = Flags(Flags::CLASS_NL.0 | Flags::DOT_NL.0);
    /// As close to Perl as possible (what Go's regexp.Compile uses).
    pub const PERL: Flags =
        Flags(Flags::CLASS_NL.0 | Flags::ONE_LINE.0 | Flags::PERL_X.0 | Flags::UNICODE_GROUPS.0);
    pub const POSIX: Flags = Flags(0);

    /// Whether any flag of `other` is set in `self`.
    pub fn state(self, other: Flags) -> FlagState {
        if self.0 & other.0 != 0 {
            FlagState::Set
        } else {
            FlagState::Clear
        }
    }
}

impl BitOr for Flags {
    type Output = Flags;

    fn bitor(self, rhs: Flags) -> Flags {
        Flags(self.0 | rhs.0)
    }
}

impl Rune {
    /// Every rune Go's `unicode.SimpleFold` reaches from `self`. A rune that is not a scalar
    /// value is alone in its orbit.
    pub fn case_orbit(self) -> CaseOrbit {
        let mut orbit = CaseOrbit(vec![self]);
        if let Some(c) = char::from_u32(self.0) {
            CaseMapCloser::new().add_case_closure_to(c, &mut orbit);
            orbit.0.sort_unstable();
            orbit.0.dedup();
        }
        orbit
    }

    /// Go `unicode.ToLower`, from ICU's simple lowercase mapping.
    pub fn to_lower(self) -> Rune {
        match char::from_u32(self.0) {
            Some(c) => Rune::from(CaseMapper::new().simple_lowercase(c)),
            None => self,
        }
    }

    /// Go `unicode.IsUpper`: general category Lu.
    pub fn case(self) -> RuneCase {
        match CodePointMapData::<GeneralCategory>::new().get32(self.0) {
            GeneralCategory::UppercaseLetter => RuneCase::Upper,
            _ => RuneCase::NotUpper,
        }
    }

    /// Go `unicode.IsPrint` (also what strconv.Quote keeps unescaped): L, M, N, P, S and U+0020.
    pub fn printability(self) -> Printability {
        let printable = GeneralCategoryGroup::Letter
            .union(GeneralCategoryGroup::Mark)
            .union(GeneralCategoryGroup::Number)
            .union(GeneralCategoryGroup::Punctuation)
            .union(GeneralCategoryGroup::Symbol);
        let category = CodePointMapData::<GeneralCategory>::new().get32(self.0);
        if self.0 == 0x20 || printable.contains(category) {
            Printability::Printable
        } else {
            Printability::Unprintable
        }
    }
}

impl CaseOrbit {
    /// The members in ascending order; never empty.
    pub fn runes(&self) -> &[Rune] {
        &self.0
    }
}

impl ClosureSink for CaseOrbit {
    fn add_char(&mut self, c: char) {
        self.0.push(Rune::from(c));
    }

    /// Multi-rune case equivalents are not part of a rune's orbit.
    fn add_string(&mut self, _string: &str) {}
}

impl From<char> for Rune {
    fn from(c: char) -> Rune {
        Rune(u32::from(c))
    }
}

impl From<Rune> for u32 {
    fn from(rune: Rune) -> u32 {
        rune.0
    }
}

impl From<&str> for Literal {
    fn from(s: &str) -> Literal {
        Literal(s.chars().map(Rune::from).collect())
    }
}

impl From<&Literal> for String {
    /// Go `string(runes)`: runes that are not valid code points become U+FFFD.
    fn from(literal: &Literal) -> String {
        literal
            .0
            .iter()
            .map(|r| char::from_u32(r.0).unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    }
}

impl Regexp {
    /// The direct subexpressions of this node (Go `re.Sub`).
    pub(crate) fn subs(&self) -> &[Regexp] {
        match &self.node {
            Node::Capture { sub, .. }
            | Node::Star(sub)
            | Node::Plus(sub)
            | Node::Quest(sub)
            | Node::Repeat { sub, .. } => std::slice::from_ref(sub),
            Node::Concat(subs) | Node::Alternate(subs) => subs,
            _ => &[],
        }
    }

    /// The number of runes Go stores in `re.Rune` (two per class range).
    pub(crate) fn rune_len(&self) -> usize {
        match &self.node {
            Node::Literal(literal) => literal.0.len(),
            Node::CharClass(class) => 2 * class.0.len(),
            _ => 0,
        }
    }
}

impl Node {
    /// The Go `syntax.Op` value, whose order the parser compares.
    pub(crate) fn op_order(&self) -> u8 {
        match self {
            Node::NoMatch => 1,
            Node::EmptyMatch => 2,
            Node::Literal(_) => 3,
            Node::CharClass(_) => 4,
            Node::AnyCharNotNl => 5,
            Node::AnyChar => 6,
            Node::BeginLine => 7,
            Node::EndLine => 8,
            Node::BeginText => 9,
            Node::EndText => 10,
            Node::WordBoundary => 11,
            Node::NoWordBoundary => 12,
            Node::Capture { .. } => 13,
            Node::Star(_) => 14,
            Node::Plus(_) => 15,
            Node::Quest(_) => 16,
            Node::Repeat { .. } => 17,
            Node::Concat(_) => 18,
            Node::Alternate(_) => 19,
        }
    }
}

impl PartialEq for Regexp {
    /// Go `(*Regexp).Equal`: identical structure, comparing only the flags that matter per op.
    fn eq(&self, other: &Regexp) -> bool {
        let fold = |re: &Regexp| re.flags.state(Flags::FOLD_CASE);
        let greed = |re: &Regexp| re.flags.state(Flags::NON_GREEDY);
        match (&self.node, &other.node) {
            (Node::EndText, Node::EndText) => {
                self.flags.state(Flags::WAS_DOLLAR) == other.flags.state(Flags::WAS_DOLLAR)
            }
            (Node::Literal(x), Node::Literal(y)) => fold(self) == fold(other) && x == y,
            (Node::CharClass(x), Node::CharClass(y)) => fold(self) == fold(other) && x == y,
            (Node::Alternate(x), Node::Alternate(y)) | (Node::Concat(x), Node::Concat(y)) => x == y,
            (Node::Star(x), Node::Star(y))
            | (Node::Plus(x), Node::Plus(y))
            | (Node::Quest(x), Node::Quest(y)) => greed(self) == greed(other) && x == y,
            (
                Node::Repeat {
                    sub: x,
                    min: x_min,
                    max: x_max,
                },
                Node::Repeat {
                    sub: y,
                    min: y_min,
                    max: y_max,
                },
            ) => greed(self) == greed(other) && x_min == y_min && x_max == y_max && x == y,
            (
                Node::Capture {
                    index: x_index,
                    name: x_name,
                    sub: x,
                },
                Node::Capture {
                    index: y_index,
                    name: y_name,
                    sub: y,
                },
            ) => x_index == y_index && x_name == y_name && x == y,
            (x, y) => std::mem::discriminant(x) == std::mem::discriminant(y),
        }
    }
}

impl Eq for Regexp {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regex::class::RuneRange;

    fn literal(s: &str, flags: Flags) -> Regexp {
        Regexp {
            flags,
            node: Node::Literal(Literal::from(s)),
        }
    }

    #[test]
    fn flag_state_reports_any_shared_bit() {
        assert_eq!(Flags::PERL.state(Flags::ONE_LINE), FlagState::Set);
        assert_eq!(Flags::PERL.state(Flags::FOLD_CASE), FlagState::Clear);
        assert_eq!(Flags::MATCH_NL.state(Flags::DOT_NL), FlagState::Set);
        assert_eq!(Flags::POSIX.state(Flags::PERL), FlagState::Clear);
        assert_eq!(Flags::default(), Flags::POSIX);
    }

    #[test]
    fn bitor_combines_flags() {
        let flags = Flags::FOLD_CASE | Flags::DOT_NL;
        assert_eq!(flags, Flags(0b1001));
        assert_eq!(flags.state(Flags::FOLD_CASE), FlagState::Set);
        assert_eq!(flags.state(Flags::NON_GREEDY), FlagState::Clear);
    }

    #[test]
    fn case_orbit_includes_kelvin_sign_for_k() {
        assert_eq!(
            Rune::from('k').case_orbit().runes(),
            [Rune::from('K'), Rune::from('k'), Rune(0x212A)]
        );
    }

    #[test]
    fn case_orbit_includes_long_s_for_s() {
        assert_eq!(
            Rune::from('S').case_orbit().runes(),
            [Rune::from('S'), Rune::from('s'), Rune(0x17F)]
        );
    }

    #[test]
    fn case_orbit_of_uncased_rune_is_itself() {
        assert_eq!(Rune::from('1').case_orbit().runes(), [Rune::from('1')]);
    }

    #[test]
    fn case_orbit_of_surrogate_is_itself() {
        assert_eq!(Rune(0xD800).case_orbit().runes(), [Rune(0xD800)]);
    }

    #[test]
    fn case_orbit_includes_every_sigma_form() {
        assert_eq!(
            Rune::from('σ').case_orbit().runes(),
            [Rune(0x3A3), Rune(0x3C2), Rune(0x3C3)]
        );
    }

    #[test]
    fn case_orbit_excludes_multi_rune_equivalents() {
        // ŉ upper-cases to "ʼN", which is not a single rune.
        assert_eq!(Rune::from('ŉ').case_orbit().runes(), [Rune::from('ŉ')]);
    }

    #[test]
    fn lowers_runes_with_simple_mapping() {
        assert_eq!(Rune::from('A').to_lower(), Rune::from('a'));
        assert_eq!(Rune::from('Δ').to_lower(), Rune::from('δ'));
        assert_eq!(Rune::from('a').to_lower(), Rune::from('a'));
        assert_eq!(Rune(0xD800).to_lower(), Rune(0xD800));
    }

    #[test]
    fn upper_case_is_category_lu_only() {
        assert_eq!(Rune::from('A').case(), RuneCase::Upper);
        assert_eq!(Rune::from('Δ').case(), RuneCase::Upper);
        assert_eq!(Rune::from('a').case(), RuneCase::NotUpper);
        assert_eq!(Rune::from('1').case(), RuneCase::NotUpper);
        // Titlecase ǅ is Lt, not Lu.
        assert_eq!(Rune::from('ǅ').case(), RuneCase::NotUpper);
    }

    #[test]
    fn printability_follows_go_is_print() {
        for c in ['a', ' ', '☺', '!', '\u{301}'] {
            assert_eq!(
                Rune::from(c).printability(),
                Printability::Printable,
                "{c:?}"
            );
        }
        for rune in [0x0A, 0x7F, 0xA0, 0x200B, 0xD800, 0x3000] {
            assert_eq!(
                Rune(rune).printability(),
                Printability::Unprintable,
                "{rune:x}"
            );
        }
    }

    #[test]
    fn literal_round_trips_through_string() {
        let literal = Literal::from("héllo");
        assert_eq!(literal.0.len(), 5);
        assert_eq!(String::from(&literal), "héllo");
    }

    #[test]
    fn literal_with_invalid_rune_becomes_replacement_character() {
        let literal = Literal(vec![Rune::from('a'), Rune(0xD800), Rune(0x11_0000)]);
        assert_eq!(String::from(&literal), "a\u{FFFD}\u{FFFD}");
    }

    #[test]
    fn rune_converts_to_and_from_char_and_u32() {
        assert_eq!(u32::from(Rune::from('é')), 0xE9);
    }

    #[test]
    fn subs_lists_direct_subexpressions() {
        let a = literal("a", Flags::default());
        let star = Regexp {
            flags: Flags::default(),
            node: Node::Star(Box::new(a.clone())),
        };
        assert_eq!(star.subs(), std::slice::from_ref(&a));
        let concat = Regexp {
            flags: Flags::default(),
            node: Node::Concat(vec![a.clone(), star.clone()]),
        };
        assert_eq!(concat.subs(), [a.clone(), star]);
        assert!(a.subs().is_empty());
    }

    #[test]
    fn rune_len_counts_literal_runes_and_two_per_class_range() {
        assert_eq!(literal("abc", Flags::default()).rune_len(), 3);
        let class = Regexp {
            flags: Flags::default(),
            node: Node::CharClass(CharClass(vec![
                RuneRange {
                    lo: Rune::from('a'),
                    hi: Rune::from('c'),
                },
                RuneRange {
                    lo: Rune::from('x'),
                    hi: Rune::from('x'),
                },
            ])),
        };
        assert_eq!(class.rune_len(), 4);
        let any = Regexp {
            flags: Flags::default(),
            node: Node::AnyChar,
        };
        assert_eq!(any.rune_len(), 0);
    }

    #[test]
    fn op_order_follows_go_op_values() {
        assert_eq!(Node::NoMatch.op_order(), 1);
        assert_eq!(Node::Literal(Literal(vec![])).op_order(), 3);
        assert_eq!(Node::CharClass(CharClass::default()).op_order(), 4);
        assert_eq!(Node::AnyChar.op_order(), 6);
        assert_eq!(Node::Alternate(vec![]).op_order(), 19);
    }

    #[test]
    fn equality_compares_fold_flag_of_literals() {
        assert_ne!(
            literal("a", Flags::FOLD_CASE),
            literal("a", Flags::default())
        );
        assert_eq!(literal("a", Flags::PERL), literal("a", Flags::default()));
        assert_ne!(literal("a", Flags::PERL), literal("b", Flags::PERL));
    }

    #[test]
    fn equality_compares_greediness_of_repetitions() {
        let star = |flags| Regexp {
            flags,
            node: Node::Star(Box::new(literal("a", Flags::default()))),
        };
        assert_ne!(star(Flags::NON_GREEDY), star(Flags::default()));
        assert_eq!(star(Flags::PERL), star(Flags::default()));
    }

    #[test]
    fn equality_compares_repeat_bounds() {
        let repeat = |min, max| Regexp {
            flags: Flags::default(),
            node: Node::Repeat {
                sub: Box::new(literal("a", Flags::default())),
                min,
                max,
            },
        };
        assert_eq!(
            repeat(1, RepeatMax::Bounded(2)),
            repeat(1, RepeatMax::Bounded(2))
        );
        assert_ne!(
            repeat(1, RepeatMax::Bounded(2)),
            repeat(1, RepeatMax::Unbounded)
        );
        assert_ne!(
            repeat(1, RepeatMax::Bounded(2)),
            repeat(0, RepeatMax::Bounded(2))
        );
    }

    #[test]
    fn equality_distinguishes_dollar_from_end_of_text_escape() {
        let end = |flags| Regexp {
            flags,
            node: Node::EndText,
        };
        assert_ne!(end(Flags::WAS_DOLLAR), end(Flags::default()));
        assert_eq!(end(Flags::WAS_DOLLAR | Flags::PERL), end(Flags::WAS_DOLLAR));
    }

    #[test]
    fn equality_compares_capture_index_and_name() {
        let capture = |index, name| Regexp {
            flags: Flags::default(),
            node: Node::Capture {
                index: CaptureIndex(index),
                name,
                sub: Box::new(literal("a", Flags::default())),
            },
        };
        assert_eq!(
            capture(1, CaptureName::Unnamed),
            capture(1, CaptureName::Unnamed)
        );
        assert_ne!(
            capture(1, CaptureName::Unnamed),
            capture(2, CaptureName::Unnamed)
        );
        assert_ne!(
            capture(1, CaptureName::Unnamed),
            capture(1, CaptureName::Named("x".to_owned()))
        );
    }

    #[test]
    fn equality_of_operand_free_nodes_ignores_flags() {
        let node = |node, flags| Regexp { flags, node };
        assert_eq!(
            node(Node::BeginLine, Flags::PERL),
            node(Node::BeginLine, Flags::default())
        );
        assert_ne!(
            node(Node::BeginLine, Flags::default()),
            node(Node::EndLine, Flags::default())
        );
    }
}
