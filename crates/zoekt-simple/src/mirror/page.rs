//! Pagination state taken from a code host's Link header.

/// The next page to request, or `Last` when the host reported none (Go's
/// `NextPage == 0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NextPage {
    Page(u32),
    Last,
}
