//! Language detection from a path and its content (Zoekt languages.GetLanguagesFromContent).

use crate::extension::ExtensionGuess;
use crate::gostd;
use crate::language::Language;
use crate::linguist::filename::LANGUAGES_BY_FILENAME;
use crate::strategy::Strategy;

/// go-enry IsBinary sniffs this many leading bytes for a NUL.
const BINARY_SNIFF_LENGTH: usize = 8000;

/// The languages a file may be in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Detection {
    Unknown,
    Exact(Language),
    /// Several candidates, most likely first (e.g. a `.h` file with only comments and macros).
    Ambiguous(Vec<Language>),
}

/// The single language recorded for a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrimaryLanguage {
    Detected(Language),
    Undetected,
}

impl Detection {
    /// Go languages.GetLanguagesFromContent (pass `&[]` where Go passes nil content).
    pub fn of(path: &str, content: &[u8]) -> Detection {
        let by_filename: &'static [&'static str] = if path.is_empty() {
            &[]
        } else {
            LANGUAGES_BY_FILENAME
                .get(gostd::base(path))
                .copied()
                .unwrap_or(&[])
        };
        if by_filename.len() == 1 {
            return Detection::from(by_filename.to_vec());
        }

        let mut languages = by_filename.to_vec();
        match ExtensionGuess::of(path) {
            ExtensionGuess::LikelyBinary => return Detection::Unknown,
            ExtensionGuess::Candidates(candidates) => match candidates.len() {
                0 => {}
                1 => return Detection::from(candidates),
                _ => languages = candidates,
            },
        }

        if content.is_empty() {
            return Detection::from(languages);
        }
        // go-enry IsBinary
        if content[..content.len().min(BINARY_SNIFF_LENGTH)].contains(&0) {
            return Detection::Unknown;
        }

        for strategy in [
            Strategy::Modeline,
            Strategy::Shebang,
            Strategy::Content,
            Strategy::Classifier,
        ] {
            let candidates = strategy.candidates(path, content, &languages);
            match candidates.len() {
                0 => {}
                1 => return Detection::from(candidates),
                _ => languages = candidates,
            }
        }
        Detection::from(languages)
    }

    /// The first (most likely) language, as Zoekt records it for a document.
    pub fn into_primary(self) -> PrimaryLanguage {
        match self {
            Detection::Unknown => PrimaryLanguage::Undetected,
            Detection::Exact(language) => PrimaryLanguage::Detected(language),
            Detection::Ambiguous(languages) => match languages.into_iter().next() {
                Some(language) => PrimaryLanguage::Detected(language),
                None => PrimaryLanguage::Undetected,
            },
        }
    }
}

