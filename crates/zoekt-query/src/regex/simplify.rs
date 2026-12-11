//! Go `(*syntax.Regexp).Simplify`.

use super::ast::{FlagState, Flags, Node, Regexp, RepeatMax};

impl Regexp {
    /// Go `Simplify`: an equivalent regexp without counted repetitions and with various other
    /// simplifications, such as rewriting /(?:a+)+/ to /a+/.
    pub fn simplify(self) -> Regexp {
        let flags = self.flags;
        match self.node {
            Node::Capture { index, name, sub } => Regexp {
                flags,
                node: Node::Capture {
                    index,
                    name,
                    sub: Box::new(sub.simplify()),
                },
            },
            Node::Concat(subs) => Regexp {
                flags,
                node: Node::Concat(subs.into_iter().map(Regexp::simplify).collect()),
            },
            Node::Alternate(subs) => Regexp {
                flags,
                node: Node::Alternate(subs.into_iter().map(Regexp::simplify).collect()),
            },
            Node::Star(sub) => Regexp {
                flags,
                node: Node::Star(Box::new(HOLE)),
            }
            .simplify1(sub.simplify()),
            Node::Plus(sub) => Regexp {
                flags,
                node: Node::Plus(Box::new(HOLE)),
            }
            .simplify1(sub.simplify()),
            Node::Quest(sub) => Regexp {
                flags,
                node: Node::Quest(Box::new(HOLE)),
            }
            .simplify1(sub.simplify()),
            Node::Repeat { sub, min, max } => {
                // Special special case: x{0} matches the empty string and doesn't even need to consider x.
                if min == 0 && max == RepeatMax::Bounded(0) {
                    return Regexp {
                        flags: Flags::default(),
                        node: Node::EmptyMatch,
                    };
                }

                // The fun begins.
                let sub = sub.simplify();
                let star = || Regexp {
                    flags,
                    node: Node::Star(Box::new(HOLE)),
                };
                let plus = || Regexp {
                    flags,
                    node: Node::Plus(Box::new(HOLE)),
                };
                let quest = || Regexp {
                    flags,
                    node: Node::Quest(Box::new(HOLE)),
                };
                let concat = |subs: Vec<Regexp>| Regexp {
                    flags: Flags::default(),
                    node: Node::Concat(subs),
                };

                let max = match max {
                    // x{n,} means at least n matches of x.
                    RepeatMax::Unbounded => {
                        // Special case: x{0,} is x*.
                        if min == 0 {
                            return star().simplify1(sub);
                        }
                        // Special case: x{1,} is x+.
                        if min == 1 {
                            return plus().simplify1(sub);
                        }
                        // General case: x{4,} is xxxx+.
                        let mut subs: Vec<Regexp> = (1..min).map(|_| sub.clone()).collect();
                        subs.push(plus().simplify1(sub));
                        return concat(subs);
                    }
                    RepeatMax::Bounded(max) => max,
                };

                // Special case: x{1} is just x.
                if min == 1 && max == 1 {
                    return sub;
                }

                // General case: x{n,m} means n copies of x and m copies of x?. The machine does less
                // work if the final m copies are nested, so x{2,5} = xx(x(x(x)?)?)?.

                // Build the leading prefix: xx.
                let mut prefix: Vec<Regexp> = (0..min).map(|_| sub.clone()).collect();

                // Build and attach the suffix: (x(x(x)?)?)?
                if max > min {
                    let mut suffix = quest().simplify1(sub.clone());
                    for _ in min + 1..max {
                        suffix = quest().simplify1(concat(vec![sub.clone(), suffix]));
                    }
                    if prefix.is_empty() {
                        return suffix;
                    }
                    prefix.push(suffix);
                }
                if !prefix.is_empty() {
                    return concat(prefix);
                }

                // Some degenerate case like min > max: handle as an impossible match.
                Regexp {
                    flags: Flags::default(),
                    node: Node::NoMatch,
                }
            }
            node => Regexp { flags, node },
        }
    }

    /// Go `simplify1`: the simple form of the unary star, plus or quest `self` applied to
    /// `sub`, which is already simple. Whatever sub `self` holds is replaced.
    fn simplify1(self, sub: Regexp) -> Regexp {
        // Special case: repeat the empty string as much as you want, but it's still the empty string.
        if matches!(sub.node, Node::EmptyMatch) {
            return sub;
        }
        // The operators are idempotent if the flags match.
        let same_op = matches!(
            (&self.node, &sub.node),
            (Node::Star(_), Node::Star(_))
                | (Node::Plus(_), Node::Plus(_))
                | (Node::Quest(_), Node::Quest(_))
        );
        let greed = |flags: Flags| flags.state(Flags::NON_GREEDY) == FlagState::Set;
        if same_op && greed(self.flags) == greed(sub.flags) {
            return sub;
        }
        let sub = Box::new(sub);
        let node = match self.node {
            Node::Star(_) => Node::Star(sub),
            Node::Plus(_) => Node::Plus(sub),
            Node::Quest(_) => Node::Quest(sub),
            node => node,
        };
        Regexp {
            flags: self.flags,
            node,
        }
    }
}

