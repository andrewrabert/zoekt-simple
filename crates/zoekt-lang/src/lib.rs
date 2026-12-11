//! Knowledge of source languages: Zoekt's `languages` package and the parts of go-enry v2.9.6
//! (language detection, aliases, extensions and path predicates) that Zoekt relies on, over
//! Linguist data that build.rs generates from the Linguist submodule.

mod classifier;
mod detect;
mod extension;
mod generated;
mod gostd;
mod heuristics;
mod language;
mod linguist;
mod modeline;
mod overrides;
mod path_traits;
mod shebang;
mod strategy;
mod tokenizer;

pub use detect::{Detection, PrimaryLanguage};
pub use generated::CodeOrigin;
pub use language::{Language, LanguageLookup};
pub use path_traits::{ConfigFile, DocFile, DotFile, PathTraits, TestFile, Vendoring};
