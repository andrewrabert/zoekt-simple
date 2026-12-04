//! File categories (Go `index.FileCategory`) and their on-disk byte.

use zoekt_lang::{CodeOrigin, ConfigFile, DocFile, DotFile, PathTraits, TestFile, Vendoring};

use crate::document::{DocumentContent, SkipReason};

/// The category of a file, used to weight matches in scoring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum FileCategory {
    Default,
    Test,
    Vendored,
    Generated,
    Config,
    DotFile,
    Binary,
    Documentation,
}

/// A category read from a shard. Shards older than categories store none
/// (Go `FileCategoryMissing`, which can never be written).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum StoredCategory {
    Known(FileCategory),
    Missing,
}

/// Whether matches in a category are down-weighted (Go `lowPriority`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum CategoryPriority {
    Low,
    Normal,
}

impl FileCategory {
    /// Go `DetermineFileCategory`: binary (from the skip reason) first, then
    /// test, dot file, vendored, generated, configuration, documentation.
    pub(crate) fn of(
        content: &DocumentContent,
        traits: PathTraits,
        origin: CodeOrigin,
    ) -> FileCategory {
        if *content == DocumentContent::Skipped(SkipReason::Binary) {
            FileCategory::Binary
        } else if traits.test() == TestFile::Test {
            FileCategory::Test
        } else if traits.dot_file() == DotFile::Dot {
            FileCategory::DotFile
        } else if traits.vendoring() == Vendoring::Vendored {
            FileCategory::Vendored
        } else if origin == CodeOrigin::Generated {
            FileCategory::Generated
        } else if traits.configuration() == ConfigFile::Config {
            FileCategory::Config
        } else if traits.documentation() == DocFile::Documentation {
            FileCategory::Documentation
        } else {
            FileCategory::Default
        }
    }

    /// Go `decodeCategory`.
    pub(crate) fn decode(byte: u8) -> StoredCategory {
        match byte {
            1 => StoredCategory::Known(FileCategory::Default),
            2 => StoredCategory::Known(FileCategory::Test),
            3 => StoredCategory::Known(FileCategory::Vendored),
            4 => StoredCategory::Known(FileCategory::Generated),
            5 => StoredCategory::Known(FileCategory::Config),
            6 => StoredCategory::Known(FileCategory::DotFile),
            7 => StoredCategory::Known(FileCategory::Documentation),
            8 => StoredCategory::Known(FileCategory::Binary),
            _ => StoredCategory::Missing,
        }
    }

    /// Go `lowPriority`: tests, vendored, generated and binary files.
    pub(crate) fn priority(self) -> CategoryPriority {
        match self {
            FileCategory::Test
            | FileCategory::Vendored
            | FileCategory::Generated
            | FileCategory::Binary => CategoryPriority::Low,
            FileCategory::Default
            | FileCategory::Config
            | FileCategory::DotFile
            | FileCategory::Documentation => CategoryPriority::Normal,
        }
    }
}

impl From<FileCategory> for u8 {
    /// Go `FileCategory.encode`.
    fn from(category: FileCategory) -> u8 {
        match category {
            FileCategory::Default => 1,
            FileCategory::Test => 2,
            FileCategory::Vendored => 3,
            FileCategory::Generated => 4,
            FileCategory::Config => 5,
            FileCategory::DotFile => 6,
            FileCategory::Documentation => 7,
            FileCategory::Binary => 8,
        }
    }
}
