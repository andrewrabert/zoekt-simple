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
