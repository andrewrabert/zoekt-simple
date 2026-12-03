//! Prefix helpers for the parser's alternation factoring (Go `leadingString` and friends).

use super::ast::{Flags, Node, Regexp, Rune};

/// The leading regexp of an alternative, if it has one.
#[derive(Clone, Copy, Debug)]
pub(super) enum LeadingRegexp<'r> {
    Present(&'r Regexp),
    Absent,
}

impl Regexp {
    /// Go `leadingString`: the literal runes the regexp begins with, and their fold flag.
    pub(super) fn leading_string(&self) -> (&[Rune], Flags) {
        let re = match &self.node {
            Node::Concat(subs) => subs.first().unwrap_or(self),
            _ => self,
        };
        match &re.node {
            Node::Literal(literal) => {
                (literal.0.as_slice(), Flags(re.flags.0 & Flags::FOLD_CASE.0))
            }
            _ => (&[][..], Flags::default()),
        }
    }

    /// Go `removeLeadingString`: removes the first `n` leading runes.
    pub(super) fn remove_leading_string(self, n: usize) -> Regexp {
        let flags = self.flags;
        match self.node {
            Node::Concat(mut subs) if !subs.is_empty() => {
                // Removing a leading string in a concatenation might simplify the concatenation.
                let first = subs.remove(0).remove_leading_string(n);
                if !matches!(first.node, Node::EmptyMatch) {
                    subs.insert(0, first);
                    return Regexp {
                        flags,
                        node: Node::Concat(subs),
                    };
                }
                match subs.len() {
                    0 => Regexp {
                        flags,
                        node: Node::EmptyMatch,
                    },
                    1 => subs.pop().unwrap_or(Regexp {
                        flags,
                        node: Node::EmptyMatch,
                    }),
                    _ => Regexp {
                        flags,
                        node: Node::Concat(subs),
                    },
                }
            }
            Node::Literal(mut literal) => {
                literal.0.drain(..n.min(literal.0.len()));
                if literal.0.is_empty() {
                    Regexp {
                        flags,
                        node: Node::EmptyMatch,
                    }
                } else {
                    Regexp {
                        flags,
                        node: Node::Literal(literal),
                    }
                }
            }
            node => Regexp { flags, node },
        }
    }

    /// Go `leadingRegexp`: the regexp the alternative begins with.
    pub(super) fn leading_regexp(&self) -> LeadingRegexp<'_> {
        match &self.node {
            Node::EmptyMatch => LeadingRegexp::Absent,
            Node::Concat(subs) => match subs.first() {
                Some(first) if matches!(first.node, Node::EmptyMatch) => LeadingRegexp::Absent,
                Some(first) => LeadingRegexp::Present(first),
                None => LeadingRegexp::Present(self),
            },
            _ => LeadingRegexp::Present(self),
        }
    }

    /// Go `removeLeadingRegexp`: removes the leading regexp.
    pub(super) fn remove_leading_regexp(self) -> Regexp {
        let flags = self.flags;
        match self.node {
            Node::Concat(mut subs) if !subs.is_empty() => {
                subs.remove(0);
                match subs.len() {
                    0 => Regexp {
                        flags,
                        node: Node::EmptyMatch,
                    },
                    1 => subs.pop().unwrap_or(Regexp {
                        flags,
                        node: Node::EmptyMatch,
                    }),
                    _ => Regexp {
                        flags,
                        node: Node::Concat(subs),
                    },
                }
            }
            _ => Regexp {
                flags: Flags::default(),
                node: Node::EmptyMatch,
            },
        }
    }
}
