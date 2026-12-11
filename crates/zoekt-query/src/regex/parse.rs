//! A port of Go's regexp/syntax parser (Go 1.27).

use super::ast::{
    CaptureIndex, CaptureName, FlagState, Flags, Literal, MAX_RUNE, Node, Regexp, RepeatMax, Rune,
};
use super::class::{CharClass, RuneRange};
use super::factor::LeadingRegexp;
use super::unicode::{CharGroup, CharGroupLookup, Polarity, UnicodeClass, UnicodeClassLookup};

/// The maximum height of a parse tree (Go `maxHeight`).
const MAX_HEIGHT: usize = 1000;
/// The maximum compiled size of a regexp in instructions (Go `maxSize`).
const MAX_SIZE: u64 = (128 << 20) / 40;
/// The maximum number of runes in all nodes of a regexp (Go `maxRunes`).
const MAX_RUNES: usize = (128 << 20) / 4;
/// Go `parseInt` gives up on numbers at least this large.
const INT_LIMIT: u32 = 100_000_000;

/// A slot of a vector whose regexp has been moved out.
const HOLE: Regexp = Regexp {
    flags: Flags(0),
    node: Node::NoMatch,
};

/// A regular expression that Go's regexp/syntax would reject.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid regular expression {expr:?}")]
pub struct SyntaxError {
    #[source]
    pub(crate) code: ErrorCode,
    pub(crate) expr: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ErrorCode {
    #[error("invalid character class")]
    InvalidCharClass,
    #[error("invalid character class range")]
    InvalidCharRange,
    #[error("invalid escape sequence")]
    InvalidEscape,
    #[error("invalid named capture")]
    InvalidNamedCapture,
    #[error("invalid or unsupported Perl syntax")]
    InvalidPerlOp,
    #[error("invalid nested repetition operator")]
    InvalidRepeatOp,
    #[error("invalid repeat count")]
    InvalidRepeatSize,
    #[error("missing closing ]")]
    MissingBracket,
    #[error("missing closing )")]
    MissingParen,
    #[error("missing argument to repetition operator")]
    MissingRepeatArgument,
    #[error("trailing backslash at end of expression")]
    TrailingBackslash,
    #[error("unexpected )")]
    UnexpectedParen,
    #[error("expression nests too deeply")]
    NestingDepth,
    #[error("expression too large")]
    Large,
}

struct Parser<'p> {
    flags: Flags,
    stack: Vec<Frame>,
    num_cap: u32,
    whole: &'p str,
    /// Go `numRegexp`: nodes allocated, not counting ones recycled from the free list.
    num_regexp: usize,
    num_runes: usize,
    repeats: u64,
    /// The length of Go's free list of recycled nodes.
    free: usize,
    /// Whether compiled sizes are being checked (Go `p.size != nil`).
    size_tracking: SizeTracking,
}

enum Frame {
    Regexp(Regexp),
    LeftParen { group: Group, saved_flags: Flags },
    VerticalBar,
}

