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

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [FileCategory; 8] = [
        FileCategory::Default,
        FileCategory::Test,
        FileCategory::Vendored,
        FileCategory::Generated,
        FileCategory::Config,
        FileCategory::DotFile,
        FileCategory::Binary,
        FileCategory::Documentation,
    ];

    fn categorize(path: &str) -> FileCategory {
        FileCategory::of(
            &DocumentContent::Bytes(b"x\n".to_vec()),
            PathTraits::of(path),
            CodeOrigin::of(path, b"x\n"),
        )
    }

    #[test]
    fn encodes_categories_as_go_bytes() {
        let bytes: Vec<u8> = ALL.into_iter().map(u8::from).collect();
        assert_eq!(bytes, [1, 2, 3, 4, 5, 6, 8, 7]);
    }

    #[test]
    fn decodes_every_encoded_category() {
        for category in ALL {
            assert_eq!(
                FileCategory::decode(u8::from(category)),
                StoredCategory::Known(category)
            );
        }
    }

    #[test]
    fn decodes_unknown_bytes_as_missing() {
        assert_eq!(FileCategory::decode(0), StoredCategory::Missing);
        assert_eq!(FileCategory::decode(9), StoredCategory::Missing);
        assert_eq!(FileCategory::decode(255), StoredCategory::Missing);
    }

    #[test]
    fn tests_vendored_generated_and_binary_are_low_priority() {
        let low: Vec<FileCategory> = ALL
            .into_iter()
            .filter(|category| category.priority() == CategoryPriority::Low)
            .collect();
        assert_eq!(
            low,
            [
                FileCategory::Test,
                FileCategory::Vendored,
                FileCategory::Generated,
                FileCategory::Binary
            ]
        );
    }

    #[test]
    fn binary_skip_wins_over_path_traits() {
        let category = FileCategory::of(
            &DocumentContent::Skipped(SkipReason::Binary),
            PathTraits::of("foo_test.go"),
            CodeOrigin::of("foo_test.go", &[]),
        );
        assert_eq!(category, FileCategory::Binary);
    }

    #[test]
    fn other_skip_reasons_do_not_make_a_file_binary() {
        let category = FileCategory::of(
            &DocumentContent::Skipped(SkipReason::TooLarge),
            PathTraits::of("main.go"),
            CodeOrigin::of("main.go", &[]),
        );
        assert_eq!(category, FileCategory::Default);
    }

    #[test]
    fn categorizes_paths() {
        assert_eq!(categorize("main.go"), FileCategory::Default);
        assert_eq!(categorize("pkg/foo_test.go"), FileCategory::Test);
        assert_eq!(categorize(".gitignore"), FileCategory::DotFile);
        assert_eq!(
            categorize("vendor/github.com/x/y.go"),
            FileCategory::Vendored
        );
        assert_eq!(categorize("config.yaml"), FileCategory::Config);
        assert_eq!(categorize("README.md"), FileCategory::Documentation);
    }

    #[test]
    fn test_paths_win_over_dot_files() {
        assert_eq!(categorize("test/.hidden_test.go"), FileCategory::Test);
    }

    #[test]
    fn generated_origin_wins_over_config() {
        let category = FileCategory::of(
            &DocumentContent::Bytes(Vec::new()),
            PathTraits::of("config.yaml"),
            CodeOrigin::Generated,
        );
        assert_eq!(category, FileCategory::Generated);
    }
}
