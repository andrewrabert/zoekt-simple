//! The zoekt-simple YAML configuration (Go internal/config).

pub mod credential;
pub(crate) mod env;
pub mod github_orgs;
pub mod mirror_entry;
pub mod mirror_invocation;
pub mod mirrors;
pub mod netrc;
pub(crate) mod yaml;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use zoekt_index::NanoDuration;

use self::env::EnvTemplate;
use self::mirror_entry::MirrorEntry;
use self::yaml::ConfigYaml;

/// The loaded configuration. Zero durations and empty strings mean "unset",
/// as in Go's YAMLConfig; the consumers apply their defaults.
#[derive(Debug, Clone)]
pub struct Config {
    pub listen: String,
    pub data_dir: PathBuf,
    pub index_dir: PathBuf,
    pub fetch_interval: NanoDuration,
    pub mirror_interval: NanoDuration,
    pub index_timeout: NanoDuration,
    pub cpu_fraction: f64,
    pub max_log_age: NanoDuration,
    pub branches: BTreeMap<String, Vec<String>>,
    pub instructions: String,
    pub instructions_file: PathBuf,
    pub default_index: String,
    pub indexes: BTreeMap<IndexName, IndexConfig>,
    pub mirrors: Vec<MirrorEntry>,
}

/// The name of a search index (a key of `indexes`, or "default").
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IndexName(String);

/// A named search index with optional repo/branch filtering.
#[derive(Debug, Clone)]
pub struct IndexConfig {
    pub include: Vec<IncludeEntry>,
    pub exclude: Vec<String>,
    pub instructions: String,
    pub instructions_file: PathBuf,
}

/// A repo regex pattern and an optional (empty = unset) ref regex pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncludeEntry {
    pub repo: String,
    pub refs: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("read config {}", path.display())]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("parse config {}", path.display())]
    Parse {
        path: PathBuf,
        source: serde_norway::Error,
    },
    #[error("parse config {}", path.display())]
    Duration {
        path: PathBuf,
        source: zoekt_index::ParseDurationError,
    },
}

impl Config {
    /// Go LoadYAMLConfig: read the file, expand `${VAR}` / `${VAR:-default}`
    /// in the raw text, then decode the YAML.
    pub fn load(path: &Path) -> Result<Config, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_owned(),
            source,
        })?;
        let expanded = EnvTemplate::from(text.as_str()).expand();
        // An empty document decodes to the zero config, as in yaml.v3.
        let yaml = serde_norway::from_str::<Option<ConfigYaml>>(&expanded)
            .map_err(|source| ConfigError::Parse {
                path: path.to_owned(),
                source,
            })?
            .unwrap_or_default();
        Config::try_from(yaml).map_err(|source| ConfigError::Duration {
            path: path.to_owned(),
            source,
        })
    }

    /// Go ResolvedIndexes: the configured indexes, or a single "default"
    /// index synthesized from the legacy instructions and branches fields.
    pub fn resolved_indexes(&self) -> BTreeMap<IndexName, IndexConfig> {
        if !self.indexes.is_empty() {
            return self.indexes.clone();
        }
        let include = self
            .branches
            .iter()
            .flat_map(|(repo, branches)| {
                branches.iter().map(move |branch| IncludeEntry {
                    repo: format!("^{}$", zoekt_query::GoRegex::quote_meta(repo)),
                    refs: format!("^{}$", zoekt_query::GoRegex::quote_meta(branch)),
                })
            })
            .collect();
        let index = IndexConfig {
            include,
            exclude: Vec::new(),
            instructions: self.instructions.clone(),
            instructions_file: self.instructions_file.clone(),
        };
        BTreeMap::from([(IndexName::default_name(), index)])
    }

    /// Go ResolvedDefaultIndex: `default_index`, or "default" when unset.
    pub fn resolved_default_index(&self) -> IndexName {
        if self.default_index.is_empty() {
            IndexName::default_name()
        } else {
            IndexName(self.default_index.clone())
        }
    }
}

impl IndexName {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn default_name() -> IndexName {
        IndexName("default".to_owned())
    }
}

