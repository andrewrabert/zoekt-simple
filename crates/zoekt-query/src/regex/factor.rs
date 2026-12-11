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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regex::ast::Literal;

    fn literal(s: &str, flags: Flags) -> Regexp {
        Regexp {
            flags,
            node: Node::Literal(Literal::from(s)),
        }
    }

    fn star(sub: Regexp) -> Regexp {
        Regexp {
            flags: Flags::default(),
            node: Node::Star(Box::new(sub)),
        }
    }

    fn concat(subs: Vec<Regexp>) -> Regexp {
        Regexp {
            flags: Flags::default(),
            node: Node::Concat(subs),
        }
    }

    fn empty() -> Regexp {
        Regexp {
            flags: Flags::default(),
            node: Node::EmptyMatch,
        }
    }

    #[test]
    fn leading_string_of_literal_keeps_only_fold_flag() {
        let re = literal("abc", Flags::FOLD_CASE | Flags::PERL);
        let (runes, flags) = re.leading_string();
        assert_eq!(runes, Literal::from("abc").0.as_slice());
        assert_eq!(flags, Flags::FOLD_CASE);
    }

    #[test]
    fn leading_string_of_concat_is_first_literal() {
        let re = concat(vec![
            literal("ab", Flags::PERL),
            star(literal("c", Flags::PERL)),
        ]);
        let (runes, flags) = re.leading_string();
        assert_eq!(runes, Literal::from("ab").0.as_slice());
        assert_eq!(flags, Flags::default());
    }

    #[test]
    fn leading_string_of_non_literal_is_empty() {
        let re = star(literal("a", Flags::default()));
        let (runes, flags) = re.leading_string();
        assert!(runes.is_empty());
        assert_eq!(flags, Flags::default());
        let re = concat(vec![]);
        let (runes, _) = re.leading_string();
        assert!(runes.is_empty());
    }

    #[test]
    fn removes_leading_runes_from_literal() {
        let re = literal("abc", Flags::default()).remove_leading_string(2);
        assert_eq!(re, literal("c", Flags::default()));
    }

    #[test]
    fn removing_whole_literal_leaves_empty_match() {
        let re = literal("ab", Flags::default()).remove_leading_string(2);
        assert_eq!(re, empty());
        let re = literal("ab", Flags::default()).remove_leading_string(5);
        assert_eq!(re, empty());
    }

    #[test]
    fn removing_leading_literal_of_concat_collapses_it() {
        let x = star(literal("x", Flags::default()));
        let y = star(literal("y", Flags::default()));
        let two = concat(vec![literal("ab", Flags::default()), x.clone()]);
        assert_eq!(two.remove_leading_string(2), x.clone());
        let three = concat(vec![literal("ab", Flags::default()), x.clone(), y.clone()]);
        assert_eq!(three.remove_leading_string(2), concat(vec![x.clone(), y]));
        let partial = concat(vec![literal("abc", Flags::default()), x.clone()]);
        assert_eq!(
            partial.remove_leading_string(1),
            concat(vec![literal("bc", Flags::default()), x])
        );
    }

    #[test]
    fn removing_leading_string_from_other_nodes_is_a_no_op() {
        let re = star(literal("a", Flags::default()));
        assert_eq!(re.clone().remove_leading_string(1), re);
    }

    #[test]
    fn leading_regexp_of_empty_match_is_absent() {
        assert!(matches!(empty().leading_regexp(), LeadingRegexp::Absent));
        let re = concat(vec![empty(), literal("a", Flags::default())]);
        assert!(matches!(re.leading_regexp(), LeadingRegexp::Absent));
    }

    #[test]
    fn leading_regexp_is_first_of_concat_or_the_node_itself() {
        let first = star(literal("a", Flags::default()));
        let re = concat(vec![first.clone(), literal("b", Flags::default())]);
        assert!(matches!(re.leading_regexp(), LeadingRegexp::Present(r) if *r == first));
        let lit = literal("ab", Flags::default());
        assert!(matches!(lit.leading_regexp(), LeadingRegexp::Present(r) if *r == lit));
    }

    #[test]
    fn removes_leading_regexp_of_concat() {
        let a = star(literal("a", Flags::default()));
        let b = literal("b", Flags::default());
        let c = literal("c", Flags::default());
        assert_eq!(
            concat(vec![a.clone(), b.clone()]).remove_leading_regexp(),
            b.clone()
        );
        assert_eq!(
            concat(vec![a.clone(), b.clone(), c.clone()]).remove_leading_regexp(),
            concat(vec![b, c])
        );
        assert_eq!(concat(vec![a]).remove_leading_regexp(), empty());
    }

    #[test]
    fn removing_leading_regexp_of_single_node_leaves_empty_match() {
        let re = literal("a", Flags::FOLD_CASE).remove_leading_regexp();
        assert!(matches!(re.node, Node::EmptyMatch));
        assert_eq!(re.flags, Flags::default());
    }
}
