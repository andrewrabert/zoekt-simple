//! The Go regexp/syntax parse tree.

use std::ops::BitOr;

use super::class::CharClass;
use super::unicode::tables::{ASCII_FOLD, CASE_ORBIT, CASE_RANGES, PRINT, T_LU};
use crate::repo::Membership;

/// The largest Unicode code point (Go unicode.MaxRune).
pub(crate) const MAX_RUNE: u32 = 0x10_FFFF;

/// Go `unicode.UpperLower`: the case delta that marks alternating upper/lower sequences.
const UPPER_LOWER: i32 = MAX_RUNE as i32 + 1;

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
pub(crate) enum Printability {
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
    /// Go `unicode.SimpleFold`: the next rune in the case-folding orbit of `self`.
    pub fn simple_fold(self) -> Rune {
        let r = self.0;
        if r > MAX_RUNE {
            return self;
        }
        if let Some(&folded) = ASCII_FOLD.get(r as usize) {
            return Rune(u32::from(folded));
        }
        let at = CASE_ORBIT.partition_point(|&(from, _)| from < r);
        if let Some(&(from, to)) = CASE_ORBIT.get(at)
            && from == r
        {
            return Rune(to);
        }
        match self.case_range() {
            Some(range) => {
                let lower = self.convert_case(1, range);
                if lower != self {
                    lower
                } else {
                    self.convert_case(0, range)
                }
            }
            None => self,
        }
    }

    /// Go `unicode.ToLower`.
    pub fn to_lower(self) -> Rune {
        if self.0 <= 0x7F {
            if (u32::from(b'A')..=u32::from(b'Z')).contains(&self.0) {
                return Rune(self.0 + 32);
            }
            return self;
        }
        match self.case_range() {
            Some(range) => self.convert_case(1, range),
            None => self,
        }
    }

    /// Go `unicode.IsUpper`.
    pub fn case(self) -> RuneCase {
        match T_LU.contains(self) {
            Membership::Member => RuneCase::Upper,
            Membership::NonMember => RuneCase::NotUpper,
        }
    }

    /// Go `unicode.IsPrint` (also what strconv.Quote keeps unescaped).
    pub(crate) fn printability(self) -> Printability {
        match PRINT.contains(self) {
            Membership::Member => Printability::Printable,
            Membership::NonMember => Printability::Unprintable,
        }
    }

    /// Go `lookupCaseRange` over `unicode.CaseRanges`.
    fn case_range(self) -> Option<&'static (u32, u32, [i32; 3])> {
        let at = CASE_RANGES.partition_point(|&(_, hi, _)| hi < self.0);
        CASE_RANGES.get(at).filter(|&&(lo, _, _)| lo <= self.0)
    }

    /// Go `convertCase`; `case` is 0 (upper), 1 (lower) or 2 (title).
    fn convert_case(self, case: usize, &(lo, _, deltas): &(u32, u32, [i32; 3])) -> Rune {
        let delta = deltas[case];
        if delta == UPPER_LOWER {
            // Alternating Upper/Lower sequence: even offsets are upper case, odd lower.
            let offset = (self.0 - lo) & !1;
            return Rune(lo + (offset | (case as u32 & 1)));
        }
        Rune(self.0.wrapping_add_signed(delta))
    }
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
    /// The Go `syntax.Op` value, whose order the parser and printer compare.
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
