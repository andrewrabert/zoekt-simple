use std::cmp::Ordering;
use std::str::FromStr;

use zoekt_index::{GoSort, RepoListEntry};

/// What the repository list is sorted by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SortKey {
    Name,
    Size,
    Ram,
    Time,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SortDirection {
    Ascending,
    Descending,
}

/// The repository list's `order` parameter: `[rev]name`, `[rev]size`, `[rev]ram` or `[rev]time`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RepoOrder {
    key: SortKey,
    direction: SortDirection,
}

#[derive(Debug, thiserror::Error)]
#[error("unknown sort key {order:?}, allowed [rev]name, [rev]time or [rev]size")]
pub(crate) struct UnknownSortKey {
    order: String,
}

impl RepoOrder {
    /// Sorts with Go's unstable sort.Slice, then reverses for the rev orders.
    pub(crate) fn sort(self, repos: &mut [RepoListEntry]) {
        let compare: fn(&RepoListEntry, &RepoListEntry) -> Ordering = match self.key {
            SortKey::Name => |a, b| a.repository.name.0.cmp(&b.repository.name.0),
            SortKey::Size => |a, b| a.stats.content_bytes.cmp(&b.stats.content_bytes),
            SortKey::Ram => |a, b| a.stats.index_bytes.cmp(&b.stats.index_bytes),
            SortKey::Time => |a, b| {
                a.index_metadata
                    .index_time
                    .cmp(&b.index_metadata.index_time)
            },
        };
        repos.go_sort_by(compare);
        if self.direction == SortDirection::Descending {
            repos.reverse();
        }
    }
}

impl FromStr for RepoOrder {
    type Err = UnknownSortKey;

    fn from_str(order: &str) -> Result<RepoOrder, UnknownSortKey> {
        let key = match order {
            "" | "name" | "revname" => SortKey::Name,
            "size" | "revsize" => SortKey::Size,
            "ram" | "revram" => SortKey::Ram,
            "time" | "revtime" => SortKey::Time,
            _ => {
                return Err(UnknownSortKey {
                    order: order.to_owned(),
                });
            }
        };
        let direction = if order.starts_with("rev") {
            SortDirection::Descending
        } else {
            SortDirection::Ascending
        };
        Ok(RepoOrder { key, direction })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zoekt_index::{IndexMetadata, RepoName, RepoStats, Repository, Timestamp};

    fn entry(name: &str, content_bytes: u64, index_bytes: u64, unix_seconds: i64) -> RepoListEntry {
        let mut repository = Repository::default();
        repository.name = RepoName(name.to_owned());
        RepoListEntry {
            repository,
            index_metadata: IndexMetadata {
                index_time: Timestamp::from(
                    chrono::DateTime::from_timestamp(unix_seconds, 0)
                        .unwrap()
                        .fixed_offset(),
                ),
                ..Default::default()
            },
            stats: RepoStats {
                content_bytes,
                index_bytes,
                ..Default::default()
            },
        }
    }

    fn sorted_names(order: &str) -> Vec<String> {
        let mut repos = vec![
            entry("b", 30, 100, 2_000),
            entry("c", 10, 300, 1_000),
            entry("a", 20, 200, 3_000),
        ];
        order.parse::<RepoOrder>().unwrap().sort(&mut repos);
        repos
            .into_iter()
            .map(|repo| repo.repository.name.0)
            .collect()
    }

    #[test]
    fn empty_order_sorts_by_name_ascending() {
        assert_eq!(
            "".parse::<RepoOrder>().unwrap(),
            RepoOrder {
                key: SortKey::Name,
                direction: SortDirection::Ascending
            }
        );
    }

    #[test]
    fn rev_prefix_sorts_descending() {
        assert_eq!(
            "revtime".parse::<RepoOrder>().unwrap(),
            RepoOrder {
                key: SortKey::Time,
                direction: SortDirection::Descending
            }
        );
        assert_eq!(
            "ram".parse::<RepoOrder>().unwrap(),
            RepoOrder {
                key: SortKey::Ram,
                direction: SortDirection::Ascending
            }
        );
    }

    #[test]
    fn unknown_order_is_rejected_with_its_text() {
        for order in ["rev", "Name", "files", "revfiles", " name"] {
            let err = order.parse::<RepoOrder>().unwrap_err();
            assert_eq!(
                err.to_string(),
                format!("unknown sort key {order:?}, allowed [rev]name, [rev]time or [rev]size")
            );
        }
    }

    #[test]
    fn sorts_by_name() {
        assert_eq!(sorted_names("name"), ["a", "b", "c"]);
        assert_eq!(sorted_names("revname"), ["c", "b", "a"]);
    }

    #[test]
    fn sorts_by_content_size() {
        assert_eq!(sorted_names("size"), ["c", "a", "b"]);
        assert_eq!(sorted_names("revsize"), ["b", "a", "c"]);
    }

    #[test]
    fn sorts_by_index_memory() {
        assert_eq!(sorted_names("ram"), ["b", "a", "c"]);
        assert_eq!(sorted_names("revram"), ["c", "a", "b"]);
    }

    #[test]
    fn sorts_by_index_time() {
        assert_eq!(sorted_names("time"), ["c", "b", "a"]);
        assert_eq!(sorted_names("revtime"), ["a", "b", "c"]);
    }

    #[test]
    fn sorting_no_repositories_is_a_no_op() {
        let mut repos: Vec<RepoListEntry> = Vec::new();
        RepoOrder::from_str("revsize").unwrap().sort(&mut repos);
        assert!(repos.is_empty());
    }
}
