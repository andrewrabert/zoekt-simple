//! Emacs and Vim modelines (go-enry GetLanguagesByEmacsModeline / GetLanguagesByVimModeline).
//!
//! The Go regexps are byte-level here ((?-u), ASCII classes, Go's \s as [\t\n\f\r ]); '.' and
//! negated classes only occur under unbounded repetition between ASCII delimiters, so the
//! captured spans equal Go's. Case-insensitive keywords keep Go's Unicode folding ((?iu:...)).

use std::sync::LazyLock;

use regex::bytes::Regex;

use crate::language::{AliasKey, AliasLookup};

static EMACS_MODELINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u).*-\*-[\t\n\f\r ]*(.+?)[\t\n\f\r ]*-\*-.*(?m:$)")
        .expect("valid modeline pattern")
});
static EMACS_LANGUAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u).*(?iu:mode)[\t\n\f\r ]*:[\t\n\f\r ]*([^\t\n\f\r ;]+)[\t\n\f\r ]*;*.*")
        .expect("valid modeline pattern")
});
static VIM_MODELINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?-u)(?:(?m:[\t\n\f\r ]|^)vi(?:m[<=>]?[0-9]+|m)?|[\t ]*ex)[\t\n\f\r ]*[:][\t\n\f\r ]*(.*)(?m:$)",
    )
    .expect("valid modeline pattern")
});
static VIM_LANGUAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u)(?iu:filetype|ft|syntax)[\t\n\f\r ]*=([0-9A-Za-z_]+)(?:[\t\n\f\r ]|:|$)")
        .expect("valid modeline pattern")
});

/// An editor modeline flavor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Modeline {
    Emacs,
    Vim,
}

/// The language a modeline declares, as a go-enry language name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModelineLanguage {
    Declared(&'static str),
    Undeclared,
}

impl Modeline {
    /// The language the last modeline of this flavor declares, resolved as a go-enry alias.
    pub(crate) fn language(self, header_and_footer: &[u8]) -> ModelineLanguage {
        let alias = match self {
            Modeline::Emacs => {
                // Only the last matched modeline counts.
                let Some(last) = EMACS_MODELINE.captures_iter(header_and_footer).last() else {
                    return ModelineLanguage::Undeclared;
                };
                let line = last.get(1).map_or(&b""[..], |found| found.as_bytes());
                match EMACS_LANGUAGE
                    .captures(line)
                    .and_then(|captures| captures.get(1))
                {
                    Some(mode) => mode.as_bytes(),
                    None => line,
                }
            }
            Modeline::Vim => {
                let Some(last) = VIM_MODELINE.captures_iter(header_and_footer).last() else {
                    return ModelineLanguage::Undeclared;
                };
                let line = last.get(1).map_or(&b""[..], |found| found.as_bytes());
                let declared: Vec<&[u8]> = VIM_LANGUAGE
                    .captures_iter(line)
                    .map(|captures| captures.get(1).map_or(&b""[..], |found| found.as_bytes()))
                    .collect();
                let Some(&first) = declared.first() else {
                    return ModelineLanguage::Undeclared;
                };
                // Conflicting settings (e.g. "syntax=ruby ft=python") declare nothing.
                if declared.iter().any(|&other| other != first) {
                    return ModelineLanguage::Undeclared;
                }
                first
            }
        };
        match AliasKey::from(&*String::from_utf8_lossy(alias)).linguist_language() {
            AliasLookup::Linguist(language) => ModelineLanguage::Declared(language),
            AliasLookup::Unknown => ModelineLanguage::Undeclared,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emacs_mode_declaration() {
        assert_eq!(
            Modeline::Emacs.language(b"# -*- mode: ruby -*-\nputs 1\n"),
            ModelineLanguage::Declared("Ruby")
        );
    }

    #[test]
    fn emacs_mode_keyword_is_case_insensitive() {
        assert_eq!(
            Modeline::Emacs.language(b"/* -*- MODE: Python; tab-width: 4 -*- */"),
            ModelineLanguage::Declared("Python")
        );
    }

    #[test]
    fn emacs_bare_modeline_names_the_mode() {
        assert_eq!(
            Modeline::Emacs.language(b"// -*- c++ -*-"),
            ModelineLanguage::Declared("C++")
        );
    }

    #[test]
    fn emacs_mode_among_other_variables() {
        assert_eq!(
            Modeline::Emacs.language(b"-*- coding: utf-8; mode: perl; -*-"),
            ModelineLanguage::Declared("Perl")
        );
    }

    #[test]
    fn emacs_modeline_after_other_lines() {
        assert_eq!(
            Modeline::Emacs.language(b"#!/bin/x\n# -*- mode: python -*-\nbody\n"),
            ModelineLanguage::Declared("Python")
        );
    }

    #[test]
    fn emacs_unknown_or_missing_mode_is_undeclared() {
        assert_eq!(
            Modeline::Emacs.language(b"-*- mode: nosuchmode -*-"),
            ModelineLanguage::Undeclared
        );
        assert_eq!(
            Modeline::Emacs.language(b"no modeline here"),
            ModelineLanguage::Undeclared
        );
        assert_eq!(Modeline::Emacs.language(b""), ModelineLanguage::Undeclared);
    }

    #[test]
    fn vim_filetype_declaration() {
        assert_eq!(
            Modeline::Vim.language(b"# vim: set ft=python:\n"),
            ModelineLanguage::Declared("Python")
        );
        assert_eq!(
            Modeline::Vim.language(b"# vi: filetype=sh\n"),
            ModelineLanguage::Declared("Shell")
        );
        assert_eq!(
            Modeline::Vim.language(b"/* ex: syntax=ruby */"),
            ModelineLanguage::Declared("Ruby")
        );
    }

    #[test]
    fn vim_versioned_modeline() {
        assert_eq!(
            Modeline::Vim.language(b"-- vim600: ft=lua\n"),
            ModelineLanguage::Declared("Lua")
        );
    }

    #[test]
    fn vim_conflicting_settings_declare_nothing() {
        assert_eq!(
            Modeline::Vim.language(b"# vim: syntax=ruby ft=python\n"),
            ModelineLanguage::Undeclared
        );
    }

    #[test]
    fn vim_repeated_agreeing_settings_declare_the_language() {
        assert_eq!(
            Modeline::Vim.language(b"# vim: syntax=ruby ft=ruby\n"),
            ModelineLanguage::Declared("Ruby")
        );
    }

    #[test]
    fn vim_modeline_without_language_is_undeclared() {
        assert_eq!(
            Modeline::Vim.language(b"# vim: ts=4 sw=4\n"),
            ModelineLanguage::Undeclared
        );
        assert_eq!(
            Modeline::Vim.language(b"plain text\n"),
            ModelineLanguage::Undeclared
        );
        assert_eq!(
            Modeline::Vim.language(b"# vim: ft=nosuchlang\n"),
            ModelineLanguage::Undeclared
        );
    }

    #[test]
    fn vim_keyword_must_start_a_word() {
        assert_eq!(
            Modeline::Vim.language(b"# envim: ft=python\n"),
            ModelineLanguage::Undeclared
        );
    }
}
