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
