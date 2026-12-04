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
            match LANGUAGES_BY_FILENAME.binary_search_by(|&(name, _)| name.cmp(gostd::base(path))) {
                Ok(found) => LANGUAGES_BY_FILENAME[found].1,
                Err(_) => &[],
            }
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
