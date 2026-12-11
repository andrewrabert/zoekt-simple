//! Language names and aliases (Zoekt languages.GetLanguageByNameOrAlias, GetLanguageExtensions).

use std::fmt::{self, Display};

use crate::extension::NicheExtensions;
use crate::gostd;
use crate::linguist::alias::LANGUAGE_BY_ALIAS;
use crate::linguist::extension::EXTENSIONS_BY_LANGUAGE;
use crate::overrides::{
    EXTRA_LANGUAGES_FOR_EXTENSIONS, LEGACY_LANGUAGE_NAMES, UNSUPPORTED_BY_ENRY_EXTENSIONS,
};

/// A language name as Zoekt exposes it: a Linguist name, except that go-enry's
/// "Wolfram Language" keeps its legacy name "Mathematica".
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Language(String);

/// The outcome of looking up a language by name or alias.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanguageLookup {
    Known(Language),
    Unknown,
}

impl Language {
    /// Go languages.GetLanguageByNameOrAlias.
    pub fn resolve(name_or_alias: &str) -> LanguageLookup {
        let key = AliasKey::from(name_or_alias);
        let unsupported = UNSUPPORTED_BY_ENRY_EXTENSIONS
            .iter()
            .map(|&(_, language)| language)
            .find(|language| AliasKey::from(*language) == key);
        if let Some(language) = unsupported {
            return LanguageLookup::Known(Language(language.to_owned()));
        }
        match key.linguist_language() {
            AliasLookup::Linguist(linguist_name) => {
                LanguageLookup::Known(Language::from_linguist(linguist_name))
            }
            AliasLookup::Unknown => LanguageLookup::Unknown,
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Go languages.GetLanguageExtensions: the extensions (with a leading '.') of this language,
    /// empty iff the language is unknown.
    pub fn linguist_extensions(&self) -> Vec<&'static str> {
        let unsupported: Vec<&'static str> = UNSUPPORTED_BY_ENRY_EXTENSIONS
            .iter()
            .filter(|&&(_, language)| language == self.0)
            .map(|&(extension, _)| extension)
            .collect();
        if !unsupported.is_empty() {
            return unsupported;
        }

        let linguist_name = self.linguist_name();
        let mut extensions = EXTENSIONS_BY_LANGUAGE
            .get(linguist_name)
            .map(|extensions| extensions.to_vec())
            .unwrap_or_default();
        extensions.extend(
            EXTRA_LANGUAGES_FOR_EXTENSIONS
                .iter()
                .filter(|&&(_, language)| language == linguist_name)
                .map(|&(extension, _)| extension),
        );
        NicheExtensions::shared().retain_mainstream(linguist_name, &mut extensions);
        extensions
    }

    /// A go-enry language name as Zoekt exposes it (Go legacyLanguageName).
    pub(crate) fn from_linguist(linguist_name: &'static str) -> Language {
        let name = LEGACY_LANGUAGE_NAMES
            .iter()
            .find(|&&(linguist, _)| linguist == linguist_name)
            .map_or(linguist_name, |&(_, legacy)| legacy);
        Language(name.to_owned())
    }

    /// The name go-enry knows this language by (Go enryLanguageName).
    fn linguist_name(&self) -> &str {
        LEGACY_LANGUAGE_NAMES
            .iter()
            .find(|&&(_, legacy)| legacy == self.0)
            .map_or(self.0.as_str(), |&(linguist, _)| linguist)
    }
}

impl From<String> for Language {
    fn from(name: String) -> Language {
        Language(name)
    }
}

impl Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A key of go-enry's alias table (Go convertToAliasKey): the text before the first ',',
/// spaces replaced by '_', lowercased.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct AliasKey(String);

/// The outcome of looking up an alias key in go-enry's alias table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AliasLookup {
    Linguist(&'static str),
    Unknown,
}

impl AliasKey {
    /// go-enry data.LanguageByAlias.
    pub(crate) fn linguist_language(&self) -> AliasLookup {
        match LANGUAGE_BY_ALIAS.get(self.0.as_str()) {
            Some(&language) => AliasLookup::Linguist(language),
            None => AliasLookup::Unknown,
        }
    }
}

impl From<&str> for AliasKey {
    fn from(name_or_alias: &str) -> AliasKey {
        let (before_comma, _) = name_or_alias.split_once(',').unwrap_or((name_or_alias, ""));
        AliasKey(gostd::to_lower(&before_comma.replace(' ', "_")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(name: &str) -> LanguageLookup {
        LanguageLookup::Known(Language::from(name.to_owned()))
    }

    #[test]
    fn resolves_linguist_names_case_insensitively() {
        assert_eq!(Language::resolve("Rust"), known("Rust"));
        assert_eq!(Language::resolve("rust"), known("Rust"));
        assert_eq!(Language::resolve("C++"), known("C++"));
    }

    #[test]
    fn resolves_aliases_to_linguist_names() {
        assert_eq!(Language::resolve("golang"), known("Go"));
        assert_eq!(Language::resolve("cpp"), known("C++"));
        assert_eq!(Language::resolve("py"), known("Python"));
    }

    #[test]
    fn resolves_names_with_spaces_through_underscored_alias_key() {
        assert_eq!(Language::resolve("Emacs Lisp"), known("Emacs Lisp"));
    }

    #[test]
    fn ignores_text_after_first_comma() {
        assert_eq!(Language::resolve("Go, extra"), known("Go"));
    }

    #[test]
    fn exposes_wolfram_language_under_legacy_name() {
        assert_eq!(Language::resolve("Wolfram Language"), known("Mathematica"));
        assert_eq!(Language::resolve("mathematica"), known("Mathematica"));
    }

    #[test]
    fn resolves_languages_unsupported_by_enry() {
        assert_eq!(Language::resolve("apex"), known("Apex"));
        assert_eq!(Language::resolve("MAGIK"), known("Magik"));
    }

    #[test]
    fn unknown_names_do_not_resolve() {
        assert_eq!(Language::resolve("not-a-language"), LanguageLookup::Unknown);
        assert_eq!(Language::resolve(""), LanguageLookup::Unknown);
    }

    #[test]
    fn displays_and_borrows_its_name() {
        let language = Language::from("Go".to_owned());
        assert_eq!(language.as_str(), "Go");
        assert_eq!(language.to_string(), "Go");
    }

    #[test]
    fn from_linguist_renames_only_legacy_languages() {
        assert_eq!(
            Language::from_linguist("Wolfram Language").as_str(),
            "Mathematica"
        );
        assert_eq!(Language::from_linguist("Rust").as_str(), "Rust");
    }

    #[test]
    fn linguist_name_reverses_legacy_name() {
        assert_eq!(
            Language::from("Mathematica".to_owned()).linguist_name(),
            "Wolfram Language"
        );
        assert_eq!(Language::from("Go".to_owned()).linguist_name(), "Go");
    }

    #[test]
    fn extensions_of_unsupported_by_enry_language_come_from_zoekt_table() {
        assert_eq!(
            Language::from("Apex".to_owned()).linguist_extensions(),
            vec![".apex", ".apxt", ".apxc", ".trigger"]
        );
        assert_eq!(
            Language::from("Magik".to_owned()).linguist_extensions(),
            vec![".magik"]
        );
    }

    #[test]
    fn extensions_exclude_niche_usages_of_overridden_extensions() {
        assert_eq!(
            Language::from("Rust".to_owned()).linguist_extensions(),
            vec![".rs", ".rs.in"]
        );
        assert_eq!(
            Language::from("Smalltalk".to_owned()).linguist_extensions(),
            vec![".st"]
        );
        assert_eq!(
            Language::from("RenderScript".to_owned()).linguist_extensions(),
            vec![".rsh"]
        );
    }

    #[test]
    fn extensions_include_zoekt_extra_extensions() {
        let extensions = Language::from("C++".to_owned()).linguist_extensions();
        assert_eq!(extensions.first(), Some(&".cpp"));
        assert_eq!(extensions.last(), Some(&".c"));
    }

    #[test]
    fn extensions_of_legacy_named_language_use_linguist_name() {
        let extensions = Language::from("Mathematica".to_owned()).linguist_extensions();
        assert!(extensions.contains(&".wl"), "{extensions:?}");
        assert!(extensions.contains(&".nb"), "{extensions:?}");
    }

    #[test]
    fn extensions_of_unknown_language_are_empty() {
        assert!(
            Language::from("NoSuchLanguage".to_owned())
                .linguist_extensions()
                .is_empty()
        );
    }

    #[test]
    fn alias_key_is_lowercased_underscored_prefix_before_comma() {
        assert_eq!(
            AliasKey::from("Objective C"),
            AliasKey("objective_c".to_owned())
        );
        assert_eq!(AliasKey::from("Go, golang"), AliasKey("go".to_owned()));
        assert_eq!(AliasKey::from("ÀB"), AliasKey("àb".to_owned()));
    }

    #[test]
    fn alias_key_lookup() {
        assert_eq!(
            AliasKey::from("ruby").linguist_language(),
            AliasLookup::Linguist("Ruby")
        );
        assert_eq!(
            AliasKey::from("nope").linguist_language(),
            AliasLookup::Unknown
        );
    }
}
