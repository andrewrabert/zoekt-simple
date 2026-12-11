//! The `case:` directive (Go `caseQ` and `setCase`).

use std::fmt::{self, Display, Formatter};
use std::str::FromStr;

use crate::parse::ParseError;
use crate::regex::{Flags, Literal, Node, Regexp, Rune};
use crate::text::{Case, RegexpQuery, Substring, TextQuery};

/// How a list's text atoms treat case (Go `caseQ.Flavor`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseMode {
    Yes,
    No,
    /// Case-sensitive when the pattern has upper-case ASCII letters.
    Auto,
}

impl Substring {
    pub(crate) fn apply_case(&mut self, mode: CaseMode) {
        self.case = match mode {
            CaseMode::Yes => Case::Sensitive,
            CaseMode::No => Case::Insensitive,
            CaseMode::Auto if self.pattern != self.pattern.to_ascii_lowercase() => Case::Sensitive,
            CaseMode::Auto => Case::Insensitive,
        };
    }
}

impl RegexpQuery {
    pub(crate) fn apply_case(&mut self, mode: CaseMode) {
        self.case = match mode {
            CaseMode::Yes => Case::Sensitive,
            CaseMode::No => Case::Insensitive,
            CaseMode::Auto if self.regexp != self.regexp.to_ascii_lowercase() => Case::Sensitive,
            CaseMode::Auto => Case::Insensitive,
        };
    }
}

impl TextQuery {
    pub(crate) fn apply_case(&mut self, mode: CaseMode) {
        match self {
            TextQuery::Substring(substring) => substring.apply_case(mode),
            TextQuery::Regexp(regexp) => regexp.apply_case(mode),
        }
    }
}

impl Regexp {
    /// Go `query.LowerRegexp`: lowers A-Z in every literal and class rune.
    pub(crate) fn to_ascii_lowercase(&self) -> Regexp {
        let lower = |rune: Rune| match char::from_u32(rune.0) {
            Some(c) if c.is_ascii_uppercase() => Rune(rune.0 + 32),
            _ => rune,
        };
        let node = match &self.node {
            Node::Literal(literal) => {
                Node::Literal(Literal(literal.0.iter().copied().map(lower).collect()))
            }
            Node::CharClass(class) => Node::CharClass(class.to_ascii_lowercase()),
            Node::Capture { index, name, sub } => Node::Capture {
                index: *index,
                name: name.clone(),
                sub: Box::new(sub.to_ascii_lowercase()),
            },
            Node::Star(sub) => Node::Star(Box::new(sub.to_ascii_lowercase())),
            Node::Plus(sub) => Node::Plus(Box::new(sub.to_ascii_lowercase())),
            Node::Quest(sub) => Node::Quest(Box::new(sub.to_ascii_lowercase())),
            Node::Repeat { sub, min, max } => Node::Repeat {
                sub: Box::new(sub.to_ascii_lowercase()),
                min: *min,
                max: *max,
            },
            Node::Concat(subs) => {
                Node::Concat(subs.iter().map(Regexp::to_ascii_lowercase).collect())
            }
            Node::Alternate(subs) => {
                Node::Alternate(subs.iter().map(Regexp::to_ascii_lowercase).collect())
            }
            node => node.clone(),
        };
        Regexp {
            flags: self.flags,
            node,
        }
    }
}

impl Regexp {
    /// The regexp Go parses from "(?i)" followed by this one's text: every literal and class
    /// also matches the case variants of its runes.
    pub(crate) fn case_folded(&self) -> Regexp {
        let (flags, node) = match &self.node {
            Node::Literal(literal) => (
                self.flags | Flags::FOLD_CASE,
                Node::Literal(literal.clone()),
            ),
            Node::CharClass(class) => (self.flags, Node::CharClass(class.case_folded())),
            Node::Capture { index, name, sub } => (
                self.flags,
                Node::Capture {
                    index: *index,
                    name: name.clone(),
                    sub: Box::new(sub.case_folded()),
                },
            ),
            Node::Star(sub) => (self.flags, Node::Star(Box::new(sub.case_folded()))),
            Node::Plus(sub) => (self.flags, Node::Plus(Box::new(sub.case_folded()))),
            Node::Quest(sub) => (self.flags, Node::Quest(Box::new(sub.case_folded()))),
            Node::Repeat { sub, min, max } => (
                self.flags,
                Node::Repeat {
                    sub: Box::new(sub.case_folded()),
                    min: *min,
                    max: *max,
                },
            ),
            Node::Concat(subs) => (
                self.flags,
                Node::Concat(subs.iter().map(Regexp::case_folded).collect()),
            ),
            Node::Alternate(subs) => (
                self.flags,
                Node::Alternate(subs.iter().map(Regexp::case_folded).collect()),
            ),
            node => (self.flags, node.clone()),
        };
        Regexp { flags, node }
    }
}

impl FromStr for CaseMode {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<CaseMode, ParseError> {
        match s {
            "yes" => Ok(CaseMode::Yes),
            "no" => Ok(CaseMode::No),
            "auto" => Ok(CaseMode::Auto),
            _ => Err(ParseError::UnknownCase { arg: s.to_owned() }),
        }
    }
}

impl Display for CaseMode {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CaseMode::Yes => "yes",
            CaseMode::No => "no",
            CaseMode::Auto => "auto",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regex::{CharClass, FlagState, RuneRange};
    use crate::text::Scope;

    fn substring(pattern: &str) -> Substring {
        Substring {
            pattern: pattern.to_owned(),
            case: Case::Insensitive,
            scope: Scope::Any,
        }
    }

