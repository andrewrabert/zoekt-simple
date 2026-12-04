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