/// The placeholder operand of a unary node whose real operand `simplify1` supplies.
const HOLE: Regexp = Regexp {
    flags: Flags(0),
    node: Node::EmptyMatch,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regex::ast::{CaptureIndex, CaptureName, Literal};

    fn simplified(pattern: &str) -> Regexp {
        Regexp::parse(pattern, Flags::PERL).unwrap().simplify()
    }

    fn a() -> Regexp {
        Regexp {
            flags: Flags::default(),
            node: Node::Literal(Literal::from("a")),
        }
    }

    fn unary(node: fn(Box<Regexp>) -> Node, sub: Regexp) -> Regexp {
        Regexp {
            flags: Flags::default(),
            node: node(Box::new(sub)),
        }
    }

    fn concat(subs: Vec<Regexp>) -> Regexp {
        Regexp {
            flags: Flags::default(),
            node: Node::Concat(subs),
        }
    }

    #[test]
    fn zero_repeat_is_empty_match() {
        assert!(matches!(simplified("a{0}").node, Node::EmptyMatch));
    }

    #[test]
    fn open_repeat_from_zero_is_star() {
        assert_eq!(simplified("a{0,}"), unary(Node::Star, a()));
    }

    #[test]
    fn open_repeat_from_one_is_plus() {
        assert_eq!(simplified("a{1,}"), unary(Node::Plus, a()));
    }

    #[test]
    fn open_repeat_from_n_is_copies_then_plus() {
        assert_eq!(
            simplified("a{3,}"),
            concat(vec![a(), a(), unary(Node::Plus, a())])
        );
    }

    #[test]
    fn exact_single_repeat_is_the_operand() {
        assert_eq!(simplified("a{1}"), a());
        assert_eq!(simplified("a{1,1}"), a());
    }

    #[test]
    fn exact_repeat_is_copies() {
        assert_eq!(simplified("a{2}"), concat(vec![a(), a()]));
    }

    #[test]
    fn bounded_repeat_nests_optional_suffix() {
        assert_eq!(
            simplified("a{2,4}"),
            concat(vec![
                a(),
                a(),
                unary(Node::Quest, concat(vec![a(), unary(Node::Quest, a())])),
            ])
        );
        assert_eq!(
            simplified("a{0,2}"),
            unary(Node::Quest, concat(vec![a(), unary(Node::Quest, a())]))
        );
        assert_eq!(simplified("a{0,1}"), unary(Node::Quest, a()));
    }

    #[test]
    fn collapses_idempotent_nested_operators() {
        assert_eq!(simplified("(?:a*)*"), unary(Node::Star, a()));
        assert_eq!(simplified("(?:a+)+"), unary(Node::Plus, a()));
        assert_eq!(simplified("(?:a?)?"), unary(Node::Quest, a()));
    }

    #[test]
    fn keeps_nested_operators_of_different_greediness() {
        let re = simplified("(?:a+)+?");
        assert_eq!(re.flags.state(Flags::NON_GREEDY), FlagState::Set);
        assert!(matches!(re.node, Node::Plus(ref sub) if matches!(sub.node, Node::Plus(_))));
    }

    #[test]
    fn keeps_nested_operators_of_different_kinds() {
        assert_eq!(
            simplified("(?:a*)+"),
            unary(Node::Plus, unary(Node::Star, a()))
        );
    }

    #[test]
    fn repeating_empty_match_is_empty_match() {
        assert!(matches!(simplified("(?:)*").node, Node::EmptyMatch));
    }

    #[test]
    fn simplifies_inside_captures_and_alternations() {
        let re = simplified("(a{2})|b{2}");
        let Node::Alternate(subs) = re.node else {
            panic!("expected an alternation");
        };
        assert_eq!(subs.len(), 2);
        assert_eq!(
            subs[0],
            Regexp {
                flags: Flags::default(),
                node: Node::Capture {
                    index: CaptureIndex(1),
                    name: CaptureName::Unnamed,
                    sub: Box::new(concat(vec![a(), a()])),
                },
            }
        );
        assert_eq!(subs[1].to_hir().to_string(), "(?:bb)");
    }

    #[test]
    fn leaves_other_nodes_unchanged() {
        let re = Regexp::parse("^a.$", Flags::PERL).unwrap();
        assert_eq!(re.clone().simplify(), re);
    }
}