/// go-enry language names, in Zoekt's naming (Go applyLegacyLanguageNames).
impl From<Vec<&'static str>> for Detection {
    fn from(linguist_names: Vec<&'static str>) -> Detection {
        let mut languages: Vec<Language> = linguist_names
            .into_iter()
            .map(Language::from_linguist)
            .collect();
        match languages.len() {
            0 => Detection::Unknown,
            1 => Detection::Exact(languages.remove(0)),
            _ => Detection::Ambiguous(languages),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exact(name: &str) -> Detection {
        Detection::Exact(Language::from(name.to_owned()))
    }

    #[test]
    fn unique_extension_is_exact() {
        assert_eq!(Detection::of("src/main.rs", b""), exact("Rust"));
        assert_eq!(Detection::of("main.go", b"package main\n"), exact("Go"));
    }

    #[test]
    fn known_filename_is_exact() {
        assert_eq!(Detection::of("build/Makefile", b""), exact("Makefile"));
        assert_eq!(
            Detection::of("Dockerfile", b"FROM scratch\n"),
            exact("Dockerfile")
        );
        assert_eq!(Detection::of("CMakeLists.txt", b""), exact("CMake"));
    }

    #[test]
    fn empty_path_and_content_is_unknown() {
        assert_eq!(Detection::of("", b""), Detection::Unknown);
        assert_eq!(Detection::of("README", b""), Detection::Unknown);
    }

    #[test]
    fn binary_extension_is_unknown() {
        assert_eq!(
            Detection::of("logo.png", b"#!/bin/bash\n"),
            Detection::Unknown
        );
    }

    #[test]
    fn content_with_nul_byte_is_unknown() {
        assert_eq!(
            Detection::of("script", b"#!/bin/bash\n\0"),
            Detection::Unknown
        );
    }

    #[test]
    fn nul_byte_past_sniff_window_is_not_binary() {
        let mut content = b"#!/bin/bash\n".to_vec();
        content.resize(BINARY_SNIFF_LENGTH, b' ');
        content.push(0);
        assert_eq!(Detection::of("script", &content), exact("Shell"));
    }

    #[test]
    fn ambiguous_extension_without_content_lists_candidates() {
        assert_eq!(
            Detection::of("x.h", b""),
            Detection::Ambiguous(vec![
                Language::from("C".to_owned()),
                Language::from("C++".to_owned()),
                Language::from("Objective-C".to_owned()),
            ])
        );
    }

    #[test]
    fn shebang_detects_extensionless_scripts() {
        assert_eq!(
            Detection::of("bin/run", b"#!/usr/bin/env python3\nprint(1)\n"),
            exact("Python")
        );
        assert_eq!(
            Detection::of("bin/run", b"#!/usr/bin/perl\n"),
            exact("Perl")
        );
    }

    #[test]
    fn modeline_detects_extensionless_files() {
        assert_eq!(
            Detection::of("notes", b"# vim: ft=ruby\nputs 1\n"),
            exact("Ruby")
        );
    }

    #[test]
    fn content_heuristics_resolve_ambiguous_extension() {
        assert_eq!(
            Detection::of("x.h", b"#include <iostream>\nclass A {};\n"),
            exact("C++")
        );
        assert_eq!(
            Detection::of("a.cls", b"\\documentclass{article}\n"),
            exact("TeX")
        );
        assert_eq!(
            Detection::of("a.cls", b"public class A {}\n"),
            exact("Apex")
        );
    }

    #[test]
    fn zoekt_overrides_ambiguous_extensions() {
        assert_eq!(
            Detection::of("lib.rs", b"<?xml version=\"1.0\"?>\n"),
            exact("Rust")
        );
        assert_eq!(Detection::of("x.apex", b""), exact("Apex"));
    }

    #[test]
    fn wolfram_language_is_reported_as_mathematica() {
        assert_eq!(Detection::of("nb.wl", b""), exact("Mathematica"));
    }

    #[test]
    fn primary_language_of_each_detection() {
        assert_eq!(
            Detection::Unknown.into_primary(),
            PrimaryLanguage::Undetected
        );
        assert_eq!(
            exact("Go").into_primary(),
            PrimaryLanguage::Detected(Language::from("Go".to_owned()))
        );
        assert_eq!(
            Detection::Ambiguous(vec![
                Language::from("C".to_owned()),
                Language::from("C++".to_owned())
            ])
            .into_primary(),
            PrimaryLanguage::Detected(Language::from("C".to_owned()))
        );
        assert_eq!(
            Detection::Ambiguous(vec![]).into_primary(),
            PrimaryLanguage::Undetected
        );
    }

    #[test]
    fn detection_from_linguist_names() {
        assert_eq!(Detection::from(Vec::new()), Detection::Unknown);
        assert_eq!(
            Detection::from(vec!["Wolfram Language"]),
            exact("Mathematica")
        );
        assert_eq!(
            Detection::from(vec!["Perl", "Raku"]),
            Detection::Ambiguous(vec![
                Language::from("Perl".to_owned()),
                Language::from("Raku".to_owned())
            ])
        );
    }
}
