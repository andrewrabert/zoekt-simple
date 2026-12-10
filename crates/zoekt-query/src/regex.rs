//! A port of Go's regexp/syntax package and Go regexp matching.
//!
//! Zoekt parses queries with Go's regexp/syntax and zoekt-simple matches with Go regexp
//! semantics; this module reproduces both. A regexp is printed as regex-syntax prints the
//! `Hir` it is lowered to.

mod ast;
mod class;
mod factor;
mod matcher;
mod parse;
mod simplify;
pub(crate) mod unicode;

pub use ast::{
    CaptureIndex, CaptureName, CaseOrbit, FlagState, Flags, Literal, Node, Printability, Regexp,
    RepeatMax, Rune, RuneCase,
};
pub use class::{CharClass, RuneRange};
pub use matcher::{FirstMatch, GoRegex, MatchOutcome};
pub use parse::{ErrorCode, SyntaxError};
