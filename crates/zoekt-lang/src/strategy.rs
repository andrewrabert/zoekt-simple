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
