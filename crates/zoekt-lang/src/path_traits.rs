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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_files_by_language_convention() {
        for path in [
            "pkg/server_test.go",
            "tests/FooTest.php",
            "src/test/java/com/x/FooTest.java",
            "src/test/java/TestFoo.java",
            "src/test/scala/FooSpec.scala",
            "app/test_models.py",
            "spec/model_spec.rb",
            "Project/FooTests.cs",
            "web/button.spec.tsx",
            "web/button.test.js",
        ] {
            assert_eq!(PathTraits::of(path).test(), TestFile::Test, "{path}");
        }
    }

    #[test]
    fn non_test_files() {
        for path in [
            "pkg/server.go",
            "app/models.py",
            "src/main/java/Foo.java",
            "web/button.tsx",
        ] {
            assert_eq!(PathTraits::of(path).test(), TestFile::NonTest, "{path}");
        }
    }

    #[test]
    fn dot_files_by_last_cleaned_element() {
        assert_eq!(PathTraits::of(".gitignore").dot_file(), DotFile::Dot);
        assert_eq!(PathTraits::of("a/.hidden/").dot_file(), DotFile::Dot);
        assert_eq!(
            PathTraits::of("a/.config/settings").dot_file(),
            DotFile::NonDot
        );
        assert_eq!(PathTraits::of("a/b/.").dot_file(), DotFile::NonDot);
        assert_eq!(PathTraits::of(".").dot_file(), DotFile::NonDot);
        assert_eq!(PathTraits::of("a/b/..").dot_file(), DotFile::NonDot);
    }

    #[test]
    fn vendored_paths() {
        for path in [
            "vendor/github.com/x/y.go",
            "web/node_modules/react/index.js",
            "third/bower_components/x.js",
            "dist/app.js",
            ".github/workflows/ci.yml",
        ] {
            assert_eq!(
                PathTraits::of(path).vendoring(),
                Vendoring::Vendored,
                "{path}"
            );
        }
        assert_eq!(
            PathTraits::of("src/main.rs").vendoring(),
            Vendoring::NonVendored
        );
    }

    #[test]
    fn configuration_files_by_first_extension_language() {
        for path in [
            "config.yaml",
            "data.json",
            "Cargo.toml",
            "pom.xml",
            "setup.ini",
        ] {
            assert_eq!(
                PathTraits::of(path).configuration(),
                ConfigFile::Config,
                "{path}"
            );
        }
        for path in ["main.rs", "Makefile", "schema.sql"] {
            assert_eq!(
                PathTraits::of(path).configuration(),
                ConfigFile::NonConfig,
                "{path}"
            );
        }
    }

    #[test]
    fn documentation_paths() {
        for path in [
            "docs/index.md",
            "README.md",
            "pkg/CHANGELOG",
            "LICENSE",
            "Documentation/x.txt",
        ] {
            assert_eq!(
                PathTraits::of(path).documentation(),
                DocFile::Documentation,
                "{path}"
            );
        }
        for path in ["src/lib.rs", "src/docs/x.md"] {
            assert_eq!(
                PathTraits::of(path).documentation(),
                DocFile::NonDocumentation,
                "{path}"
            );
        }
    }

    #[test]
    fn traits_are_independent() {
        assert_eq!(
            PathTraits::of("vendor/.eslintrc.json"),
            PathTraits {
                test: TestFile::NonTest,
                dot_file: DotFile::Dot,
                vendored: Vendoring::Vendored,
                configuration: ConfigFile::Config,
                documentation: DocFile::NonDocumentation,
            }
        );
    }
}
