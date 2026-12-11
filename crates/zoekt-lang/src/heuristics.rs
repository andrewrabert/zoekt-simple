//! go-enry's rule-based content heuristics (data/rule, data/heuristics.go) and the table
//! Zoekt consults for an extension (languages.getLanguagesByContent).

use std::sync::LazyLock;

use regex::bytes::Regex;

use crate::language::{AliasKey, AliasLookup};
use crate::linguist::content::{CONTENT_HEURISTICS, heuristic_regex};
use crate::overrides::CLS_HEURISTICS;

/// One rule of a heuristic (go-enry rule.Heuristic): when it applies, the content is in one
/// of `languages` (names or aliases).
#[derive(Debug)]
pub(crate) struct Heuristic {
    pub(crate) languages: &'static [&'static str],
    pub(crate) rule: Rule,
}

/// go-enry rule.Always / rule.Or / rule.And / rule.Not.
#[derive(Debug)]
pub(crate) enum Rule {
    Always,
    Or(Matcher),
    And(&'static [Matcher]),
    Not(&'static [Matcher]),
}

/// go-enry rule.Matcher: a Linguist pattern by its index in HEURISTIC_PATTERNS (validated by
/// build.rs and compiled on first use, with Ruby's line anchors and ASCII classes, matching bytes),
/// a Zoekt pattern, or a nested heuristic.
#[derive(Debug)]
pub(crate) enum Matcher {
    Pattern(usize),
    Regex(&'static LazyLock<Regex>),
    Heuristic(&'static Heuristic),
}

/// The heuristics of one extension, tried in order (go-enry data.Heuristics).
#[derive(Debug)]
pub(crate) struct Heuristics(pub(crate) &'static [Heuristic]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Applies,
    DoesNotApply,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Evidence {
    Matched,
    Unmatched,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum ExtensionHeuristics {
    Defined(&'static Heuristics),
    Undefined,
}

impl Heuristic {
    pub(crate) const fn new(languages: &'static [&'static str], rule: Rule) -> Heuristic {
        Heuristic { languages, rule }
    }

    /// The rule's Match against the file's raw content bytes.
    fn verdict(&self, content: &[u8]) -> Verdict {
        match &self.rule {
            Rule::Always => Verdict::Applies,
            Rule::Or(matcher) => match matcher.evidence(content) {
                Evidence::Matched => Verdict::Applies,
                Evidence::Unmatched => Verdict::DoesNotApply,
            },
            Rule::And(matchers) => {
                let refuted = matchers
                    .iter()
                    .any(|matcher| matcher.evidence(content) == Evidence::Unmatched);
                if refuted {
                    Verdict::DoesNotApply
                } else {
                    Verdict::Applies
                }
            }
            Rule::Not(matchers) => {
                let refuted = matchers
                    .iter()
                    .any(|matcher| matcher.evidence(content) == Evidence::Matched);
                if refuted {
                    Verdict::DoesNotApply
                } else {
                    Verdict::Applies
                }
            }
        }
    }
}

impl Matcher {
    fn evidence(&self, content: &[u8]) -> Evidence {
        let matched = match self {
            Matcher::Pattern(index) => heuristic_regex(*index).is_match(content),
            Matcher::Regex(regex) => regex.is_match(content),
            Matcher::Heuristic(heuristic) => heuristic.verdict(content) == Verdict::Applies,
        };
        if matched {
            Evidence::Matched
        } else {
            Evidence::Unmatched
        }
    }
}

impl Heuristics {
    pub(crate) const fn new(heuristics: &'static [Heuristic]) -> Heuristics {
        Heuristics(heuristics)
    }

    /// The heuristics for a lowercased extension (with its '.'): Zoekt's sgExtraContentHeuristics
    /// first, then go-enry's data.ContentHeuristics.
    pub(crate) fn for_extension(extension: &str) -> ExtensionHeuristics {
        let extension = match extension {
            ".cls" => return ExtensionHeuristics::Defined(&CLS_HEURISTICS),
            // Zoekt maps ".c" to go-enry's ".h" heuristics.
            ".c" => ".h",
            other => other,
        };
        match CONTENT_HEURISTICS.get(extension) {
            Some(&heuristics) => ExtensionHeuristics::Defined(heuristics),
            None => ExtensionHeuristics::Undefined,
        }
    }

    /// go-enry Heuristics.Match: the languages of the first heuristic that applies, each name
    /// or alias resolved through go-enry's alias table (unknown ones are skipped).
    pub(crate) fn matching_languages(&self, content: &[u8]) -> Vec<&'static str> {
        let Some(heuristic) = self
            .0
            .iter()
            .find(|heuristic| heuristic.verdict(content) == Verdict::Applies)
        else {
            return Vec::new();
        };
        heuristic
            .languages
            .iter()
            .filter_map(
                |&language| match AliasKey::from(language).linguist_language() {
                    AliasLookup::Linguist(linguist) => Some(linguist),
                    AliasLookup::Unknown => None,
                },
            )
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static PYTHON_IMPORT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^import ").expect("valid test pattern"));
    static RUBY_REQUIRE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^require ").expect("valid test pattern"));

    #[test]
    fn always_rule_applies_to_any_content() {
        static RULES: [Heuristic; 1] = [Heuristic::new(&["Ruby"], Rule::Always)];
        assert_eq!(
            Heuristics::new(&RULES).matching_languages(b""),
            vec!["Ruby"]
        );
    }

    #[test]
    fn or_rule_applies_when_its_matcher_matches() {
        static RULES: [Heuristic; 1] = [Heuristic::new(
            &["Python"],
            Rule::Or(Matcher::Regex(&PYTHON_IMPORT)),
        )];
        let heuristics = Heuristics::new(&RULES);
        assert_eq!(
            heuristics.matching_languages(b"import os\n"),
            vec!["Python"]
        );
        assert!(heuristics.matching_languages(b"require 'x'\n").is_empty());
    }

    #[test]
    fn and_rule_needs_every_matcher() {
        static RULES: [Heuristic; 1] = [Heuristic::new(
            &["Python"],
            Rule::And(&[
                Matcher::Regex(&PYTHON_IMPORT),
                Matcher::Regex(&RUBY_REQUIRE),
            ]),
        )];
        let heuristics = Heuristics::new(&RULES);
        assert_eq!(
            heuristics.matching_languages(b"import a\nrequire b\n"),
            vec!["Python"]
        );
        assert!(heuristics.matching_languages(b"import a\n").is_empty());
    }

    #[test]
    fn not_rule_applies_when_no_matcher_matches() {
        static RULES: [Heuristic; 1] = [Heuristic::new(
            &["Ruby"],
            Rule::Not(&[Matcher::Regex(&PYTHON_IMPORT)]),
        )];
        let heuristics = Heuristics::new(&RULES);
        assert_eq!(heuristics.matching_languages(b"puts 1\n"), vec!["Ruby"]);
        assert!(heuristics.matching_languages(b"import os\n").is_empty());
    }

    #[test]
    fn empty_and_and_not_rules_apply() {
        static AND_RULES: [Heuristic; 1] = [Heuristic::new(&["Ruby"], Rule::And(&[]))];
        static NOT_RULES: [Heuristic; 1] = [Heuristic::new(&["Perl"], Rule::Not(&[]))];
        assert_eq!(
            Heuristics::new(&AND_RULES).matching_languages(b"x"),
            vec!["Ruby"]
        );
        assert_eq!(
            Heuristics::new(&NOT_RULES).matching_languages(b"x"),
            vec!["Perl"]
        );
    }

    #[test]
    fn nested_heuristic_matches_when_it_applies() {
        static PYTHON_RULE: Heuristic =
            Heuristic::new(&["Python"], Rule::Or(Matcher::Regex(&PYTHON_IMPORT)));
        static RULES: [Heuristic; 1] = [Heuristic::new(
            &["Ruby"],
            Rule::Or(Matcher::Heuristic(&PYTHON_RULE)),
        )];
        let heuristics = Heuristics::new(&RULES);
        assert_eq!(heuristics.matching_languages(b"import os\n"), vec!["Ruby"]);
        assert!(heuristics.matching_languages(b"puts 1\n").is_empty());
    }

    #[test]
    fn first_applying_heuristic_wins() {
        static RULES: [Heuristic; 3] = [
            Heuristic::new(&["Python"], Rule::Or(Matcher::Regex(&PYTHON_IMPORT))),
            Heuristic::new(&["Ruby"], Rule::Always),
            Heuristic::new(&["Perl"], Rule::Always),
        ];
        let heuristics = Heuristics::new(&RULES);
        assert_eq!(
            heuristics.matching_languages(b"import os\n"),
            vec!["Python"]
        );
        assert_eq!(heuristics.matching_languages(b"puts 1\n"), vec!["Ruby"]);
    }

    #[test]
    fn languages_resolve_through_aliases_and_unknown_ones_are_skipped() {
        static RULES: [Heuristic; 1] = [Heuristic::new(
            &["py", "not-a-language", "golang"],
            Rule::Always,
        )];
        assert_eq!(
            Heuristics::new(&RULES).matching_languages(b""),
            vec!["Python", "Go"]
        );
    }

    #[test]
    fn no_heuristics_match_nothing() {
        assert!(
            Heuristics::new(&[])
                .matching_languages(b"anything")
                .is_empty()
        );
    }

    #[test]
    fn cls_heuristics_tell_tex_from_apex() {
        let ExtensionHeuristics::Defined(heuristics) = Heuristics::for_extension(".cls") else {
            panic!("Zoekt defines .cls heuristics");
        };
        assert_eq!(
            heuristics.matching_languages(b"\\documentclass{article}"),
            vec!["TeX"]
        );
        assert_eq!(heuristics.matching_languages(b"% comment\n"), vec!["TeX"]);
        assert_eq!(
            heuristics.matching_languages(b"public class Foo {}"),
            vec!["Apex"]
        );
    }

    #[test]
    fn c_extension_uses_header_heuristics() {
        let ExtensionHeuristics::Defined(heuristics) = Heuristics::for_extension(".c") else {
            panic!(".c reuses .h heuristics");
        };
        assert_eq!(
            heuristics.matching_languages(b"#include <iostream>\n"),
            vec!["C++"]
        );
        assert_eq!(
            heuristics.matching_languages(b"@interface Foo\n@end\n"),
            vec!["Objective-C"]
        );
    }

    #[test]
    fn linguist_heuristics_are_defined_for_ambiguous_extensions() {
        let ExtensionHeuristics::Defined(heuristics) = Heuristics::for_extension(".pl") else {
            panic!("Linguist defines .pl heuristics");
        };
        assert_eq!(
            heuristics.matching_languages(b"use strict;\nmy $x = 1;\n"),
            vec!["Perl"]
        );
        assert_eq!(
            heuristics.matching_languages(b":- module(foo, []).\n"),
            vec!["Prolog"]
        );
    }

    #[test]
    fn extensions_without_heuristics_are_undefined() {
        assert!(matches!(
            Heuristics::for_extension(".go"),
            ExtensionHeuristics::Undefined
        ));
        assert!(matches!(
            Heuristics::for_extension(""),
            ExtensionHeuristics::Undefined
        ));
    }
}
