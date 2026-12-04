//! Language candidates by file extension (Zoekt getLanguagesByExtension, nicheExtensionUsages;
//! go-enry GetLanguagesByExtension).

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use crate::gostd;
use crate::linguist::extension::LANGUAGES_BY_EXTENSION;
use crate::overrides::{
    COMMON_BINARY_FILE_EXTENSIONS, EXTRA_LANGUAGES_FOR_EXTENSIONS, OVERRIDE_AMBIGUOUS_EXTENSIONS,
    UNSUPPORTED_BY_ENRY_EXTENSIONS,
};

/// What a path's extension says about its language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ExtensionGuess {
    LikelyBinary,
    Candidates(Vec<&'static str>),
}

impl ExtensionGuess {
    /// Go languages.getLanguagesByExtension.
    pub(crate) fn of(path: &str) -> ExtensionGuess {
        // Lowercase the extension before lookups to match go-enry's behavior.
        let extension = gostd::to_lower(gostd::ext(path));
        if extension.is_empty() {
            return ExtensionGuess::Candidates(Vec::new());
        }
        if let Some(&(_, language)) = UNSUPPORTED_BY_ENRY_EXTENSIONS
            .iter()
            .find(|&&(ext, _)| ext == extension)
        {
            return ExtensionGuess::Candidates(vec![language]);
        }
        if COMMON_BINARY_FILE_EXTENSIONS.contains(&&extension[1..]) {
            return ExtensionGuess::LikelyBinary;
        }
        if let Some(&(_, language)) = OVERRIDE_AMBIGUOUS_EXTENSIONS
            .iter()
            .find(|&&(ext, _)| ext == extension)
        {
            return ExtensionGuess::Candidates(vec![language]);
        }
        let mut candidates = ExtensionGuess::linguist_candidates(path).to_vec();
        if let Some(&(_, extra)) = EXTRA_LANGUAGES_FOR_EXTENSIONS
            .iter()
            .find(|&&(ext, _)| ext == extension)
        {
            candidates.push(extra);
        }
        ExtensionGuess::Candidates(candidates)
    }

    /// go-enry GetLanguagesByExtension: the languages of the longest dotted suffix of the
    /// lowercased path that go-enry knows, trying the leftmost dot first.
    pub(crate) fn linguist_candidates(path: &str) -> &'static [&'static str] {
        if !path.contains('.') {
            return &[];
        }
        let lowered = gostd::to_lower(path);
        lowered
            .char_indices()
            .filter(|&(_, c)| c == '.')
            .find_map(|(dot, _)| {
                let extension = &lowered[dot..];
                LANGUAGES_BY_EXTENSION
                    .binary_search_by(|&(ext, _)| ext.cmp(extension))
                    .ok()
                    .map(|found| LANGUAGES_BY_EXTENSION[found].1)
            })
            .unwrap_or(&[])
    }
}

/// Go nicheExtensionUsages: per go-enry language, the extensions Zoekt does not consider
/// for it.
#[derive(Debug)]
pub(crate) struct NicheExtensions(HashMap<&'static str, HashSet<&'static str>>);

impl NicheExtensions {
    pub(crate) fn shared() -> &'static NicheExtensions {
        static SHARED: LazyLock<NicheExtensions> = LazyLock::new(|| {
            let mut niche: HashMap<&'static str, HashSet<&'static str>> = HashMap::new();
            let mut considered: HashSet<&'static str> = OVERRIDE_AMBIGUOUS_EXTENSIONS
                .iter()
                .map(|&(_, language)| language)
                .collect();
            for &(extension, _) in &OVERRIDE_AMBIGUOUS_EXTENSIONS {
                for &language in ExtensionGuess::linguist_candidates(&format!("foo{extension}")) {
                    if !considered.contains(language) {
                        niche.entry(language).or_default().insert(extension);
                    }
                }
            }
            for &(extension, language) in &UNSUPPORTED_BY_ENRY_EXTENSIONS {
                considered.insert(language);
                for &candidate in ExtensionGuess::linguist_candidates(&format!("foo{extension}")) {
                    if !considered.contains(candidate) {
                        niche.entry(candidate).or_default().insert(extension);
                    }
                }
            }
            NicheExtensions(niche)
        });
        &SHARED
    }

    /// Removes the extensions that are niche for `linguist_language`.
    pub(crate) fn retain_mainstream(
        &self,
        linguist_language: &str,
        extensions: &mut Vec<&'static str>,
    ) {
        if let Some(ignored) = self.0.get(linguist_language) {
            extensions.retain(|extension| !ignored.contains(extension));
        }
    }
}