enum Group {
    Capturing(CaptureIndex, CaptureName),
    NonCapturing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SizeTracking {
    Dormant,
    Active,
}

/// The rune `maybe_concat` may push into a recycled literal (Go's `r`, or -1 for none).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingRune {
    Rune(Rune, Flags),
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RunePush {
    Pushed,
    NotPushed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VerticalBarSwap {
    Swapped,
    Unchanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RepeatSyntax<'s> {
    Repeat {
        min: u32,
        max: RepeatMax,
        rest: &'s str,
    },
    Literal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IntSyntax<'s> {
    Int { value: u32, rest: &'s str },
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClassSyntax<'s> {
    Consumed(&'s str),
    NotMatched,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RepeatOp {
    Star,
    Plus,
    Quest,
    Repeat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CollapseOp {
    Concat,
    Alternate,
}

impl Regexp {
    /// Go `syntax.Parse`.
    pub fn parse(pattern: &str, flags: Flags) -> Result<Regexp, SyntaxError> {
        Parser::new(pattern, flags).parse()
    }

    /// Go `cleanAlt`: cleans a class for inclusion in an alternation.
    fn clean_alt(&mut self) {
        if let Node::CharClass(class) = &mut self.node {
            class.clean();
            let ranges = class.0.as_slice();
            if let [only] = ranges
                && only.lo.0 == 0
                && only.hi.0 == MAX_RUNE
            {
                self.node = Node::AnyChar;
            } else if let [below, above] = ranges
                && below.lo.0 == 0
                && below.hi.0 == u32::from(b'\n') - 1
                && above.lo.0 == u32::from(b'\n') + 1
                && above.hi.0 == MAX_RUNE
            {
                self.node = Node::AnyCharNotNl;
            }
        }
    }

    /// Go `isCharClass`: a single-rune literal, a class, `.` or `(?s:.)`.
    fn is_char_class(&self) -> bool {
        match &self.node {
            Node::Literal(literal) => literal.0.len() == 1,
            Node::CharClass(_) | Node::AnyCharNotNl | Node::AnyChar => true,
            _ => false,
        }
    }

    /// Go `matchRune`.
    fn matches_rune(&self, rune: Rune) -> bool {
        match &self.node {
            Node::Literal(literal) => literal.0.as_slice() == [rune],
            Node::CharClass(class) => class
                .0
                .iter()
                .any(|range| range.lo <= rune && rune <= range.hi),
            Node::AnyCharNotNl => rune != Rune::from('\n'),
            Node::AnyChar => true,
            _ => false,
        }
    }

    /// Go `mergeCharClass`: makes `self = self|src`; `self` must be at least as complex as `src`.
    fn merge_char_class(&mut self, src: &Regexp) {
        match &mut self.node {
            Node::AnyChar => {}
            Node::AnyCharNotNl => {
                if src.matches_rune(Rune::from('\n')) {
                    self.node = Node::AnyChar;
                }
            }
            Node::CharClass(class) => match &src.node {
                Node::Literal(literal) => {
                    if let Some(&rune) = literal.0.first() {
                        class.push_literal(rune, src.flags);
                    }
                }
                Node::CharClass(other) => class.push_class(other),
                _ => {}
            },
            Node::Literal(literal) => {
                let (Some(&dst_rune), Node::Literal(src_literal)) = (literal.0.first(), &src.node)
                else {
                    return;
                };
                let Some(&src_rune) = src_literal.0.first() else {
                    return;
                };
                if src_rune == dst_rune && src.flags == self.flags {
                    return;
                }
                let mut class = CharClass::default();
                class.push_literal(dst_rune, self.flags);
                class.push_literal(src_rune, src.flags);
                self.node = Node::CharClass(class);
            }
            _ => {}
        }
    }

    /// Go `repeatIsValid`: nested repetitions expand to at most `n` copies of the innermost thing.
    fn repeat_is_valid(&self, mut n: u32) -> bool {
        if let Node::Repeat { min, max, .. } = &self.node {
            let m = match max {
                RepeatMax::Bounded(0) => return true,
                RepeatMax::Bounded(max) => *max,
                RepeatMax::Unbounded => *min,
            };
            if m > n {
                return false;
            }
            if let Some(quotient) = n.checked_div(m) {
                n = quotient;
            }
        }
        self.subs().iter().all(|sub| sub.repeat_is_valid(n))
    }

    /// Go `calcSize`: the pessimistic compiled size of the regexp in instructions.
    fn compiled_size(&self) -> u64 {
        let size = match &self.node {
            Node::Literal(literal) => literal.0.len() as u64,
            Node::Capture { sub, .. } | Node::Star(sub) => 2 + sub.compiled_size(),
            Node::Plus(sub) | Node::Quest(sub) => 1 + sub.compiled_size(),
            Node::Concat(subs) => subs.iter().map(Regexp::compiled_size).sum(),
            Node::Alternate(subs) => {
                subs.iter().map(Regexp::compiled_size).sum::<u64>()
                    + subs.len().saturating_sub(1) as u64
            }
            Node::Repeat { sub, min, max } => {
                let sub = sub.compiled_size();
                match max {
                    RepeatMax::Unbounded if *min == 0 => 2 + sub,
                    RepeatMax::Unbounded => 1 + u64::from(*min) * sub,
                    RepeatMax::Bounded(max) => {
                        (u64::from(*max) * sub).saturating_add(u64::from(max.saturating_sub(*min)))
                    }
                }
            }
            _ => 0,
        };
        size.max(1)
    }

    /// Go `calcHeight`.
    fn height(&self) -> usize {
        1 + self.subs().iter().map(Regexp::height).max().unwrap_or(0)
    }
}

impl Flags {
    fn without(self, other: Flags) -> Flags {
        Flags(self.0 & !other.0)
    }
}

impl SyntaxError {
    pub fn code(&self) -> ErrorCode {
        self.code
    }
}

impl<'p> Parser<'p> {
    fn new(whole: &'p str, flags: Flags) -> Parser<'p> {
        Parser {
            flags,
            stack: Vec::new(),
            num_cap: 0,
            whole,
            num_regexp: 0,
            num_runes: 0,
            repeats: 0,
            free: 0,
            size_tracking: SizeTracking::Dormant,
        }
    }

    fn parse(mut self) -> Result<Regexp, SyntaxError> {
        let whole = self.whole;
        if self.flags.state(Flags::LITERAL) == FlagState::Set {
            // Trivial parser for a literal string.
            return Ok(Regexp {
                flags: self.flags,
                node: Node::Literal(Literal::from(whole)),
            });
        }

        let mut t: &'p str = whole;
        let mut last_repeat: &'p str = "";
        while let Some(&first) = t.as_bytes().first() {
            let mut repeat: &'p str = "";
            match first {
                b'(' => {
                    if self.flags.state(Flags::PERL_X) == FlagState::Set
                        && t.as_bytes().get(1) == Some(&b'?')
                    {
                        // Flag changes and non-capturing groups.
                        t = self.parse_perl_flags(t)?;
                    } else {
                        self.num_cap += 1;
                        let group =
                            Group::Capturing(CaptureIndex(self.num_cap), CaptureName::Unnamed);
                        self.push_pseudo(Frame::LeftParen {
                            group,
                            saved_flags: self.flags,
                        })?;
                        t = &t[1..];
                    }
                }
                b'|' => {
                    self.parse_vertical_bar()?;
                    t = &t[1..];
                }
                b')' => {
                    self.parse_right_paren()?;
                    t = &t[1..];
                }
                b'^' => {
                    match self.flags.state(Flags::ONE_LINE) {
                        FlagState::Set => self.op(Node::BeginText)?,
                        FlagState::Clear => self.op(Node::BeginLine)?,
                    }
                    t = &t[1..];
                }
                b'$' => {
                    match self.flags.state(Flags::ONE_LINE) {
                        FlagState::Set => {
                            self.new_regexp();
                            self.push(Regexp {
                                flags: self.flags | Flags::WAS_DOLLAR,
                                node: Node::EndText,
                            })?;
                        }
                        FlagState::Clear => self.op(Node::EndLine)?,
                    }
                    t = &t[1..];
                }
                b'.' => {
                    match self.flags.state(Flags::DOT_NL) {
                        FlagState::Set => self.op(Node::AnyChar)?,
                        FlagState::Clear => self.op(Node::AnyCharNotNl)?,
                    }
                    t = &t[1..];
                }
                b'[' => t = self.parse_class(t)?,
                b'*' | b'+' | b'?' => {
                    let before = t;
                    let kind = match first {
                        b'*' => RepeatOp::Star,
                        b'+' => RepeatOp::Plus,
                        _ => RepeatOp::Quest,
                    };
                    let after = &t[1..];
                    t = self.repeat(kind, 0, RepeatMax::Bounded(0), before, after, last_repeat)?;
                    repeat = before;
                }
                b'{' => {
                    let before = t;
                    match self.parse_repeat(t) {
                        RepeatSyntax::Literal => {
                            // If the repeat cannot be parsed, { is a literal.
                            self.literal(Rune::from('{'))?;
                            t = &t[1..];
                        }
                        RepeatSyntax::Repeat { min, max, rest } => {
                            let too_big = match max {
                                RepeatMax::Bounded(max) => max > 1000 || min > max,
                                RepeatMax::Unbounded => false,
                            };
                            if min > 1000 || too_big {
                                // Numbers were too big, or max is present and min > max.
                                return Err(self.error(
                                    ErrorCode::InvalidRepeatSize,
                                    &before[..before.len() - rest.len()],
                                ));
                            }
                            t =
                                self.repeat(RepeatOp::Repeat, min, max, before, rest, last_repeat)?;
                            repeat = before;
                        }
                    }
                }
                b'\\' => 'escape: {
                    if self.flags.state(Flags::PERL_X) == FlagState::Set
                        && let Some(&second) = t.as_bytes().get(1)
                    {
                        match second {
                            b'A' => {
                                self.op(Node::BeginText)?;
                                t = &t[2..];
                                break 'escape;
                            }
                            b'b' => {
                                self.op(Node::WordBoundary)?;
                                t = &t[2..];
                                break 'escape;
                            }
                            b'B' => {
                                self.op(Node::NoWordBoundary)?;
                                t = &t[2..];
                                break 'escape;
                            }
                            // Any byte; not supported.
                            b'C' => return Err(self.error(ErrorCode::InvalidEscape, &t[..2])),
                            b'Q' => {
                                // \Q ... \E: the ... is always literals.
                                let quoted = &t[2..];
                                let (literal, rest) = match quoted.find("\\E") {
                                    Some(end) => (&quoted[..end], &quoted[end + 2..]),
                                    None => (quoted, ""),
                                };
                                t = rest;
                                for c in literal.chars() {
                                    self.literal(Rune::from(c))?;
                                }
                                break 'escape;
                            }
                            b'z' => {
                                self.op(Node::EndText)?;
                                t = &t[2..];
                                break 'escape;
                            }
                            _ => {}
                        }
                    }

                    self.new_regexp();
                    let mut class = CharClass::default();

                    // Look for Unicode character group like \p{Han}.
                    if matches!(t.as_bytes().get(1), Some(b'p' | b'P'))
                        && let ClassSyntax::Consumed(rest) =
                            self.parse_unicode_class(t, &mut class)?
                    {
                        t = rest;
                        self.push(Regexp {
                            flags: self.flags,
                            node: Node::CharClass(class),
                        })?;
                        break 'escape;
                    }

                    // Perl character class escape.
                    if let ClassSyntax::Consumed(rest) = self.parse_perl_class_escape(t, &mut class)
                    {
                        t = rest;
                        self.push(Regexp {
                            flags: self.flags,
                            node: Node::CharClass(class),
                        })?;
                        break 'escape;
                    }
                    self.free += 1;

                    // Ordinary single-character escape.
                    let (rune, rest) = self.parse_escape(t)?;
                    t = rest;
                    self.literal(rune)?;
                }
                _ => {
                    let Some(c) = t.chars().next() else {
                        break;
                    };
                    t = &t[c.len_utf8()..];
                    self.literal(Rune::from(c))?;
                }
            }
            last_repeat = repeat;
        }

        self.concat()?;
        if self.swap_vertical_bar() == VerticalBarSwap::Swapped {
            // Pop the vertical bar.
            self.stack.pop();
        }
        self.alternate()?;

        if self.stack.len() != 1 {
            return Err(self.error(ErrorCode::MissingParen, whole));
        }
        match self.stack.pop() {
            Some(Frame::Regexp(re)) => Ok(re),
            _ => Err(self.error(ErrorCode::MissingParen, whole)),
        }
    }

    fn error(&self, code: ErrorCode, expr: &str) -> SyntaxError {
        SyntaxError {
            code,
            expr: expr.to_owned(),
        }
    }

    /// Go `newRegexp`'s allocation accounting: reuse a node from the free list or allocate one.
    fn new_regexp(&mut self) {
        match self.free {
            0 => self.num_regexp += 1,
            _ => self.free -= 1,
        }
    }

    /// Go `checkLimits`.
    fn check_limits(&mut self, re: &Regexp) -> Result<(), SyntaxError> {
        if self.num_runes > MAX_RUNES {
            return Err(self.error(ErrorCode::Large, self.whole));
        }
        if self.size_tracking == SizeTracking::Dormant {
            // Maintain the product of all the repeats seen and don't track sizes while the
            // number of nodes times that product is in budget.
            if self.repeats == 0 {
                self.repeats = 1;
            }
            if let Node::Repeat { min, max, .. } = &re.node {
                let n = match max {
                    RepeatMax::Bounded(max) => *max,
                    RepeatMax::Unbounded => *min,
                };
                let n = u64::from(n.max(1));
                if n > MAX_SIZE / self.repeats {
                    self.repeats = MAX_SIZE;
                } else {
                    self.repeats *= n;
                }
            }
            if (self.num_regexp as u64) < MAX_SIZE / self.repeats {
                return self.check_height(re);
            }
            // Start tracking, and check everything constructed so far.
            self.size_tracking = SizeTracking::Active;
            for frame in &self.stack {
                if let Frame::Regexp(sub) = frame {
                    self.check_size(sub)?;
                }
            }
        }
        self.check_size(re)?;
        self.check_height(re)
    }

    fn check_size(&self, re: &Regexp) -> Result<(), SyntaxError> {
        if re.compiled_size() > MAX_SIZE {
            return Err(self.error(ErrorCode::Large, self.whole));
        }
        Ok(())
    }

    fn check_height(&self, re: &Regexp) -> Result<(), SyntaxError> {
        if self.num_regexp < MAX_HEIGHT {
            return Ok(());
        }
        if re.height() > MAX_HEIGHT {
            return Err(self.error(ErrorCode::NestingDepth, self.whole));
        }
        Ok(())
    }

    /// Go `push`: pushes `re` onto the parse stack, turning single-rune classes into literals.
    fn push(&mut self, re: Regexp) -> Result<(), SyntaxError> {
        self.num_runes += re.rune_len();
        let mut re = re;
        let single = match &re.node {
            Node::CharClass(class) => match class.0.as_slice() {
                // Single rune.
                [only] if only.lo == only.hi => {
                    Some((only.lo, self.flags.without(Flags::FOLD_CASE)))
                }
                // Case-insensitive rune like [Aa] or [Δδ].
                [a, b]
                    if a.lo == a.hi
                        && b.lo == b.hi
                        && a.lo.case_orbit().runes() == [a.lo, b.lo] =>
                {
                    Some((a.lo, self.flags | Flags::FOLD_CASE))
                }
                [only]
                    if only.lo.0 + 1 == only.hi.0
                        && only.lo.case_orbit().runes() == [only.lo, only.hi] =>
                {
                    Some((only.lo, self.flags | Flags::FOLD_CASE))
                }
                _ => None,
            },
            _ => None,
        };
        match single {
            Some((rune, flags)) => {
                if self.maybe_concat(PendingRune::Rune(rune, flags)) == RunePush::Pushed {
                    return Ok(());
                }
                re = Regexp {
                    flags,
                    node: Node::Literal(Literal(vec![rune])),
                };
            }
            None => {
                // Incremental concatenation.
                self.maybe_concat(PendingRune::Nothing);
            }
        }
        self.check_limits(&re)?;
        self.stack.push(Frame::Regexp(re));
        Ok(())
    }

    /// Go `push` of a pseudo-operator (`(` or `|`); its size and height are 1, like an empty match.
    fn push_pseudo(&mut self, frame: Frame) -> Result<(), SyntaxError> {
        self.new_regexp();
        self.maybe_concat(PendingRune::Nothing);
        self.check_limits(&Regexp {
            flags: self.flags,
            node: Node::EmptyMatch,
        })?;
        self.stack.push(frame);
        Ok(())
    }

    /// Go `maybeConcat`: merges the two literals on top of the stack, then reuses the
    /// emptied node for `pending` if there is one.
    fn maybe_concat(&mut self, pending: PendingRune) -> RunePush {
        let n = self.stack.len();
        if n < 2 {
            return RunePush::NotPushed;
        }
        let (below, top) = self.stack.split_at_mut(n - 1);
        match (&mut below[n - 2], &mut top[0]) {
            (
                Frame::Regexp(Regexp {
                    flags: flags2,
                    node: Node::Literal(literal2),
                }),
                Frame::Regexp(Regexp {
                    flags: flags1,
                    node: Node::Literal(literal1),
                }),
            ) if flags1.state(Flags::FOLD_CASE) == flags2.state(Flags::FOLD_CASE) => {
                // Push literal1 into literal2.
                literal2.0.extend_from_slice(&literal1.0);
                if let PendingRune::Rune(rune, flags) = pending {
                    literal1.0.clear();
                    literal1.0.push(rune);
                    *flags1 = flags;
                    return RunePush::Pushed;
                }
            }
            _ => return RunePush::NotPushed,
        }
        self.stack.pop();
        self.free += 1;
        RunePush::NotPushed
    }

    /// Go `literal`: pushes a literal for one rune.
    fn literal(&mut self, rune: Rune) -> Result<(), SyntaxError> {
        self.new_regexp();
        let rune = match self.flags.state(Flags::FOLD_CASE) {
            // Go `minFoldRune`: the smallest rune fold-equivalent to `rune`.
            FlagState::Set => rune.case_orbit().runes()[0],
            FlagState::Clear => rune,
        };
        self.push(Regexp {
            flags: self.flags,
            node: Node::Literal(Literal(vec![rune])),
        })
    }

    /// Go `op`: pushes a node with the current flags.
    fn op(&mut self, node: Node) -> Result<(), SyntaxError> {
        self.new_regexp();
        self.push(Regexp {
            flags: self.flags,
            node,
        })
    }

    /// Go `repeat`: replaces the top of the stack with itself repeated. `before` starts at the
    /// operator, `after` follows it; returns the updated `after`.
    fn repeat<'s>(
        &mut self,
        kind: RepeatOp,
        min: u32,
        max: RepeatMax,
        before: &'s str,
        after: &'s str,
        last_repeat: &'s str,
    ) -> Result<&'s str, SyntaxError> {
        let mut flags = self.flags;
        let mut after = after;
        if self.flags.state(Flags::PERL_X) == FlagState::Set {
            if let Some(rest) = after.strip_prefix('?') {
                after = rest;
                flags = Flags(flags.0 ^ Flags::NON_GREEDY.0);
            }
            if !last_repeat.is_empty() {
                // In Perl it is not allowed to stack repetition operators.
                return Err(self.error(
                    ErrorCode::InvalidRepeatOp,
                    &last_repeat[..last_repeat.len() - after.len()],
                ));
            }
        }
        let expr = &before[..before.len() - after.len()];
        let sub = match self.stack.pop() {
            Some(Frame::Regexp(sub)) => sub,
            Some(frame) => {
                self.stack.push(frame);
                return Err(self.error(ErrorCode::MissingRepeatArgument, expr));
            }
            None => return Err(self.error(ErrorCode::MissingRepeatArgument, expr)),
        };

        self.new_regexp();
        let sub = Box::new(sub);
        let node = match kind {
            RepeatOp::Star => Node::Star(sub),
            RepeatOp::Plus => Node::Plus(sub),
            RepeatOp::Quest => Node::Quest(sub),
            RepeatOp::Repeat => Node::Repeat { sub, min, max },
        };
        let re = Regexp { flags, node };
        self.check_limits(&re)?;

        let at_least_two = min >= 2 || matches!(max, RepeatMax::Bounded(max) if max >= 2);
        if kind == RepeatOp::Repeat && at_least_two && !re.repeat_is_valid(1000) {
            return Err(self.error(ErrorCode::InvalidRepeatSize, expr));
        }
        self.stack.push(Frame::Regexp(re));
        Ok(after)
    }

    /// Takes the regexps above the topmost pseudo-operator off the stack.
    fn pop_operands(&mut self) -> Vec<Regexp> {
        let start = self
            .stack
            .iter()
            .rposition(|frame| !matches!(frame, Frame::Regexp(_)))
            .map_or(0, |pseudo| pseudo + 1);
        self.stack
            .drain(start..)
            .filter_map(|frame| match frame {
                Frame::Regexp(re) => Some(re),
                _ => None,
            })
            .collect()
    }

    /// Go `concat`: replaces the top of the stack (above the topmost `|` or `(`) with its concatenation.
    fn concat(&mut self) -> Result<(), SyntaxError> {
        self.maybe_concat(PendingRune::Nothing);
        let subs = self.pop_operands();
        if subs.is_empty() {
            // Empty concatenation is special case.
            self.new_regexp();
            return self.push(Regexp {
                flags: Flags::default(),
                node: Node::EmptyMatch,
            });
        }
        let re = self.collapse(subs, CollapseOp::Concat)?;
        self.push(re)
    }

    /// Go `alternate`: replaces the top of the stack (above the topmost `(`) with its alternation.
    fn alternate(&mut self) -> Result<(), SyntaxError> {
        let mut subs = self.pop_operands();
        // Make sure the top class is clean; all the others already are (see swap_vertical_bar).
        if let Some(last) = subs.last_mut() {
            last.clean_alt();
        }
        if subs.is_empty() {
            self.new_regexp();
            return self.push(Regexp {
                flags: Flags::default(),
                node: Node::NoMatch,
            });
        }
        let re = self.collapse(subs, CollapseOp::Alternate)?;
        self.push(re)
    }

    /// Go `collapse`: applies the op to `subs`, hoisting nested nodes of the same op.
    fn collapse(&mut self, subs: Vec<Regexp>, kind: CollapseOp) -> Result<Regexp, SyntaxError> {
        let mut subs = subs;
        if subs.len() == 1
            && let Some(only) = subs.pop()
        {
            return Ok(only);
        }
        self.new_regexp();
        let mut flat = Vec::with_capacity(subs.len());
        for sub in subs {
            match (kind, sub.node) {
                (CollapseOp::Concat, Node::Concat(inner))
                | (CollapseOp::Alternate, Node::Alternate(inner)) => {
                    flat.extend(inner);
                    self.free += 1;
                }
                (_, node) => flat.push(Regexp {
                    flags: sub.flags,
                    node,
                }),
            }
        }
        match kind {
            CollapseOp::Concat => Ok(Regexp {
                flags: Flags::default(),
                node: Node::Concat(flat),
            }),
            CollapseOp::Alternate => {
                let mut factored = self.factor(flat)?;
                if factored.len() == 1
                    && let Some(only) = factored.pop()
                {
                    self.free += 1;
                    return Ok(only);
                }
                Ok(Regexp {
                    flags: Flags::default(),
                    node: Node::Alternate(factored),
                })
            }
        }
    }

    /// Go `factor`: factors common prefixes out of the alternation list `subs`.
    ///
    /// For example, ABC|ABD|AEF|BCX|BCY simplifies by literal prefix extraction to
    /// A(B(C|D)|EF)|BC(X|Y), which simplifies by character class introduction to A(B[CD]|EF)|BC[XY].
    fn factor(&mut self, subs: Vec<Regexp>) -> Result<Vec<Regexp>, SyntaxError> {
        if subs.len() < 2 {
            return Ok(subs);
        }

        // Round 1: factor out common literal prefixes.
        let mut sub = subs;
        let mut out = Vec::with_capacity(sub.len());
        let mut prefix_runes: Vec<Rune> = Vec::new();
        let mut prefix_flags = Flags::default();
        let mut start = 0;
        for i in 0..=sub.len() {
            // Invariant: sub[start..i] all begin with prefix_runes as modified by prefix_flags.
            let mut next_runes = Vec::new();
            let mut next_flags = Flags::default();
            if let Some(re) = sub.get(i) {
                let (runes, flags) = re.leading_string();
                if flags == prefix_flags {
                    let same = prefix_runes
                        .iter()
                        .zip(runes)
                        .take_while(|(a, b)| a == b)
                        .count();
                    if same > 0 {
                        // Matches at least one rune in the current range: keep going around.
                        prefix_runes.truncate(same);
                        continue;
                    }
                }
                next_runes = runes.to_vec();
                next_flags = flags;
            }

            // sub[start..i] all begin with prefix_runes, but sub[i] does not even begin with its first rune.
            if i == start + 1 {
                // Just one: don't bother factoring.
                out.push(std::mem::replace(&mut sub[start], HOLE));
            } else if i > start + 1 {
                // Construct the factored form prefix(suffix1|suffix2|...).
                self.new_regexp();
                let prefix = Regexp {
                    flags: prefix_flags,
                    node: Node::Literal(Literal(prefix_runes.clone())),
                };
                let mut suffixes = Vec::with_capacity(i - start);
                for slot in &mut sub[start..i] {
                    let re =
                        std::mem::replace(slot, HOLE).remove_leading_string(prefix_runes.len());
                    suffixes.push(re);
                }
                for re in &suffixes {
                    self.check_limits(re)?;
                }
                let suffix = self.collapse(suffixes, CollapseOp::Alternate)?;
                self.new_regexp();
                out.push(Regexp {
                    flags: Flags::default(),
                    node: Node::Concat(vec![prefix, suffix]),
                });
            }

            // Prepare for the next iteration.
            start = i;
            prefix_runes = next_runes;
            prefix_flags = next_flags;
        }

        // Round 2: factor out common simple prefixes, just the first piece of each concatenation.
        // Complex subexpressions (e.g. involving quantifiers) are not safe to factor because that
        // collapses their distinct paths through the automaton.
        let mut sub = out;
        let mut out = Vec::with_capacity(sub.len());
        let mut start = 0;
        for i in 0..=sub.len() {
            // Invariant: sub[start..i] all begin with the leading regexp of sub[start].
            if i > start
                && let Some(next) = sub.get(i)
                && let LeadingRegexp::Present(first) = sub[start].leading_regexp()
                && let LeadingRegexp::Present(next_first) = next.leading_regexp()
                && first == next_first
                && (first.is_char_class()
                    || matches!(&first.node, Node::Repeat { sub, min, max: RepeatMax::Bounded(max) }
                        if min == max && sub.is_char_class()))
            {
                continue;
            }

            if i == start + 1 {
                // Just one: don't bother factoring.
                out.push(std::mem::replace(&mut sub[start], HOLE));
            } else if i > start + 1 {
                let prefix = match sub[start].leading_regexp() {
                    LeadingRegexp::Present(prefix) => prefix.clone(),
                    LeadingRegexp::Absent => Regexp {
                        flags: Flags::default(),
                        node: Node::EmptyMatch,
                    },
                };
                let mut suffixes = Vec::with_capacity(i - start);
                for (j, slot) in sub[start..i].iter_mut().enumerate() {
                    let re = std::mem::replace(slot, HOLE);
                    // Go's node recycling (the prefix came from sub[start]).
                    let recycled = j != 0;
                    match &re.node {
                        Node::Concat(subs) if !subs.is_empty() => {
                            self.free += usize::from(recycled) + usize::from(subs.len() == 2);
                        }
                        _ => {
                            self.free += usize::from(recycled);
                            self.new_regexp();
                        }
                    }
                    suffixes.push(re.remove_leading_regexp());
                }
                for re in &suffixes {
                    self.check_limits(re)?;
                }
                let suffix = self.collapse(suffixes, CollapseOp::Alternate)?;
                self.new_regexp();
                out.push(Regexp {
                    flags: Flags::default(),
                    node: Node::Concat(vec![prefix, suffix]),
                });
            }

            start = i;
        }

        // Round 3: collapse runs of single literals into character classes.
        let mut sub = out;
        let mut out = Vec::with_capacity(sub.len());
        let mut start = 0;
        for i in 0..=sub.len() {
            // Invariant: sub[start..i] are literal runes or character classes.
            if sub.get(i).is_some_and(Regexp::is_char_class) {
                continue;
            }

            // sub[i] is not a char or char class; emit the class for sub[start..i]...
            if i == start + 1 {
                out.push(std::mem::replace(&mut sub[start], HOLE));
            } else if i > start + 1 {
                // Make a new class, starting with the most complex regexp in sub[start..i].
                let mut max = start;
                for j in start + 1..i {
                    let (current, candidate) = (&sub[max], &sub[j]);
                    let (current_op, candidate_op) =
                        (current.node.op_order(), candidate.node.op_order());
                    if current_op < candidate_op
                        || (current_op == candidate_op && current.rune_len() < candidate.rune_len())
                    {
                        max = j;
                    }
                }
                sub.swap(start, max);
                let mut class = std::mem::replace(&mut sub[start], HOLE);
                for slot in &mut sub[start + 1..i] {
                    let src = std::mem::replace(slot, HOLE);
                    class.merge_char_class(&src);
                    self.free += 1;
                }
                class.clean_alt();
                out.push(class);
            }

            // ... and then emit sub[i].
            if let Some(slot) = sub.get_mut(i) {
                out.push(std::mem::replace(slot, HOLE));
            }
            start = i + 1;
        }

        // Round 4: collapse runs of empty matches into a single empty match.
        let mut collapsed = Vec::with_capacity(out.len());
        let mut rest = out.into_iter().peekable();
        while let Some(re) = rest.next() {
            if matches!(re.node, Node::EmptyMatch)
                && rest
                    .peek()
                    .is_some_and(|next| matches!(next.node, Node::EmptyMatch))
            {
                continue;
            }
            collapsed.push(re);
        }
        Ok(collapsed)
    }

    /// Go `parseRepeat`: parses {min} (max=min), {min,} (unbounded) or {min,max}.
    fn parse_repeat<'s>(&self, s: &'s str) -> RepeatSyntax<'s> {
        let Some(s) = s.strip_prefix('{') else {
            return RepeatSyntax::Literal;
        };
        let IntSyntax::Int {
            value: min,
            rest: mut s,
        } = self.parse_int(s)
        else {
            return RepeatSyntax::Literal;
        };
        if s.is_empty() {
            return RepeatSyntax::Literal;
        }
        let max = match s.strip_prefix(',') {
            None => RepeatMax::Bounded(min),
            Some(rest) => {
                s = rest;
                if s.is_empty() {
                    return RepeatSyntax::Literal;
                }
                if s.starts_with('}') {
                    RepeatMax::Unbounded
                } else {
                    let IntSyntax::Int { value, rest } = self.parse_int(s) else {
                        return RepeatSyntax::Literal;
                    };
                    s = rest;
                    RepeatMax::Bounded(value)
                }
            }
        };
        match s.strip_prefix('}') {
            Some(rest) => RepeatSyntax::Repeat { min, max, rest },
            None => RepeatSyntax::Literal,
        }
    }

    /// Go `parsePerlFlags`: a flag setting or non-capturing group or both, like (?i) or (?: or (?i:,
    /// or a named capture. `s` begins with "(?".
    fn parse_perl_flags<'s>(&mut self, s: &'s str) -> Result<&'s str, SyntaxError> {
        let t = s;
        let bytes = t.as_bytes();

        // Named captures: (?P<name>expr) and (?<name>expr).
        let starts_with_p = bytes.len() > 4 && bytes[2] == b'P' && bytes[3] == b'<';
        let starts_with_name = bytes.len() > 3 && bytes[2] == b'<';
        if starts_with_p || starts_with_name {
            let expr_start = if starts_with_name { 3 } else { 4 };
            let Some(end) = t.find('>') else {
                return Err(self.error(ErrorCode::InvalidNamedCapture, s));
            };
            let capture = &t[..=end];
            let name = &t[expr_start..end];
            if name.is_empty() || !name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric()) {
                return Err(self.error(ErrorCode::InvalidNamedCapture, capture));
            }
            self.num_cap += 1;
            let group = Group::Capturing(
                CaptureIndex(self.num_cap),
                CaptureName::Named(name.to_owned()),
            );
            self.push_pseudo(Frame::LeftParen {
                group,
                saved_flags: self.flags,
            })?;
            return Ok(&t[end + 1..]);
        }

