//! The Zoekt query language: parsing, simplification and Go regular expressions.
//!
//! A behavior-exact port of Zoekt's `query` package and `internal/syntaxutil`, with Go's
//! regexp/syntax parser and Go regexp matching semantics (see [`regex`]).

pub mod regex;

mod branch;
mod case;
mod optimize;
mod parse;
mod q;
mod quote;
mod repo;
mod result_type;
mod simplify;
mod text;
mod token;

pub use crate::branch::{Branch, BranchMatch};
pub use crate::case::CaseMode;
pub use crate::parse::{GotToken, ParseError};
pub use crate::q::{Atom, Const, Q};
pub use crate::regex::{
    CaptureIndex, CaptureName, CaseOrbit, CharClass, ErrorCode, FirstMatch, FlagState, Flags,
    GoRegex, Literal, MatchOutcome, Node, Printability, Regexp, RepeatMax, Rune, RuneCase,
    RuneRange, SyntaxError,
};
pub use crate::repo::{Membership, Meta, RawConfig, Repo, RepoId, RepoIds, RepoSet};
pub use crate::result_type::{ResultType, Type, TypeChild};
pub use crate::text::{Case, RegexpQuery, Scope, Substring, TextQuery};
