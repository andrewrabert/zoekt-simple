//! One tag reported by ctags (the fields of go-ctags' Entry that Zoekt uses).

/// A symbol definition found by ctags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tag {
    pub(crate) name: String,
    pub(crate) line: i64,
    pub(crate) kind: String,
    pub(crate) parent: String,
    pub(crate) parent_kind: String,
}
