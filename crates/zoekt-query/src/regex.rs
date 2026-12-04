//! A port of Go's regexp/syntax package and Go regexp matching.
//!
//! Zoekt parses queries with Go's regexp/syntax and prints them with its vendored
//! syntaxutil, and zoekt-simple matches with Go regexp semantics; this module reproduces both.

mod ast;
mod class;
mod display;
mod factor;
mod matcher;
mod parse;
mod simplify;
pub(crate) mod unicode;

pub(crate) use ast::Printability;
pub use ast::{
    CaptureIndex, CaptureName, FlagState, Flags, Literal, Node, Regexp, RepeatMax, Rune, RuneCase,
};
pub use class::{CharClass, RuneRange};
pub use matcher::{FirstMatch, GoRegex, MatchOutcome};
pub use parse::{ErrorCode, SyntaxError};
