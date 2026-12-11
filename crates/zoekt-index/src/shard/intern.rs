//! Interned strings numbered in first-seen order (Go symbolID /
//! symbolKindID).

use std::collections::HashMap;

/// Assigns each distinct string the next ID.
#[derive(Debug, Clone, Default)]
pub(crate) struct InternTable {
    ids: HashMap<String, u32>,
}

impl InternTable {
    pub(crate) fn intern(&mut self, value: &str) -> u32 {
        if let Some(&id) = self.ids.get(value) {
            return id;
        }
        let id = self.ids.len() as u32;
        self.ids.insert(value.to_owned(), id);
        id
    }

    /// The strings sorted by ID.
    pub(crate) fn in_id_order(&self) -> Vec<&str> {
        let mut entries: Vec<(&str, u32)> = self
            .ids
            .iter()
            .map(|(value, &id)| (value.as_str(), id))
            .collect();
        entries.sort_unstable_by_key(|&(_, id)| id);
        entries.into_iter().map(|(value, _)| value).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_strings_in_first_seen_order() {
        let mut table = InternTable::default();
        assert_eq!(table.intern("func"), 0);
        assert_eq!(table.intern("class"), 1);
        assert_eq!(table.intern("func"), 0);
        assert_eq!(table.intern(""), 2);
        assert_eq!(table.in_id_order(), ["func", "class", ""]);
    }

    #[test]
    fn empty_table_lists_nothing() {
        assert!(InternTable::default().in_id_order().is_empty());
    }
}
