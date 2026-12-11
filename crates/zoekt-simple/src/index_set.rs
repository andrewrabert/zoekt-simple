use std::collections::BTreeMap;

use crate::config::{Config, IndexConfig, IndexName};

/// The configured indexes plus a default index that is known to exist.
#[derive(Debug, Clone)]
pub(crate) struct IndexSet {
    default_index: IndexName,
    indexes: BTreeMap<IndexName, IndexConfig>,
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("default_index {:?} not found in indexes", .0.as_str())]
pub struct DefaultIndexMissing(IndexName);

impl IndexSet {
    pub(crate) fn default_index(&self) -> &IndexName {
        &self.default_index
    }

    pub(crate) fn iter(&self) -> std::collections::btree_map::Iter<'_, IndexName, IndexConfig> {
        self.indexes.iter()
    }
}

impl TryFrom<&Config> for IndexSet {
    type Error = DefaultIndexMissing;

    fn try_from(config: &Config) -> Result<IndexSet, DefaultIndexMissing> {
        let indexes = config.resolved_indexes();
        let default_index = config.resolved_default_index();
        if !indexes.contains_key(&default_index) {
            return Err(DefaultIndexMissing(default_index));
        }
        Ok(IndexSet {
            default_index,
            indexes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(yaml: &str) -> Config {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.yaml");
        std::fs::write(&path, yaml).unwrap();
        Config::load(&path).unwrap()
    }

    #[test]
    fn legacy_config_has_a_single_default_index() {
        let set = IndexSet::try_from(&config("")).unwrap();
        assert_eq!(set.default_index().as_str(), "default");
        let names: Vec<&str> = set.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["default"]);
    }

    #[test]
    fn configured_indexes_are_iterated_by_name() {
        let set = IndexSet::try_from(&config(
            "default_index: oss\nindexes:\n  work: {}\n  oss: {}\n  archive: {}\n",
        ))
        .unwrap();
        assert_eq!(set.default_index().as_str(), "oss");
        let names: Vec<&str> = set.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["archive", "oss", "work"]);
    }

    #[test]
    fn an_unset_default_index_must_still_exist() {
        let err = IndexSet::try_from(&config("indexes:\n  oss: {}\n")).unwrap_err();
        assert_eq!(
            err.to_string(),
            "default_index \"default\" not found in indexes"
        );
    }

    #[test]
    fn a_default_index_not_among_the_indexes_is_rejected() {
        let err = IndexSet::try_from(&config("default_index: missing\nindexes:\n  oss: {}\n"))
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "default_index \"missing\" not found in indexes"
        );
    }
}