        // Non-capturing group. Might also twiddle Perl flags.
        let mut t = &t[2..];
        let mut flags = self.flags;
        let mut negated = false;
        let mut saw_flag = false;
        while let Some(c) = t.chars().next() {
            t = &t[c.len_utf8()..];
            match c {
                'i' => {
                    flags = flags | Flags::FOLD_CASE;
                    saw_flag = true;
                }
                'm' => {
                    flags = flags.without(Flags::ONE_LINE);
                    saw_flag = true;
                }
                's' => {
                    flags = flags | Flags::DOT_NL;
                    saw_flag = true;
                }
                'U' => {
                    flags = flags | Flags::NON_GREEDY;
                    saw_flag = true;
                }
                // Switch to negation.
                '-' => {
                    if negated {
                        break;
                    }
                    negated = true;
                    // Invert flags so that setting above turns into clearing and vice versa.
                    flags = Flags(!flags.0);
                    saw_flag = false;
                }
                // End of flags, starting a group or not.
                ':' | ')' => {
                    if negated {
                        if !saw_flag {
                            break;
                        }
                        flags = Flags(!flags.0);
                    }
                    if c == ':' {
                        // Open a new group.
                        self.push_pseudo(Frame::LeftParen {
                            group: Group::NonCapturing,
                            saved_flags: self.flags,
                        })?;
                    }
                    self.flags = flags;
                    return Ok(t);
                }
                _ => break,
            }
        }
        Err(self.error(ErrorCode::InvalidPerlOp, &s[..s.len() - t.len()]))
    }

    /// Go `parseInt`: a decimal integer without leading zeros. Values of 10^8 and more are
    /// reported as `u32::MAX` (Go's -1), which every caller rejects as too big.
    fn parse_int<'s>(&self, s: &'s str) -> IntSyntax<'s> {
        let bytes = s.as_bytes();
        if !bytes.first().is_some_and(u8::is_ascii_digit) {
            return IntSyntax::Invalid;
        }
        // Disallow leading zeros.
        if bytes.len() >= 2 && bytes[0] == b'0' && bytes[1].is_ascii_digit() {
            return IntSyntax::Invalid;
        }
        let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
        let mut value: u32 = 0;
        for &digit in &bytes[..digits] {
            // Avoid overflow.
            if value >= INT_LIMIT {
                value = u32::MAX;
                break;
            }
            value = value * 10 + u32::from(digit - b'0');
        }
        IntSyntax::Int {
            value,
            rest: &s[digits..],
        }
    }

    /// Go `parseVerticalBar`.
    fn parse_vertical_bar(&mut self) -> Result<(), SyntaxError> {
        self.concat()?;
        // The concatenation just parsed is on top of the stack. If it sits above a vertical bar,
        // swap it below (things below a vertical bar become an alternation); otherwise push one.
        if self.swap_vertical_bar() == VerticalBarSwap::Unchanged {
            self.push_pseudo(Frame::VerticalBar)?;
        }
        Ok(())
    }

    /// Go `swapVerticalBar`: if the top of the stack is an element followed by a vertical bar,
    /// swaps the two.
    fn swap_vertical_bar(&mut self) -> VerticalBarSwap {
        let n = self.stack.len();
        // If above and below the vertical bar are literals or classes, merge them into one class.
        if n >= 3
            && matches!(self.stack[n - 2], Frame::VerticalBar)
            && matches!(&self.stack[n - 1], Frame::Regexp(re) if re.is_char_class())
            && matches!(&self.stack[n - 3], Frame::Regexp(re) if re.is_char_class())
            && let Some(Frame::Regexp(mut re1)) = self.stack.pop()
        {
            if let Frame::Regexp(re3) = &mut self.stack[n - 3] {
                // Make re3 the more complex of the two.
                if re1.node.op_order() > re3.node.op_order() {
                    std::mem::swap(re3, &mut re1);
                }
                re3.merge_char_class(&re1);
            }
            self.free += 1;
            return VerticalBarSwap::Swapped;
        }

        if n >= 2 && matches!(self.stack[n - 2], Frame::VerticalBar) {
            if n >= 3
                && let Frame::Regexp(re) = &mut self.stack[n - 3]
            {
                // Now out of reach: clean opportunistically.
                re.clean_alt();
            }
            self.stack.swap(n - 2, n - 1);
            return VerticalBarSwap::Swapped;
        }
        VerticalBarSwap::Unchanged
    }

    /// Go `parseRightParen`.
    fn parse_right_paren(&mut self) -> Result<(), SyntaxError> {
        self.concat()?;
        if self.swap_vertical_bar() == VerticalBarSwap::Swapped {
            // Pop the vertical bar.
            self.stack.pop();
        }
        self.alternate()?;

        if self.stack.len() < 2 {
            return Err(self.error(ErrorCode::UnexpectedParen, self.whole));
        }
        let (Some(Frame::Regexp(re1)), Some(Frame::LeftParen { group, saved_flags })) =
            (self.stack.pop(), self.stack.pop())
        else {
            return Err(self.error(ErrorCode::UnexpectedParen, self.whole));
        };
        // Restore the flags at the time of the paren.
        self.flags = saved_flags;
        match group {
            // Just for grouping.
            Group::NonCapturing => self.push(re1),
            Group::Capturing(index, name) => self.push(Regexp {
                flags: saved_flags,
                node: Node::Capture {
                    index,
                    name,
                    sub: Box::new(re1),
                },
            }),
        }
    }

    /// Go `parseEscape`: an escape sequence at the beginning of `s`.
    fn parse_escape<'s>(&self, s: &'s str) -> Result<(Rune, &'s str), SyntaxError> {
        let t = &s[1..];
        let Some(c) = t.chars().next() else {
            return Err(self.error(ErrorCode::TrailingBackslash, ""));
        };
        let mut t = &t[c.len_utf8()..];
        let invalid = |t: &str| self.error(ErrorCode::InvalidEscape, &s[..s.len() - t.len()]);
        let is_octal = |t: &str| {
            t.as_bytes()
                .first()
                .is_some_and(|b| (b'0'..=b'7').contains(b))
        };

        match c {
            // Octal escapes; a single non-zero digit is a backreference, not supported.
            '1'..='7' | '0' => {
                if c != '0' && !is_octal(t) {
                    return Err(invalid(t));
                }
                // Consume up to three octal digits; already have one.
                let mut rune = u32::from(c) - u32::from('0');
                for _ in 1..3 {
                    if !is_octal(t) {
                        break;
                    }
                    rune = rune * 8 + u32::from(t.as_bytes()[0] - b'0');
                    t = &t[1..];
                }
                Ok((Rune(rune), t))
            }
            // Hexadecimal escapes.
            'x' => {
                let Some(c) = t.chars().next() else {
                    return Err(invalid(t));
                };
                t = &t[c.len_utf8()..];
                if c == '{' {
                    // Any number of hex digits in braces, at least one.
                    let mut digits = 0;
                    let mut rune: u32 = 0;
                    loop {
                        let Some(c) = t.chars().next() else {
                            return Err(invalid(t));
                        };
                        t = &t[c.len_utf8()..];
                        if c == '}' {
                            break;
                        }
                        let Some(value) = c.to_digit(16) else {
                            return Err(invalid(t));
                        };
                        rune = rune * 16 + value;
                        if rune > MAX_RUNE {
                            return Err(invalid(t));
                        }
                        digits += 1;
                    }
                    if digits == 0 {
                        return Err(invalid(t));
                    }
                    return Ok((Rune(rune), t));
                }

                // Easy case: two hex digits.
                let x = c.to_digit(16);
                let y = match t.chars().next() {
                    Some(c) => {
                        t = &t[c.len_utf8()..];
                        c.to_digit(16)
                    }
                    None => None,
                };
                match (x, y) {
                    (Some(x), Some(y)) => Ok((Rune(x * 16 + y), t)),
                    _ => Err(invalid(t)),
                }
            }
            // C escapes. There is no \b, so that Perl's word boundary is not misparsed as a backspace.
            'a' => Ok((Rune(0x07), t)),
            'f' => Ok((Rune(0x0C), t)),
            'n' => Ok((Rune::from('\n'), t)),
            'r' => Ok((Rune::from('\r'), t)),
            't' => Ok((Rune::from('\t'), t)),
            'v' => Ok((Rune(0x0B), t)),
            // Escaped non-word characters are always themselves.
            c if c.is_ascii() && !c.is_ascii_alphanumeric() => Ok((Rune::from(c), t)),
            _ => Err(invalid(t)),
        }
    }

    /// Go `parseClassChar`.
    fn parse_class_char<'s>(
        &self,
        s: &'s str,
        whole_class: &str,
    ) -> Result<(Rune, &'s str), SyntaxError> {
        let Some(c) = s.chars().next() else {
            return Err(self.error(ErrorCode::MissingBracket, whole_class));
        };
        // Allow regular escape sequences even though many need not be escaped in this context.
        if c == '\\' {
            return self.parse_escape(s);
        }
        Ok((Rune::from(c), &s[c.len_utf8()..]))
    }

    /// Go `parsePerlClassEscape`: a leading Perl class escape like \d.
    fn parse_perl_class_escape<'s>(&self, s: &'s str, class: &mut CharClass) -> ClassSyntax<'s> {
        if self.flags.state(Flags::PERL_X) == FlagState::Clear || !s.starts_with('\\') {
            return ClassSyntax::NotMatched;
        }
        let Some(name) = s.get(..2) else {
            return ClassSyntax::NotMatched;
        };
        match CharGroup::perl(name) {
            CharGroupLookup::Found(group) => {
                self.append_group(class, group);
                ClassSyntax::Consumed(&s[2..])
            }
            CharGroupLookup::Unknown => ClassSyntax::NotMatched,
        }
    }

    /// Go `parseNamedClass`: a leading POSIX class like [:alnum:].
    fn parse_named_class<'s>(
        &self,
        s: &'s str,
        class: &mut CharClass,
    ) -> Result<ClassSyntax<'s>, SyntaxError> {
        if !s.starts_with("[:") {
            return Ok(ClassSyntax::NotMatched);
        }
        let Some(end) = s[2..].find(":]") else {
            return Ok(ClassSyntax::NotMatched);
        };
        let end = end + 2;
        let (name, rest) = (&s[..end + 2], &s[end + 2..]);
        match CharGroup::posix(name) {
            CharGroupLookup::Found(group) => {
                self.append_group(class, group);
                Ok(ClassSyntax::Consumed(rest))
            }
            CharGroupLookup::Unknown => Err(self.error(ErrorCode::InvalidCharRange, name)),
        }
    }

    /// Go `appendGroup`.
    fn append_group(&self, class: &mut CharClass, group: CharGroup) {
        let ranges = CharClass(
            group
                .class
                .iter()
                .map(|&(lo, hi)| RuneRange {
                    lo: Rune(lo),
                    hi: Rune(hi),
                })
                .collect(),
        );
        let ranges = match self.flags.state(Flags::FOLD_CASE) {
            FlagState::Clear => ranges,
            FlagState::Set => {
                let mut folded = CharClass::default();
                folded.push_folded_class(&ranges);
                folded.clean();
                folded
            }
        };
        match group.polarity {
            Polarity::Positive => class.push_class(&ranges),
            Polarity::Negated => class.push_negated_class(&ranges),
        }
    }

    /// Go `parseUnicodeClass`: a leading Unicode class like \p{Han}.
    fn parse_unicode_class<'s>(
        &self,
        s: &'s str,
        class: &mut CharClass,
    ) -> Result<ClassSyntax<'s>, SyntaxError> {
        let bytes = s.as_bytes();
        if self.flags.state(Flags::UNICODE_GROUPS) == FlagState::Clear
            || bytes.len() < 2
            || bytes[0] != b'\\'
            || (bytes[1] != b'p' && bytes[1] != b'P')
        {
            return Ok(ClassSyntax::NotMatched);
        }

        // Committed to parse or return an error.
        let mut polarity = if bytes[1] == b'P' {
            Polarity::Negated
        } else {
            Polarity::Positive
        };
        let after = &s[2..];
        // Go decodes an empty rest as U+FFFD of width 0.
        let (c, t) = match after.chars().next() {
            Some(c) => (c, &after[c.len_utf8()..]),
            None => (char::REPLACEMENT_CHARACTER, after),
        };
        let (seq, mut name, t) = if c != '{' {
            // Single-letter name.
            let seq = &s[..s.len() - t.len()];
            (seq, &seq[2..], t)
        } else {
            // Name is in braces.
            let Some(end) = s.find('}') else {
                return Err(self.error(ErrorCode::InvalidCharRange, s));
            };
            (&s[..=end], &s[3..end], &s[end + 1..])
        };

        // Group can have leading negation too: \p{^Han} == \P{Han}, \P{^Han} == \p{Han}.
        if let Some(rest) = name.strip_prefix('^') {
            polarity = polarity.flipped();
            name = rest;
        }

        let UnicodeClassLookup::Found(unicode) = UnicodeClass::lookup(name) else {
            return Err(self.error(ErrorCode::InvalidCharRange, seq));
        };
        match (self.flags.state(Flags::FOLD_CASE), polarity) {
            (FlagState::Set, polarity) => {
                // Fold and clean the class in a temporary class.
                let mut folded = CharClass::default();
                folded.push_folded_class(&unicode.ranges);
                folded.clean();
                match polarity {
                    Polarity::Positive => class.push_class(&folded),
                    Polarity::Negated => class.push_negated_class(&folded),
                }
            }
            (FlagState::Clear, Polarity::Positive) => class.push_class(&unicode.ranges),
            (FlagState::Clear, Polarity::Negated) => class.push_negated_class(&unicode.ranges),
        }
        Ok(ClassSyntax::Consumed(t))
    }

    /// Go `parseClass`: a bracketed character class at the beginning of `s`, pushed onto the stack.
    fn parse_class<'s>(&mut self, s: &'s str) -> Result<&'s str, SyntaxError> {
        let mut t = &s[1..]; // chop [
        let flags = self.flags;
        self.new_regexp();
        let mut class = CharClass::default();

        let mut polarity = Polarity::Positive;
        if let Some(rest) = t.strip_prefix('^') {
            polarity = Polarity::Negated;
            t = rest;
            // If the class does not match \n, add it here so that negation later does the right thing.
            if self.flags.state(Flags::CLASS_NL) == FlagState::Clear {
                let newline = Rune::from('\n');
                class.0.push(RuneRange {
                    lo: newline,
                    hi: newline,
                });
            }
        }

        let mut first = true; // ] and - are okay as the first char in the class
        while t.is_empty() || !t.starts_with(']') || first {
            // POSIX: - is only okay unescaped as first or last in class. Perl: - is okay anywhere.
            let bytes = t.as_bytes();
            if bytes.first() == Some(&b'-')
                && self.flags.state(Flags::PERL_X) == FlagState::Clear
                && !first
                && (bytes.len() == 1 || bytes[1] != b']')
            {
                let size = t[1..].chars().next().map_or(0, char::len_utf8);
                return Err(self.error(ErrorCode::InvalidCharRange, &t[..1 + size]));
            }
            first = false;

            // Look for POSIX [:alnum:] etc.
            if t.len() > 2
                && t.starts_with("[:")
                && let ClassSyntax::Consumed(rest) = self.parse_named_class(t, &mut class)?
            {
                t = rest;
                continue;
            }

            // Look for Unicode character group like \p{Han}.
            if let ClassSyntax::Consumed(rest) = self.parse_unicode_class(t, &mut class)? {
                t = rest;
                continue;
            }

            // Look for Perl character class symbols (extension).
            if let ClassSyntax::Consumed(rest) = self.parse_perl_class_escape(t, &mut class) {
                t = rest;
                continue;
            }

            // Single character or simple range.
            let range = t;
            let (lo, rest) = self.parse_class_char(t, s)?;
            t = rest;
            let mut hi = lo;
            // [a-] means (a|-) so check for the final ].
            let bytes = t.as_bytes();
            if bytes.len() >= 2 && bytes[0] == b'-' && bytes[1] != b']' {
                t = &t[1..];
                let (upper, rest) = self.parse_class_char(t, s)?;
                t = rest;
                hi = upper;
                if hi < lo {
                    return Err(
                        self.error(ErrorCode::InvalidCharRange, &range[..range.len() - t.len()])
                    );
                }
            }
            match self.flags.state(Flags::FOLD_CASE) {
                FlagState::Clear => class.push_range(lo, hi),
                FlagState::Set => class.push_folded_range(lo, hi),
            }
        }
        t = &t[1..]; // chop ]

        class.clean();
        if polarity == Polarity::Negated {
            class.negate();
        }
        self.push(Regexp {
            flags,
            node: Node::CharClass(class),
        })?;
        Ok(t)
    }
}

