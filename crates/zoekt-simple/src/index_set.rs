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
