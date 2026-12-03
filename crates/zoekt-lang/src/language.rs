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
            .binary_search_by(|&(language, _)| language.cmp(linguist_name))
            .map(|found| EXTENSIONS_BY_LANGUAGE[found].1.to_vec())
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
        match LANGUAGE_BY_ALIAS.binary_search_by(|&(alias, _)| alias.cmp(self.0.as_str())) {
            Ok(found) => AliasLookup::Linguist(LANGUAGE_BY_ALIAS[found].1),
            Err(_) => AliasLookup::Unknown,
        }
    }
}

impl From<&str> for AliasKey {
    fn from(name_or_alias: &str) -> AliasKey {
        let (before_comma, _) = name_or_alias.split_once(',').unwrap_or((name_or_alias, ""));
        AliasKey(gostd::to_lower(&before_comma.replace(' ', "_")))
    }
}