    fn regexp_query(pattern: &str) -> RegexpQuery {
        RegexpQuery {
            regexp: Regexp::parse(pattern, Flags::PERL).unwrap(),
            case: Case::Insensitive,
            scope: Scope::Any,
        }
    }

    #[test]
    fn case_yes_makes_substring_sensitive() {
        let mut s = substring("foo");
        s.apply_case(CaseMode::Yes);
        assert_eq!(s.case, Case::Sensitive);
    }

    #[test]
    fn case_no_makes_substring_insensitive() {
        let mut s = substring("Foo");
        s.case = Case::Sensitive;
        s.apply_case(CaseMode::No);
        assert_eq!(s.case, Case::Insensitive);
    }

    #[test]
    fn case_auto_is_sensitive_only_with_ascii_uppercase() {
        let mut upper = substring("fOo");
        upper.apply_case(CaseMode::Auto);
        assert_eq!(upper.case, Case::Sensitive);

        let mut lower = substring("foo");
        lower.case = Case::Sensitive;
        lower.apply_case(CaseMode::Auto);
        assert_eq!(lower.case, Case::Insensitive);

        // Go's toLower only lowers A-Z.
        let mut non_ascii = substring("ÄÖ");
        non_ascii.apply_case(CaseMode::Auto);
        assert_eq!(non_ascii.case, Case::Insensitive);
    }

    #[test]
    fn case_auto_on_regexp_looks_at_literals_and_classes() {
        let mut literal = regexp_query("Fo+");
        literal.apply_case(CaseMode::Auto);
        assert_eq!(literal.case, Case::Sensitive);

        let mut class = regexp_query("[A-C]x+");
        class.apply_case(CaseMode::Auto);
        assert_eq!(class.case, Case::Sensitive);

        let mut lower = regexp_query("fo+[a-c]");
        lower.apply_case(CaseMode::Auto);
        assert_eq!(lower.case, Case::Insensitive);
    }

    #[test]
    fn case_yes_and_no_set_regexp_case() {
        let mut q = regexp_query("fo+");
        q.apply_case(CaseMode::Yes);
        assert_eq!(q.case, Case::Sensitive);
        q.apply_case(CaseMode::No);
        assert_eq!(q.case, Case::Insensitive);
    }

    #[test]
    fn applies_case_to_either_text_query() {
        let mut text = TextQuery::Substring(substring("Foo"));
        text.apply_case(CaseMode::Auto);
        assert!(matches!(
            text,
            TextQuery::Substring(Substring {
                case: Case::Sensitive,
                ..
            })
        ));

        let mut text = TextQuery::Regexp(regexp_query("Fo+"));
        text.apply_case(CaseMode::No);
        assert!(matches!(
            text,
            TextQuery::Regexp(RegexpQuery {
                case: Case::Insensitive,
                ..
            })
        ));
    }

    #[test]
    fn lowers_ascii_letters_throughout_regexp_tree() {
        let re = Regexp::parse("(AB|C[D-F])*X{2}Δ", Flags::PERL).unwrap();
        let expected = Regexp::parse("(ab|c[d-f])*x{2}Δ", Flags::PERL).unwrap();
        assert_eq!(re.to_ascii_lowercase(), expected);
    }

    #[test]
    fn lowers_class_range_ends_independently() {
        let class = CharClass(vec![RuneRange {
            lo: Rune::from('0'),
            hi: Rune::from('Z'),
        }]);
        let re = Regexp {
            flags: Flags::default(),
            node: Node::CharClass(class),
        };
        let Node::CharClass(lowered) = re.to_ascii_lowercase().node else {
            panic!("class stays a class");
        };
        assert_eq!(
            lowered,
            CharClass(vec![RuneRange {
                lo: Rune::from('0'),
                hi: Rune::from('z'),
            }])
        );
    }

    #[test]
    fn case_folds_literals_by_setting_fold_flag() {
        let re = Regexp::parse("ab", Flags::PERL).unwrap().case_folded();
        assert_eq!(re.flags.state(Flags::FOLD_CASE), FlagState::Set);
        assert_eq!(
            re.to_hir().to_string(),
            Regexp::parse("(?i)ab", Flags::PERL)
                .unwrap()
                .to_hir()
                .to_string()
        );
    }

    #[test]
    fn case_folds_nested_classes_and_repeats() {
        let re = Regexp::parse("(?:x[a-c])+y?", Flags::PERL).unwrap();
        assert_eq!(
            re.case_folded().to_hir().to_string(),
            "(?:(?:[Xx][A-Ca-c])+[Yy]?)"
        );
    }

    #[test]
    fn case_folds_negated_class_by_excluding_both_cases() {
        let re = Regexp::parse("[^a]", Flags::PERL).unwrap();
        let folded = re.case_folded();
        let expected = Regexp::parse("(?i)[^a]", Flags::PERL).unwrap();
        assert_eq!(
            folded,
            Regexp {
                flags: folded.flags,
                node: expected.node
            }
        );
    }

    #[test]
    fn parses_case_mode_names() {
        assert_eq!("yes".parse::<CaseMode>().unwrap(), CaseMode::Yes);
        assert_eq!("no".parse::<CaseMode>().unwrap(), CaseMode::No);
        assert_eq!("auto".parse::<CaseMode>().unwrap(), CaseMode::Auto);
    }

    #[test]
    fn rejects_unknown_case_mode() {
        let err = "YES".parse::<CaseMode>().unwrap_err();
        assert!(matches!(err, ParseError::UnknownCase { ref arg } if arg == "YES"));
    }

    #[test]
    fn displays_case_mode_names() {
        assert_eq!(CaseMode::Yes.to_string(), "yes");
        assert_eq!(CaseMode::No.to_string(), "no");
        assert_eq!(CaseMode::Auto.to_string(), "auto");
    }
}
