//! Linguist data tables in go-enry's data package shape. build.rs generates all of them except
//! test.rs (transcribed from go-enry v2.9.6) from the Linguist submodule at compile time. Only the
//! tables Zoekt's use of go-enry reaches are included. These modules hold statics only.

pub(crate) mod alias;
pub(crate) mod content;
pub(crate) mod documentation;
pub(crate) mod extension;
pub(crate) mod filename;
pub(crate) mod frequencies;
pub(crate) mod interpreter;
pub(crate) mod test;
pub(crate) mod vendor;
