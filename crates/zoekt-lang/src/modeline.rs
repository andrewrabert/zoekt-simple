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