impl fmt::Display for IndexName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(yaml: &str) -> Result<Config, ConfigError> {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, yaml).expect("write");
        Config::load(&path)
    }

    #[test]
    fn loads_scalar_settings_and_durations() {
        let config = load(
            "listen: \":6070\"\ndata_dir: /data\nindex_dir: /index\nfetch_interval: 5m\nmirror_interval: 1h30m\nindex_timeout: 90s\ncpu_fraction: 0.5\nmax_log_age: 72h\ninstructions: be nice\ninstructions_file: /etc/zoekt/instructions.md\ndefault_index: work\n",
        )
        .expect("loads");
        assert_eq!(config.listen, ":6070");
        assert_eq!(config.data_dir, PathBuf::from("/data"));
        assert_eq!(config.index_dir, PathBuf::from("/index"));
        assert_eq!(config.fetch_interval, NanoDuration(300_000_000_000));
        assert_eq!(config.mirror_interval, NanoDuration(5_400_000_000_000));
        assert_eq!(config.index_timeout, NanoDuration(90_000_000_000));
        assert_eq!(config.cpu_fraction, 0.5);
        assert_eq!(config.max_log_age, NanoDuration(259_200_000_000_000));
        assert_eq!(config.instructions, "be nice");
        assert_eq!(
            config.instructions_file,
            PathBuf::from("/etc/zoekt/instructions.md")
        );
        assert_eq!(config.default_index, "work");
        assert!(config.mirrors.is_empty());
    }

    #[test]
    fn empty_file_loads_the_zero_config() {
        let config = load("").expect("loads");
        assert_eq!(config.listen, "");
        assert_eq!(config.data_dir, PathBuf::new());
        assert_eq!(config.fetch_interval, NanoDuration(0));
        assert_eq!(config.cpu_fraction, 0.0);
        assert!(config.branches.is_empty());
        assert!(config.indexes.is_empty());
        assert!(config.mirrors.is_empty());
    }

    #[test]
    fn expands_environment_references_before_parsing() {
        let config = load(
            "data_dir: ${CARGO_MANIFEST_DIR}/data\nlisten: ${ZOEKT_SIMPLE_TEST_VARIABLE_THAT_IS_NEVER_SET:-:7000}\n",
        )
        .expect("loads");
        assert_eq!(
            config.data_dir,
            PathBuf::from(format!("{}/data", env!("CARGO_MANIFEST_DIR")))
        );
        assert_eq!(config.listen, ":7000");
    }

    #[test]
    fn loads_named_indexes() {
        let config = load(
            "indexes:\n  work:\n    include:\n      - repo: ^github.com/acme/\n        refs: ^main$\n      - repo: ^gitlab\\.com/\n    exclude: [\"-archive$\"]\n    instructions: work code\n  empty: {}\n",
        )
        .expect("loads");
        let names: Vec<&str> = config.indexes.keys().map(IndexName::as_str).collect();
        assert_eq!(names, ["empty", "work"]);
        let work = &config.indexes[&IndexName("work".to_owned())];
        assert_eq!(
            work.include,
            [
                IncludeEntry {
                    repo: "^github.com/acme/".to_owned(),
                    refs: "^main$".to_owned(),
                },
                IncludeEntry {
                    repo: "^gitlab\\.com/".to_owned(),
                    refs: String::new(),
                },
            ]
        );
        assert_eq!(work.exclude, ["-archive$"]);
        assert_eq!(work.instructions, "work code");
        let empty = &config.indexes[&IndexName("empty".to_owned())];
        assert!(empty.include.is_empty());
        assert!(empty.exclude.is_empty());
    }

    #[test]
    fn missing_file_is_a_read_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("absent.yaml");
        match Config::load(&path) {
            Err(ConfigError::Read { path: got, source }) => {
                assert_eq!(got, path);
                assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn malformed_yaml_is_a_parse_error() {
        assert!(matches!(
            load("listen: [unclosed\n"),
            Err(ConfigError::Parse { .. })
        ));
        assert!(matches!(
            load("listen:\n  nested: map\n"),
            Err(ConfigError::Parse { .. })
        ));
    }

    #[test]
    fn bad_duration_is_a_duration_error() {
        assert!(matches!(
            load("fetch_interval: soon\n"),
            Err(ConfigError::Duration { .. })
        ));
    }

    #[test]
    fn integer_duration_is_rejected_like_yaml_v3() {
        match load("index_timeout: 30\n") {
            Err(ConfigError::Duration { source, .. }) => {
                assert_eq!(
                    source,
                    zoekt_index::ParseDurationError::Invalid("30".to_owned())
                );
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn configured_indexes_are_resolved_as_they_are() {
        let config = load(
            "branches:\n  github.com/a/b: [main]\nindexes:\n  only:\n    include:\n      - repo: x\n",
        )
        .expect("loads");
        let resolved = config.resolved_indexes();
        let names: Vec<&str> = resolved.keys().map(IndexName::as_str).collect();
        assert_eq!(names, ["only"]);
    }

    #[test]
    fn legacy_branches_resolve_to_a_default_index_of_quoted_patterns() {
        let config = load(
            "instructions: legacy\ninstructions_file: /i.md\nbranches:\n  github.com/a/b.c: [main, release/1.0+x]\n  gitlab.com/z: [dev]\n",
        )
        .expect("loads");
        let resolved = config.resolved_indexes();
        let names: Vec<&str> = resolved.keys().map(IndexName::as_str).collect();
        assert_eq!(names, ["default"]);
        let index = &resolved[&IndexName("default".to_owned())];
        assert_eq!(
            index.include,
            [
                IncludeEntry {
                    repo: "^github\\.com/a/b\\.c$".to_owned(),
                    refs: "^main$".to_owned(),
                },
                IncludeEntry {
                    repo: "^github\\.com/a/b\\.c$".to_owned(),
                    refs: "^release/1\\.0\\+x$".to_owned(),
                },
                IncludeEntry {
                    repo: "^gitlab\\.com/z$".to_owned(),
                    refs: "^dev$".to_owned(),
                },
            ]
        );
        assert!(index.exclude.is_empty());
        assert_eq!(index.instructions, "legacy");
        assert_eq!(index.instructions_file, PathBuf::from("/i.md"));
    }

    #[test]
    fn no_indexes_or_branches_resolve_to_an_unfiltered_default_index() {
        let resolved = load("").expect("loads").resolved_indexes();
        let index = &resolved[&IndexName("default".to_owned())];
        assert_eq!(resolved.len(), 1);
        assert!(index.include.is_empty());
    }

    #[test]
    fn default_index_name_falls_back_to_default() {
        assert_eq!(
            load("").expect("loads").resolved_default_index().as_str(),
            "default"
        );
        let named = load("default_index: work\n").expect("loads");
        assert_eq!(named.resolved_default_index().to_string(), "work");
    }
}
