//! The Perl syntax of a regexp, as zoekt's internal/syntaxutil `RegexpString` writes it.

use std::fmt::{self, Display, Formatter, Write};

use super::ast::{
    CaptureName, FlagState, Flags, MAX_RUNE, Node, Printability, Regexp, RepeatMax, Rune,
};

/// Characters that are escaped wherever they appear.
const META: &str = "\\.+*?()|[]{}^$";

/// Where an escaped rune is written: a class range end also escapes `-`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EscapeContext {
    Literal,
    ClassBound,
}

impl Display for Regexp {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match &self.node {
            Node::NoMatch => f.write_str("[^\\x00-\\x{10FFFF}]"),
            Node::EmptyMatch => f.write_str("(?:)"),
            Node::Literal(literal) => {
                let folded = self.flags.state(Flags::FOLD_CASE) == FlagState::Set;
                if folded {
                    f.write_str("(?i:")?;
                }
                for &rune in &literal.0 {
                    rune.write_escaped(f, EscapeContext::Literal)?;
                }
                if folded {
                    f.write_str(")")?;
                }
                Ok(())
            }
            Node::CharClass(class) => {
                f.write_char('[')?;
                let ranges = class.0.as_slice();
                match ranges {
                    [] => f.write_str("^\\x00-\\x{10FFFF}")?,
                    [first, .., last] if first.lo.0 == 0 && last.hi.0 == MAX_RUNE => {
                        // Contains 0 and MaxRune: probably a negated class. Print the gaps.
                        f.write_char('^')?;
                        for pair in ranges.windows(2) {
                            let (lo, hi) = (Rune(pair[0].hi.0 + 1), Rune(pair[1].lo.0 - 1));
                            lo.write_bound(f)?;
                            if lo != hi {
                                f.write_char('-')?;
                                hi.write_bound(f)?;
                            }
                        }
                    }
                    _ => {
                        for range in ranges {
                            range.lo.write_bound(f)?;
                            if range.lo != range.hi {
                                f.write_char('-')?;
                                range.hi.write_bound(f)?;
                            }
                        }
                    }
                }
                f.write_char(']')
            }
            Node::AnyCharNotNl => f.write_str("(?-s:.)"),
            Node::AnyChar => f.write_str("(?s:.)"),
            Node::BeginLine => f.write_str("(?m:^)"),
            Node::EndLine => f.write_str("(?m:$)"),
            Node::BeginText => f.write_str("\\A"),
            Node::EndText => match self.flags.state(Flags::WAS_DOLLAR) {
                FlagState::Set => f.write_str("(?-m:$)"),
                FlagState::Clear => f.write_str("\\z"),
            },
            Node::WordBoundary => f.write_str("\\b"),
            Node::NoWordBoundary => f.write_str("\\B"),
            Node::Capture { name, sub, .. } => {
                match name {
                    CaptureName::Named(name) => write!(f, "(?P<{name}>")?,
                    CaptureName::Unnamed => f.write_char('(')?,
                }
                if !matches!(sub.node, Node::EmptyMatch) {
                    sub.fmt(f)?;
                }
                f.write_char(')')
            }
            Node::Star(sub) | Node::Plus(sub) | Node::Quest(sub) | Node::Repeat { sub, .. } => {
                // Go: sub.Op > OpCapture, i.e. a repetition, concatenation or alternation.
                let wrap = matches!(
                    sub.node,
                    Node::Star(_)
                        | Node::Plus(_)
                        | Node::Quest(_)
                        | Node::Repeat { .. }
                        | Node::Concat(_)
                        | Node::Alternate(_)
                ) || matches!(&sub.node, Node::Literal(literal) if literal.0.len() > 1);
                if wrap {
                    write!(f, "(?:{sub})")?;
                } else {
                    sub.fmt(f)?;
                }
                match &self.node {
                    Node::Star(_) => f.write_char('*')?,
                    Node::Plus(_) => f.write_char('+')?,
                    Node::Quest(_) => f.write_char('?')?,
                    Node::Repeat { min, max, .. } => {
                        write!(f, "{{{min}")?;
                        match max {
                            RepeatMax::Bounded(max) if max == min => {}
                            RepeatMax::Bounded(max) => write!(f, ",{max}")?,
                            RepeatMax::Unbounded => f.write_char(',')?,
                        }
                        f.write_char('}')?;
                    }
                    _ => {}
                }
                if self.flags.state(Flags::NON_GREEDY) == FlagState::Set {
                    f.write_char('?')?;
                }
                Ok(())
            }
            Node::Concat(subs) => {
                for sub in subs {
                    if matches!(sub.node, Node::Alternate(_)) {
                        write!(f, "(?:{sub})")?;
                    } else {
                        sub.fmt(f)?;
                    }
                }
                Ok(())
            }
            Node::Alternate(subs) => {
                for (i, sub) in subs.iter().enumerate() {
                    if i > 0 {
                        f.write_char('|')?;
                    }
                    sub.fmt(f)?;
                }
                Ok(())
            }
        }
    }
}

impl Rune {
    /// A class range end: `-` is escaped too.
    fn write_bound(self, f: &mut Formatter<'_>) -> fmt::Result {
        let context = if self == Rune::from('-') {
            EscapeContext::ClassBound
        } else {
            EscapeContext::Literal
        };
        self.write_escaped(f, context)
    }

    /// Go syntaxutil `escape`.
    fn write_escaped(self, f: &mut Formatter<'_>, context: EscapeContext) -> fmt::Result {
        if self.printability() == Printability::Printable
            && let Some(c) = char::from_u32(self.0)
        {
            if META.contains(c) || context == EscapeContext::ClassBound {
                f.write_char('\\')?;
            }
            return f.write_char(c);
        }
        match self.0 {
            0x07 => f.write_str("\\a"),
            0x0C => f.write_str("\\f"),
            0x0A => f.write_str("\\n"),
            0x0D => f.write_str("\\r"),
            0x09 => f.write_str("\\t"),
            0x0B => f.write_str("\\v"),
            r if r < 0x100 => write!(f, "\\x{r:02x}"),
            r => write!(f, "\\x{{{r:x}}}"),
        }
    }
}
