//! The on-disk shard format: writing, reading and the loaded shard.

pub(crate) mod branches;
pub(crate) mod data;
pub(crate) mod deltas;
pub(crate) mod file;
pub(crate) mod intern;
pub(crate) mod json;
pub(crate) mod languages;
pub(crate) mod load;
pub(crate) mod metadata;
pub(crate) mod ngram_index;
pub(crate) mod path;
pub(crate) mod postings;
pub(crate) mod reader;
pub(crate) mod repo_flags;
pub(crate) mod rune_offsets;
pub(crate) mod section;
pub(crate) mod shard_builder;
pub(crate) mod symbols;
pub(crate) mod toc;
pub(crate) mod write;
pub(crate) mod writer;

use crate::metadata::{FeatureVersion, FormatVersion};

/// The shard format version written (Go `IndexFormatVersion`).
pub(crate) const INDEX_FORMAT_VERSION: FormatVersion = FormatVersion(16);

/// The compound-shard format version (Go `NextIndexFormatVersion`).
pub(crate) const NEXT_INDEX_FORMAT_VERSION: FormatVersion = FormatVersion(17);

/// The feature version written (Go `FeatureVersion`).
pub(crate) const FEATURE_VERSION: FeatureVersion = FeatureVersion(12);

/// The oldest reader that can read what is written (Go `WriteMinFeatureVersion`).
pub(crate) const WRITE_MIN_FEATURE_VERSION: FeatureVersion = FeatureVersion(10);

/// The oldest feature version this reader accepts (Go `ReadMinFeatureVersion`).
pub(crate) const READ_MIN_FEATURE_VERSION: FeatureVersion = FeatureVersion(8);
