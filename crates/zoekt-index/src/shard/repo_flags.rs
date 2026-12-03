//! The public, fork and archived flags of a repository (Go encodeRawConfig).

use std::collections::BTreeMap;

/// The raw config flag is "1".
const FLAG_YES: u8 = 1;
/// The raw config flag is anything else, or missing.
const FLAG_NO: u8 = 2;

/// Two bits per flag, in the order public, fork, archived.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct RepoFlags(u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlagMatch {
    Satisfied,
    Unsatisfied,
}

impl RepoFlags {
    /// Every bit of the filter is set in the flags.
    pub(crate) fn satisfies(self, filter: zoekt_query::RawConfig) -> FlagMatch {
        let mask = filter.mask();
        if mask & self.0 == mask {
            FlagMatch::Satisfied
        } else {
            FlagMatch::Unsatisfied
        }
    }
}

impl From<&BTreeMap<String, String>> for RepoFlags {
    fn from(raw_config: &BTreeMap<String, String>) -> RepoFlags {
        let encoded = ["public", "fork", "archived"].into_iter().enumerate().fold(
            0u8,
            |encoded, (index, flag)| {
                let value = match raw_config.get(flag).map(String::as_str) {
                    Some("1") => FLAG_YES,
                    _ => FLAG_NO,
                };
                encoded | value << (2 * index)
            },
        );
        RepoFlags(encoded)
    }
}
