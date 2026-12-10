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
