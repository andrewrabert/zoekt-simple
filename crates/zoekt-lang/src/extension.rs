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
                LANGUAGES_BY_EXTENSION.get(extension).copied()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unambiguous_extension_has_one_candidate() {
        assert_eq!(
            ExtensionGuess::of("src/main.go"),
            ExtensionGuess::Candidates(vec!["Go"])
        );
    }

    #[test]
    fn extension_is_lowercased() {
        assert_eq!(
            ExtensionGuess::of("MAIN.PY"),
            ExtensionGuess::Candidates(vec!["Python"])
        );
    }

    #[test]
    fn path_without_extension_has_no_candidates() {
        assert_eq!(
            ExtensionGuess::of("Makefile"),
            ExtensionGuess::Candidates(vec![])
        );
        assert_eq!(
            ExtensionGuess::of("dir.d/file"),
            ExtensionGuess::Candidates(vec![])
        );
    }

    #[test]
    fn unknown_extension_has_no_candidates() {
        assert_eq!(
            ExtensionGuess::of("x.nosuchext"),
            ExtensionGuess::Candidates(vec![])
        );
    }

    #[test]
    fn common_binary_extensions_are_likely_binary() {
        assert_eq!(ExtensionGuess::of("logo.png"), ExtensionGuess::LikelyBinary);
        assert_eq!(ExtensionGuess::of("LIB.SO"), ExtensionGuess::LikelyBinary);
        assert_eq!(
            ExtensionGuess::of("a/b.tar.gz"),
            ExtensionGuess::LikelyBinary
        );
    }

    #[test]
    fn unsupported_by_enry_extensions_win() {
        assert_eq!(
            ExtensionGuess::of("x.apex"),
            ExtensionGuess::Candidates(vec!["Apex"])
        );
        assert_eq!(
            ExtensionGuess::of("x.magik"),
            ExtensionGuess::Candidates(vec!["Magik"])
        );
    }

    #[test]
    fn overridden_ambiguous_extensions_have_zoekts_choice() {
        assert_eq!(
            ExtensionGuess::of("lib.rs"),
            ExtensionGuess::Candidates(vec!["Rust"])
        );
        assert_eq!(
            ExtensionGuess::of("a.cs"),
            ExtensionGuess::Candidates(vec!["C#"])
        );
        assert_eq!(
            ExtensionGuess::of("README.md"),
            ExtensionGuess::Candidates(vec!["Markdown"])
        );
        assert_eq!(
            ExtensionGuess::of("c.yml"),
            ExtensionGuess::Candidates(vec!["YAML"])
        );
    }

    #[test]
    fn c_files_may_also_be_cpp() {
        assert_eq!(
            ExtensionGuess::of("x.c"),
            ExtensionGuess::Candidates(vec!["C", "C++"])
        );
    }

    #[test]
    fn ambiguous_extension_lists_all_linguist_candidates() {
        assert_eq!(
            ExtensionGuess::of("x.h"),
            ExtensionGuess::Candidates(vec!["C", "C++", "Objective-C"])
        );
        assert_eq!(
            ExtensionGuess::of("x.pl"),
            ExtensionGuess::Candidates(vec!["Perl", "Prolog", "Raku"])
        );
    }

    #[test]
    fn linguist_candidates_prefer_longest_known_dotted_suffix() {
        assert_eq!(
            ExtensionGuess::linguist_candidates("views/home.blade.php"),
            &["Blade"]
        );
    }

    #[test]
    fn linguist_candidates_skip_unknown_leading_suffixes() {
        assert_eq!(
            ExtensionGuess::linguist_candidates("pkg.v1/main.go"),
            &["Go"]
        );
        assert_eq!(ExtensionGuess::linguist_candidates("MAIN.GO"), &["Go"]);
    }

    #[test]
    fn linguist_candidates_of_path_without_dot_are_empty() {
        assert!(ExtensionGuess::linguist_candidates("Makefile").is_empty());
        assert!(ExtensionGuess::linguist_candidates("x.nosuchext").is_empty());
    }

    #[test]
    fn niche_extensions_are_removed_for_minor_languages() {
        let mut extensions = vec![".st", ".cs"];
        NicheExtensions::shared().retain_mainstream("Smalltalk", &mut extensions);
        assert_eq!(extensions, vec![".st"]);
    }

    #[test]
    fn xml_loses_extensions_zoekt_assigns_elsewhere() {
        let mut extensions = vec![".xml", ".rs", ".ts", ".tsx", ".csproj"];
        NicheExtensions::shared().retain_mainstream("XML", &mut extensions);
        assert_eq!(extensions, vec![".xml", ".csproj"]);
    }

    #[test]
    fn mainstream_languages_keep_their_extensions() {
        let mut extensions = vec![".rs", ".rs.in"];
        NicheExtensions::shared().retain_mainstream("Rust", &mut extensions);
        assert_eq!(extensions, vec![".rs", ".rs.in"]);
    }
}
