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

#[cfg(test)]
mod tests {
    use super::*;

    use zoekt_query::RawConfig;

    fn flags(entries: &[(&str, &str)]) -> RepoFlags {
        let raw_config: BTreeMap<String, String> = entries
            .iter()
            .map(|&(key, value)| (key.to_owned(), value.to_owned()))
            .collect();
        RepoFlags::from(&raw_config)
    }

    #[test]
    fn encodes_two_bits_per_flag() {
        assert_eq!(flags(&[]), RepoFlags(0b10_10_10));
        assert_eq!(
            flags(&[("public", "1"), ("fork", "1"), ("archived", "1")]),
            RepoFlags(0b01_01_01)
        );
        assert_eq!(
            flags(&[("public", "1"), ("fork", "0"), ("archived", "true")]),
            RepoFlags(0b10_10_01)
        );
    }

    #[test]
    fn public_fork_matches_its_filters() {
        let repo = flags(&[("public", "1"), ("fork", "1")]);
        assert_eq!(repo.satisfies(RawConfig::OnlyPublic), FlagMatch::Satisfied);
        assert_eq!(
            repo.satisfies(RawConfig::OnlyPrivate),
            FlagMatch::Unsatisfied
        );
        assert_eq!(repo.satisfies(RawConfig::OnlyForks), FlagMatch::Satisfied);
        assert_eq!(repo.satisfies(RawConfig::NoForks), FlagMatch::Unsatisfied);
        assert_eq!(
            repo.satisfies(RawConfig::OnlyArchived),
            FlagMatch::Unsatisfied
        );
        assert_eq!(repo.satisfies(RawConfig::NoArchived), FlagMatch::Satisfied);
    }

    #[test]
    fn missing_flags_count_as_no() {
        let repo = flags(&[]);
        assert_eq!(repo.satisfies(RawConfig::OnlyPrivate), FlagMatch::Satisfied);
        assert_eq!(repo.satisfies(RawConfig::NoForks), FlagMatch::Satisfied);
        assert_eq!(
            repo.satisfies(RawConfig::OnlyPublic),
            FlagMatch::Unsatisfied
        );
    }
}
