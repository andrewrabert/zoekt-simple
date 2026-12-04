//! Go `query.OptimizeRegexp`: capturing groups become non-capturing.

use crate::regex::{Flags, Node, Regexp};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Captures {
    Present,
    Absent,
}

impl Regexp {
    /// Go `OptimizeRegexp` (`convertCapture`): round-trips the regexp through its string form
    /// with captures turned into plain groups. Returns the input when a re-parse fails.
    ///
    /// It deliberately does not simplify: that expands bounded repeats like x{0,500} into
    /// hundreds of nested groups, whose string form the parser rejects as nesting too deeply.
    pub(crate) fn optimize(self, flags: Flags) -> Regexp {
        if self.captures() == Captures::Absent {
            return self;
        }
        // Make a copy so the original can be the fallback.
        let Ok(copy) = Regexp::parse(&self.to_string(), flags) else {
            return self;
        };
        // Parse again for the new structure to take effect.
        match Regexp::parse(&copy.uncapture().to_string(), flags) {
            Ok(optimized) => optimized,
            Err(_) => self,
        }
    }

    /// Go `hasCapture`.
    fn captures(&self) -> Captures {
        if matches!(self.node, Node::Capture { .. })
            || self
                .subs()
                .iter()
                .any(|sub| sub.captures() == Captures::Present)
        {
            Captures::Present
        } else {
            Captures::Absent
        }
    }

    /// Go `uncapture`: each capture becomes a one-element concatenation.
    fn uncapture(self) -> Regexp {
        let flags = self.flags;
        let node = match self.node {
            Node::Capture { sub, .. } => Node::Concat(vec![sub.uncapture()]),
            Node::Star(sub) => Node::Star(Box::new(sub.uncapture())),
            Node::Plus(sub) => Node::Plus(Box::new(sub.uncapture())),
            Node::Quest(sub) => Node::Quest(Box::new(sub.uncapture())),
            Node::Repeat { sub, min, max } => Node::Repeat {
                sub: Box::new(sub.uncapture()),
                min,
                max,
            },
            Node::Concat(subs) => Node::Concat(subs.into_iter().map(Regexp::uncapture).collect()),
            Node::Alternate(subs) => {
                Node::Alternate(subs.into_iter().map(Regexp::uncapture).collect())
            }
            node => node,
        };
        Regexp { flags, node }
    }
}
