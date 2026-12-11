//! The detection strategies Zoekt runs on file content, in order (languages.GetLanguages).

use std::borrow::Cow;

use crate::gostd;
use crate::heuristics::{ExtensionHeuristics, Heuristics};
use crate::linguist::frequencies::CLASSIFIER;
use crate::modeline::{Modeline, ModelineLanguage};
use crate::shebang::Shebang;

/// How many lines at each end of the content go-enry searches for a modeline.
const MODELINE_SEARCH_SCOPE: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Strategy {
    Modeline,
    Shebang,
    Content,
    Classifier,
}

impl Strategy {
    /// The languages this strategy finds; `prior` is what earlier strategies narrowed down to.
    pub(crate) fn candidates(
        self,
        path: &str,
        content: &[u8],
        prior: &[&'static str],
    ) -> Vec<&'static str> {
        match self {
            // go-enry GetLanguagesByModeline
            Strategy::Modeline => {
                let header_and_footer = header_and_footer(content);
                [Modeline::Emacs, Modeline::Vim]
                    .into_iter()
                    .find_map(|modeline| match modeline.language(&header_and_footer) {
                        ModelineLanguage::Declared(language) => Some(vec![language]),
                        ModelineLanguage::Undeclared => None,
                    })
                    .unwrap_or_default()
            }
            // Zoekt getLanguagesByShebang: go-enry's, without the non-programming languages
            // Pod and Pod 6 that share Perl's and Raku's interpreters.
            Strategy::Shebang => {
                let languages: &'static [&'static str] = match Shebang::of(content) {
                    Shebang::Interpreter(interpreter) => interpreter.languages(),
                    Shebang::Absent => &[],
                };
                match languages {
                    ["Perl", "Pod"] => vec!["Perl"],
                    ["Pod 6", "Raku"] => vec!["Raku"],
                    other => other.to_vec(),
                }
            }
            // Zoekt getLanguagesByContent
            Strategy::Content => {
                let extension = gostd::to_lower(gostd::ext(path));
                match Heuristics::for_extension(&extension) {
                    ExtensionHeuristics::Defined(heuristics) => {
                        heuristics.matching_languages(content)
                    }
                    ExtensionHeuristics::Undefined => Vec::new(),
                }
            }
            // go-enry GetLanguagesByClassifier
            Strategy::Classifier => {
                if prior.is_empty() {
                    Vec::new()
                } else {
                    CLASSIFIER.classify(content, prior)
                }
            }
        }
    }
}

/// go-enry getHeaderAndFooter: the first and last MODELINE_SEARCH_SCOPE lines (without the
/// newlines that separate them from the middle), or all of a short content.
fn header_and_footer(content: &[u8]) -> Cow<'_, [u8]> {
    let newlines: Vec<usize> = content
        .iter()
        .enumerate()
        .filter(|&(_, &byte)| byte == b'\n')
        .map(|(at, _)| at)
        .collect();
    if newlines.len() < 2 * MODELINE_SEARCH_SCOPE {
        return Cow::Borrowed(content);
    }
    let header = newlines[MODELINE_SEARCH_SCOPE - 1];
    let footer = newlines[newlines.len() - MODELINE_SEARCH_SCOPE] + 1;
    Cow::Owned([&content[..header], &content[footer..]].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_content_is_its_own_header_and_footer() {
        let content = b"1\n2\n3\n4\n5\n6\n7\n8\n9\n";
        assert!(matches!(header_and_footer(content), Cow::Borrowed(c) if c == content));
    }

    #[test]
    fn long_content_keeps_first_and_last_five_lines() {
        let content = b"1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n";
        assert_eq!(
            &*header_and_footer(content),
            b"1\n2\n3\n4\n59\n10\n11\n12\n"
        );
    }

    #[test]
    fn modeline_strategy_finds_emacs_before_vim() {
        let content = b"# -*- mode: ruby -*-\n# vim: ft=python\n";
        assert_eq!(
            Strategy::Modeline.candidates("x", content, &[]),
            vec!["Ruby"]
        );
    }

    #[test]
    fn modeline_strategy_falls_back_to_vim() {
        assert_eq!(
            Strategy::Modeline.candidates("x", b"# vim: ft=python\n", &[]),
            vec!["Python"]
        );
    }

    #[test]
    fn modeline_in_middle_of_long_content_is_ignored() {
        let mut content = b"1\n2\n3\n4\n5\n6\n".to_vec();
        content.extend_from_slice(b"# vim: ft=python\n");
        content.extend_from_slice(b"8\n9\n10\n11\n12\n13\n");
        assert!(Strategy::Modeline.candidates("x", &content, &[]).is_empty());
    }

    #[test]
    fn shebang_strategy_drops_pod_languages() {
        assert_eq!(
            Strategy::Shebang.candidates("x", b"#!/usr/bin/perl\n", &[]),
            vec!["Perl"]
        );
        assert_eq!(
            Strategy::Shebang.candidates("x", b"#!/usr/bin/env perl6\n", &[]),
            vec!["Raku"]
        );
    }

    #[test]
    fn shebang_strategy_keeps_every_interpreter_language() {
        assert_eq!(
            Strategy::Shebang.candidates("x", b"#!/usr/bin/env node\n", &[]),
            vec!["JavaScript", "TypeScript"]
        );
        assert!(
            Strategy::Shebang
                .candidates("x", b"no shebang", &[])
                .is_empty()
        );
    }

    #[test]
    fn content_strategy_uses_extension_heuristics() {
        assert_eq!(
            Strategy::Content.candidates("a/B.CLS", b"\\documentclass{x}", &[]),
            vec!["TeX"]
        );
        assert!(
            Strategy::Content
                .candidates("main.go", b"package main", &[])
                .is_empty()
        );
        assert!(
            Strategy::Content
                .candidates("Makefile", b"all:", &[])
                .is_empty()
        );
    }

    #[test]
    fn classifier_strategy_needs_prior_candidates() {
        assert!(
            Strategy::Classifier
                .candidates("x", b"def foo(): pass", &[])
                .is_empty()
        );
    }

    #[test]
    fn classifier_strategy_ranks_prior_candidates() {
        let ranked = Strategy::Classifier.candidates(
            "x",
            b"#include <iostream>\nint main() {\n  std::cout << \"hi\" << std::endl;\n}\n",
            &["C", "C++"],
        );
        assert_eq!(ranked, vec!["C++", "C"]);
    }
}
