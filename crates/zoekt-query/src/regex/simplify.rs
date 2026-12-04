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
