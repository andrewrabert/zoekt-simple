//! Addressing inside a shard's concatenated corpora.

/// The index of a document within a shard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(crate) struct DocId(pub(crate) u32);

/// An offset counted in runes (document-relative or corpus-absolute).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(crate) struct RuneOffset(pub(crate) u32);

/// A byte offset into a shard's concatenated corpus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(crate) struct CorpusOffset(pub(crate) u32);
