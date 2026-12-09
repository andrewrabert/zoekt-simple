//! Path-only go-enry predicates (IsTest, IsDotFile, IsVendor, IsConfiguration, IsDocumentation).

use crate::extension::ExtensionGuess;
use crate::gostd;
use crate::linguist::documentation::DOCUMENTATION_MATCHERS;
use crate::linguist::test::TEST_MATCHERS;
use crate::linguist::vendor::FAST_VENDOR_MATCHER;

/// go-enry configurationLanguages.
const CONFIGURATION_LANGUAGES: [&str; 7] =
    ["XML", "JSON", "TOML", "YAML", "MiniYAML", "INI", "SQL"];

/// What a path alone says about a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathTraits {
    test: TestFile,
    dot_file: DotFile,
    vendored: Vendoring,
    configuration: ConfigFile,
    documentation: DocFile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestFile {
    Test,
    NonTest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DotFile {
    Dot,
    NonDot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendoring {
    Vendored,
    NonVendored,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigFile {
    Config,
    NonConfig,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocFile {
    Documentation,
    NonDocumentation,
}

impl PathTraits {
    pub fn of(path: &str) -> PathTraits {
        // enry.IsTest
        let test = if TEST_MATCHERS.iter().any(|matcher| matcher.is_match(path)) {
            TestFile::Test
        } else {
            TestFile::NonTest
        };

        // enry.IsDotFile
        let cleaned = gostd::clean(path);
        let base = gostd::base(&cleaned);
        let dot_file = if base.starts_with('.') && base != "." {
            DotFile::Dot
        } else {
            DotFile::NonDot
        };

        // enry.IsVendor: any of Linguist's vendor patterns, as one collated regex.
        let vendored = if FAST_VENDOR_MATCHER.is_match(path.as_bytes()) {
            Vendoring::Vendored
        } else {
            Vendoring::NonVendored
        };

        // enry.IsConfiguration: the first language GetLanguageByExtension finds.
        let configuration = match ExtensionGuess::linguist_candidates(path).first() {
            Some(language) if CONFIGURATION_LANGUAGES.contains(language) => ConfigFile::Config,
            _ => ConfigFile::NonConfig,
        };

        // enry.IsDocumentation: any of Linguist's documentation patterns.
        let documentation = if DOCUMENTATION_MATCHERS
            .iter()
            .any(|matcher| matcher.is_match(path.as_bytes()))
        {
            DocFile::Documentation
        } else {
            DocFile::NonDocumentation
        };

        PathTraits {
            test,
            dot_file,
            vendored,
            configuration,
            documentation,
        }
    }

    pub fn test(&self) -> TestFile {
        self.test
    }

    pub fn dot_file(&self) -> DotFile {
        self.dot_file
    }

    pub fn vendoring(&self) -> Vendoring {
        self.vendored
    }

    pub fn configuration(&self) -> ConfigFile {
        self.configuration
    }

    pub fn documentation(&self) -> DocFile {
        self.documentation
    }
}