impl Polarity {
    fn flipped(self) -> Polarity {
        match self {
            Polarity::Positive => Polarity::Negated,
            Polarity::Negated => Polarity::Positive,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(pattern: &str) -> Regexp {
        match Regexp::parse(pattern, Flags::PERL) {
            Ok(re) => re,
            Err(err) => panic!("{pattern:?} failed: {err:?}"),
        }
    }

    fn hir(pattern: &str) -> String {
        parse(pattern).to_hir().to_string()
    }

    fn error(pattern: &str, flags: Flags) -> (ErrorCode, String) {
        match Regexp::parse(pattern, flags) {
            Ok(re) => panic!("{pattern:?} parsed as {re:?}"),
            Err(err) => (err.code(), err.expr),
        }
    }

    fn perl_error(pattern: &str) -> (ErrorCode, String) {
        error(pattern, Flags::PERL)
    }

    fn literal(s: &str) -> Regexp {
        Regexp {
            flags: Flags::default(),
            node: Node::Literal(Literal::from(s)),
        }
    }

    fn class(ranges: &[(u32, u32)]) -> Regexp {
        Regexp {
            flags: Flags::default(),
            node: Node::CharClass(CharClass(
                ranges
                    .iter()
                    .map(|&(lo, hi)| RuneRange {
                        lo: Rune(lo),
                        hi: Rune(hi),
                    })
                    .collect(),
            )),
        }
    }

    fn concat(subs: Vec<Regexp>) -> Regexp {
        Regexp {
            flags: Flags::default(),
            node: Node::Concat(subs),
        }
    }

    #[test]
    fn merges_adjacent_runes_into_one_literal() {
        let re = parse("abc");
        assert_eq!(re, literal("abc"));
        assert_eq!(re.flags, Flags::PERL);
    }

    #[test]
    fn literal_flag_parses_metacharacters_verbatim() {
        let re = Regexp::parse("a.b(", Flags::LITERAL).unwrap();
        assert_eq!(re, literal("a.b("));
    }

    #[test]
    fn empty_pattern_is_empty_match() {
        assert!(matches!(parse("").node, Node::EmptyMatch));
        assert!(matches!(parse("(?:)").node, Node::EmptyMatch));
    }

    #[test]
    fn single_rune_alternation_becomes_class() {
        assert_eq!(parse("a|b|c"), class(&[(0x61, 0x63)]));
    }

    #[test]
    fn identical_alternatives_collapse() {
        assert_eq!(parse("a|a"), literal("a"));
    }

    #[test]
    fn factors_common_literal_prefix() {
        assert_eq!(
            parse("abc|abd"),
            concat(vec![literal("ab"), class(&[(0x63, 0x64)])])
        );
        assert_eq!(
            parse("ab|ac|ad"),
            concat(vec![literal("a"), class(&[(0x62, 0x64)])])
        );
    }

    #[test]
    fn factors_common_simple_leading_regexp() {
        assert_eq!(hir("a.b|a.c"), hir("a.[bc]"));
    }

    #[test]
    fn keeps_empty_alternatives() {
        assert_eq!(hir("x|"), "(?:x|(?:))");
        assert_eq!(hir("|x"), "(?:(?:)|x)");
    }

    #[test]
    fn parses_repetition_operators() {
        assert!(matches!(parse("a*").node, Node::Star(_)));
        assert!(matches!(parse("a+").node, Node::Plus(_)));
        assert!(matches!(parse("a?").node, Node::Quest(_)));
    }

    #[test]
    fn question_mark_after_operator_makes_it_non_greedy() {
        let re = parse("a+?");
        assert!(matches!(re.node, Node::Plus(_)));
        assert_eq!(re.flags.state(Flags::NON_GREEDY), FlagState::Set);
        assert_eq!(hir("a*?"), "a*?");
    }

    #[test]
    fn ungreedy_flag_swaps_greediness() {
        assert_eq!(
            parse("(?U)a+").flags.state(Flags::NON_GREEDY),
            FlagState::Set
        );
        assert_eq!(
            parse("(?U)a+?").flags.state(Flags::NON_GREEDY),
            FlagState::Clear
        );
    }

    #[test]
    fn parses_counted_repetitions() {
        let bounded = parse("a{2,4}");
        assert!(matches!(
            bounded.node,
            Node::Repeat {
                min: 2,
                max: RepeatMax::Bounded(4),
                ..
            }
        ));
        let exact = parse("a{3}");
        assert!(matches!(
            exact.node,
            Node::Repeat {
                min: 3,
                max: RepeatMax::Bounded(3),
                ..
            }
        ));
        let open = parse("a{2,}");
        assert!(matches!(
            open.node,
            Node::Repeat {
                min: 2,
                max: RepeatMax::Unbounded,
                ..
            }
        ));
    }

    #[test]
    fn malformed_braces_are_literal() {
        for pattern in ["a{", "a{1", "a{1,", "a{,2}", "a{01}", "a{x}"] {
            assert_eq!(parse(pattern), literal(pattern), "{pattern}");
        }
    }

    #[test]
    fn rejects_out_of_range_repeat_counts() {
        assert_eq!(
            perl_error("a{3,2}"),
            (ErrorCode::InvalidRepeatSize, "{3,2}".to_owned())
        );
        assert_eq!(
            perl_error("a{1001}"),
            (ErrorCode::InvalidRepeatSize, "{1001}".to_owned())
        );
        assert_eq!(
            perl_error("a{2,1001}"),
            (ErrorCode::InvalidRepeatSize, "{2,1001}".to_owned())
        );
        assert_eq!(
            perl_error("a{100000000}"),
            (ErrorCode::InvalidRepeatSize, "{100000000}".to_owned())
        );
    }

    #[test]
    fn accepts_repeat_count_at_limit() {
        assert!(matches!(
            parse("a{1000}").node,
            Node::Repeat { min: 1000, .. }
        ));
    }

    #[test]
    fn rejects_nested_repeats_expanding_past_limit() {
        assert_eq!(
            perl_error("((a{100}){100}){100}"),
            (ErrorCode::InvalidRepeatSize, "{100}".to_owned())
        );
        assert!(Regexp::parse("(a{10}){100}", Flags::PERL).is_ok());
    }

    #[test]
    fn rejects_stacked_repetition_operators_in_perl_mode() {
        assert_eq!(
            perl_error("a**"),
            (ErrorCode::InvalidRepeatOp, "**".to_owned())
        );
        assert_eq!(
            perl_error("a*+"),
            (ErrorCode::InvalidRepeatOp, "*+".to_owned())
        );
        assert_eq!(
            perl_error("a*??"),
            (ErrorCode::InvalidRepeatOp, "*??".to_owned())
        );
        assert_eq!(
            perl_error("a{2}{3}"),
            (ErrorCode::InvalidRepeatOp, "{2}{3}".to_owned())
        );
    }

    #[test]
    fn allows_stacked_repetition_operators_in_posix_mode() {
        let re = Regexp::parse("a**", Flags::POSIX).unwrap();
        assert!(matches!(re.node, Node::Star(ref sub) if matches!(sub.node, Node::Star(_))));
    }

    #[test]
    fn rejects_repetition_without_operand() {
        assert_eq!(
            perl_error("*"),
            (ErrorCode::MissingRepeatArgument, "*".to_owned())
        );
        assert_eq!(
            perl_error("(+)"),
            (ErrorCode::MissingRepeatArgument, "+".to_owned())
        );
        assert_eq!(
            perl_error("a|?"),
            (ErrorCode::MissingRepeatArgument, "?".to_owned())
        );
        assert_eq!(
            perl_error("{1}"),
            (ErrorCode::MissingRepeatArgument, "{1}".to_owned())
        );
    }

    #[test]
    fn numbers_captures_left_to_right() {
        let re = parse("(a)(?P<name>b)(?:c)");
        let Node::Concat(subs) = re.node else {
            panic!("expected a concatenation");
        };
        assert!(matches!(
            &subs[0].node,
            Node::Capture {
                index: CaptureIndex(1),
                name: CaptureName::Unnamed,
                ..
            }
        ));
        assert!(matches!(
            &subs[1].node,
            Node::Capture { index: CaptureIndex(2), name: CaptureName::Named(n), .. } if n == "name"
        ));
        assert_eq!(subs[2], literal("c"));
    }

    #[test]
    fn accepts_angle_bracket_named_capture() {
        assert!(matches!(
            parse("(?<n_1>a)").node,
            Node::Capture { name: CaptureName::Named(ref n), .. } if n == "n_1"
        ));
    }

    #[test]
    fn rejects_invalid_named_captures() {
        assert_eq!(
            perl_error("(?P<>a)"),
            (ErrorCode::InvalidNamedCapture, "(?P<>".to_owned())
        );
        assert_eq!(
            perl_error("(?P<a-b>a)"),
            (ErrorCode::InvalidNamedCapture, "(?P<a-b>".to_owned())
        );
        assert_eq!(
            perl_error("(?P<n"),
            (ErrorCode::InvalidNamedCapture, "(?P<n".to_owned())
        );
    }

    #[test]
    fn rejects_unbalanced_parentheses() {
        assert_eq!(perl_error("(a"), (ErrorCode::MissingParen, "(a".to_owned()));
        assert_eq!(perl_error("("), (ErrorCode::MissingParen, "(".to_owned()));
        assert_eq!(
            perl_error("a)"),
            (ErrorCode::UnexpectedParen, "a)".to_owned())
        );
        assert_eq!(
            perl_error(")"),
            (ErrorCode::UnexpectedParen, ")".to_owned())
        );
    }

    #[test]
    fn flag_groups_set_and_clear_flags() {
        let re = parse("(?i)a");
        assert_eq!(re.flags.state(Flags::FOLD_CASE), FlagState::Set);
        let re = parse("(?i)(?-i)a");
        assert_eq!(re.flags.state(Flags::FOLD_CASE), FlagState::Clear);
        assert!(matches!(parse("(?s).").node, Node::AnyChar));
        assert!(matches!(parse("(?m)^").node, Node::BeginLine));
    }

    #[test]
    fn scoped_flags_end_with_their_group() {
        assert_eq!(hir("(?i:a)b"), "(?:[Aa]b)");
        assert_eq!(hir("(?i-s:a.)."), hir("(?i:a)(?-s:.)."));
    }

    #[test]
    fn rejects_malformed_flag_groups() {
        assert_eq!(
            perl_error("(?z)"),
            (ErrorCode::InvalidPerlOp, "(?z".to_owned())
        );
        assert_eq!(
            perl_error("(?i-)"),
            (ErrorCode::InvalidPerlOp, "(?i-)".to_owned())
        );
        assert_eq!(
            perl_error("(?--i)"),
            (ErrorCode::InvalidPerlOp, "(?--".to_owned())
        );
        assert_eq!(
            perl_error("(?"),
            (ErrorCode::InvalidPerlOp, "(?".to_owned())
        );
        assert_eq!(
            perl_error("(?i"),
            (ErrorCode::InvalidPerlOp, "(?i".to_owned())
        );
    }

    #[test]
    fn question_paren_without_perl_extensions_is_missing_argument() {
        assert_eq!(
            error("(?i)a", Flags::POSIX),
            (ErrorCode::MissingRepeatArgument, "?".to_owned())
        );
    }

    #[test]
    fn case_folded_literal_stores_smallest_variant() {
        let re = parse("(?i)k");
        assert_eq!(
            re,
            Regexp {
                flags: Flags::FOLD_CASE,
                node: Node::Literal(Literal::from("K")),
            }
        );
        assert_eq!(re.to_hir().to_string(), "[Kk\u{212A}]");
    }

    #[test]
    fn two_case_variant_class_becomes_folded_literal() {
        let expected = Regexp {
            flags: Flags::FOLD_CASE,
            node: Node::Literal(Literal::from("A")),
        };
        assert_eq!(parse("[aA]"), expected);
        assert_eq!(parse("[Aa]"), expected);
        assert_eq!(parse("[Kk]"), class(&[(0x4B, 0x4B), (0x6B, 0x6B)]));
    }

    #[test]
    fn single_rune_class_becomes_literal() {
        assert_eq!(parse("[a]"), literal("a"));
        assert_eq!(parse("[a]bc"), literal("abc"));
    }

    #[test]
    fn caret_and_dollar_depend_on_one_line_flag() {
        let one_line = parse("^a$");
        let Node::Concat(subs) = one_line.node else {
            panic!("expected a concatenation");
        };
        assert!(matches!(subs[0].node, Node::BeginText));
        assert!(matches!(subs[2].node, Node::EndText));
        assert_eq!(subs[2].flags.state(Flags::WAS_DOLLAR), FlagState::Set);

        assert_eq!(hir("(?m)^a$"), "(?:(?m:^)a(?m:$))");
    }

    #[test]
    fn parses_perl_assertion_escapes() {
        assert_eq!(hir(r"\Aa\z"), r"(?:\Aa\z)");
        assert_eq!(hir(r"\bx\B"), r"(?:(?-u:\b)x(?-u:\B))");
        let end = parse(r"\z");
        assert_eq!(end.flags.state(Flags::WAS_DOLLAR), FlagState::Clear);
    }

    #[test]
    fn rejects_any_byte_escape() {
        assert_eq!(
            perl_error(r"\C"),
            (ErrorCode::InvalidEscape, r"\C".to_owned())
        );
    }

    #[test]
    fn quoted_section_is_literal() {
        assert_eq!(parse(r"\Qa.b\Ec"), literal("a.bc"));
        assert_eq!(parse(r"\Qa.b"), literal("a.b"));
        assert_eq!(parse(r"x\Q\E"), literal("x"));
    }

    #[test]
    fn parses_hex_escapes() {
        assert_eq!(parse(r"\x41"), literal("A"));
        assert_eq!(parse(r"\x{263a}"), literal("☺"));
        assert_eq!(parse(r"\x{10FFFF}"), literal("\u{10FFFF}"));
    }

    #[test]
    fn rejects_malformed_hex_escapes() {
        assert_eq!(
            perl_error(r"\x{110000}"),
            (ErrorCode::InvalidEscape, r"\x{110000".to_owned())
        );
        assert_eq!(
            perl_error(r"\x{}"),
            (ErrorCode::InvalidEscape, r"\x{}".to_owned())
        );
        assert_eq!(
            perl_error(r"\x{41"),
            (ErrorCode::InvalidEscape, r"\x{41".to_owned())
        );
        assert_eq!(
            perl_error(r"\x{4g}"),
            (ErrorCode::InvalidEscape, r"\x{4g".to_owned())
        );
        assert_eq!(
            perl_error(r"\x4"),
            (ErrorCode::InvalidEscape, r"\x4".to_owned())
        );
        assert_eq!(
            perl_error(r"\x"),
            (ErrorCode::InvalidEscape, r"\x".to_owned())
        );
        assert_eq!(
            perl_error(r"\xg1"),
            (ErrorCode::InvalidEscape, r"\xg1".to_owned())
        );
    }

    #[test]
    fn parses_octal_escapes() {
        assert_eq!(parse(r"\101"), literal("A"));
        assert_eq!(parse(r"\0"), literal("\0"));
        assert_eq!(parse(r"\12"), literal("\n"));
        assert_eq!(parse(r"\1011"), literal("A1"));
    }

    #[test]
    fn rejects_backreferences() {
        assert_eq!(
            perl_error(r"\1"),
            (ErrorCode::InvalidEscape, r"\1".to_owned())
        );
        assert_eq!(
            perl_error(r"\8"),
            (ErrorCode::InvalidEscape, r"\8".to_owned())
        );
    }

    #[test]
    fn parses_c_escapes() {
        assert_eq!(parse(r"\a\f\n\r\t\v"), literal("\u{07}\u{0C}\n\r\t\u{0B}"));
    }

    #[test]
    fn escaped_punctuation_is_itself() {
        assert_eq!(parse(r"\.\*\\\-"), literal(r".*\-"));
    }

    #[test]
    fn rejects_unknown_letter_escapes() {
        assert_eq!(
            perl_error(r"\q"),
            (ErrorCode::InvalidEscape, r"\q".to_owned())
        );
        assert_eq!(
            perl_error(r"\é"),
            (ErrorCode::InvalidEscape, r"\é".to_owned())
        );
    }

    #[test]
    fn rejects_trailing_backslash() {
        assert_eq!(
            perl_error("a\\"),
            (ErrorCode::TrailingBackslash, String::new())
        );
    }

    #[test]
    fn parses_perl_class_escapes() {
        assert_eq!(parse(r"\d"), class(&[(0x30, 0x39)]));
        assert_eq!(parse(r"\D"), class(&[(0, 0x2F), (0x3A, MAX_RUNE)]));
        assert_eq!(parse(r"[\d]"), class(&[(0x30, 0x39)]));
        assert_eq!(
            parse(r"[\s\d]"),
            class(&[(0x9, 0xA), (0xC, 0xD), (0x20, 0x20), (0x30, 0x39)])
        );
    }

    #[test]
    fn perl_class_escapes_need_perl_extensions() {
        assert_eq!(
            error(r"\d", Flags::POSIX),
            (ErrorCode::InvalidEscape, r"\d".to_owned())
        );
    }

    #[test]
    fn parses_bracketed_classes() {
        assert_eq!(parse("[a-c]"), class(&[(0x61, 0x63)]));
        assert_eq!(parse("[a-cx]"), class(&[(0x61, 0x63), (0x78, 0x78)]));
        assert_eq!(parse("[]a]"), class(&[(0x5D, 0x5D), (0x61, 0x61)]));
        assert_eq!(parse("[a-]"), class(&[(0x2D, 0x2D), (0x61, 0x61)]));
        assert_eq!(parse("[-a]"), class(&[(0x2D, 0x2D), (0x61, 0x61)]));
    }

    #[test]
    fn negated_class_includes_newline_only_with_class_nl() {
        assert_eq!(parse("[^a]"), class(&[(0, 0x60), (0x62, MAX_RUNE)]));
        let without_nl = Regexp::parse("[^a]", Flags::PERL_X).unwrap();
        assert_eq!(
            without_nl,
            class(&[(0, 0x9), (0xB, 0x60), (0x62, MAX_RUNE)])
        );
    }

    #[test]
    fn negated_newline_class_is_any_char_but_newline() {
        assert!(matches!(parse(r"[^\n]").node, Node::AnyCharNotNl));
    }

    #[test]
    fn case_folds_class_ranges() {
        let expected = Regexp {
            flags: Flags::FOLD_CASE,
            ..class(&[(0x41, 0x43), (0x61, 0x63)])
        };
        assert_eq!(parse("(?i)[a-c]"), expected);
    }

    #[test]
    fn parses_posix_named_classes() {
        assert_eq!(parse("[[:alpha:]]"), class(&[(0x41, 0x5A), (0x61, 0x7A)]));
        assert_eq!(parse("[[:^digit:]]"), class(&[(0, 0x2F), (0x3A, MAX_RUNE)]));
        assert_eq!(parse("[[:digit:]x]"), class(&[(0x30, 0x39), (0x78, 0x78)]));
    }

    #[test]
    fn rejects_unknown_posix_class() {
        assert_eq!(
            perl_error("[[:foo:]]"),
            (ErrorCode::InvalidCharRange, "[:foo:]".to_owned())
        );
    }

    #[test]
    fn rejects_reversed_class_range() {
        assert_eq!(
            perl_error("[z-a]"),
            (ErrorCode::InvalidCharRange, "z-a".to_owned())
        );
    }

    #[test]
    fn rejects_unclosed_class() {
        assert_eq!(
            perl_error("[a"),
            (ErrorCode::MissingBracket, "[a".to_owned())
        );
        assert_eq!(
            perl_error("[a-"),
            (ErrorCode::MissingBracket, "[a-".to_owned())
        );
        assert_eq!(
            perl_error("[^"),
            (ErrorCode::MissingBracket, "[^".to_owned())
        );
    }

    #[test]
    fn posix_mode_rejects_dash_in_middle_of_class() {
        assert_eq!(
            error("[a-b-c]", Flags::POSIX),
            (ErrorCode::InvalidCharRange, "-c".to_owned())
        );
        assert!(Regexp::parse("[a-b-c]", Flags::PERL).is_ok());
    }

    #[test]
    fn parses_unicode_classes() {
        let greek = parse(r"\p{Greek}");
        let Node::CharClass(ref ranges) = greek.node else {
            panic!("expected a class");
        };
        assert_eq!(
            ranges.0[0],
            RuneRange {
                lo: Rune(0x370),
                hi: Rune(0x373)
            }
        );

        let single = parse(r"\pL");
        assert!(matches!(single.node, Node::CharClass(_)));
    }

    #[test]
    fn negates_unicode_classes() {
        let negated = parse(r"\P{Greek}");
        assert_eq!(parse(r"\p{^Greek}"), negated);
        assert_eq!(parse(r"\P{^Greek}"), parse(r"\p{Greek}"));
        let Node::CharClass(ranges) = negated.node else {
            panic!("expected a class");
        };
        assert_eq!(
            ranges.0[0],
            RuneRange {
                lo: Rune(0),
                hi: Rune(0x36F)
            }
        );
    }

    #[test]
    fn parses_unicode_class_inside_brackets() {
        assert_eq!(parse(r"[\p{Greek}]"), parse(r"\p{Greek}"));
    }

    #[test]
    fn rejects_unknown_unicode_classes() {
        assert_eq!(
            perl_error(r"\p{Foo}"),
            (ErrorCode::InvalidCharRange, r"\p{Foo}".to_owned())
        );
        assert_eq!(
            perl_error(r"\p"),
            (ErrorCode::InvalidCharRange, r"\p".to_owned())
        );
        assert_eq!(
            perl_error(r"\pX"),
            (ErrorCode::InvalidCharRange, r"\pX".to_owned())
        );
        assert_eq!(
            perl_error(r"\p{Greek"),
            (ErrorCode::InvalidCharRange, r"\p{Greek".to_owned())
        );
    }

    #[test]
    fn dot_matches_newline_only_with_dot_nl() {
        assert!(matches!(parse(".").node, Node::AnyCharNotNl));
        assert!(matches!(
            Regexp::parse(".", Flags::MATCH_NL).unwrap().node,
            Node::AnyChar
        ));
    }

    #[test]
    fn rejects_too_deep_nesting() {
        let pattern = format!("{}a{}", "(".repeat(1001), ")".repeat(1001));
        assert_eq!(
            perl_error(&pattern),
            (ErrorCode::NestingDepth, pattern.clone())
        );
        let shallow = format!("{}a{}", "(".repeat(500), ")".repeat(500));
        assert!(Regexp::parse(&shallow, Flags::PERL).is_ok());
    }

    #[test]
    fn rejects_programs_too_large_to_compile() {
        let pattern = format!("b{{1000}}(?:{}){{1000}}", "a".repeat(4000));
        assert_eq!(perl_error(&pattern), (ErrorCode::Large, pattern.clone()));
    }

    #[test]
    fn displays_syntax_error_with_expression() {
        let err = Regexp::parse("a)", Flags::PERL).unwrap_err();
        assert_eq!(err.to_string(), r#"invalid regular expression "a)""#);
        assert_eq!(ErrorCode::UnexpectedParen.to_string(), "unexpected )");
    }

    #[test]
    fn compiled_size_counts_instructions() {
        assert_eq!(parse("abc").compiled_size(), 3);
        assert_eq!(parse("a*").compiled_size(), 3);
        assert_eq!(parse("a+").compiled_size(), 2);
        assert_eq!(parse("a{2,4}").compiled_size(), 6);
        assert_eq!(parse("a{3,}").compiled_size(), 4);
        assert_eq!(parse("^").compiled_size(), 1);
    }

    #[test]
    fn height_counts_nesting_levels() {
        assert_eq!(parse("a").height(), 1);
        assert_eq!(parse("(a*)b").height(), 4);
    }

    #[test]
    fn repeat_validity_multiplies_nested_counts() {
        let re = Regexp {
            flags: Flags::default(),
            node: Node::Repeat {
                sub: Box::new(parse("a{10}")),
                min: 0,
                max: RepeatMax::Bounded(100),
            },
        };
        assert!(re.repeat_is_valid(1000));
        assert!(!re.repeat_is_valid(999));
    }
}
