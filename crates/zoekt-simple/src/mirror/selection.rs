//! Repository selection settings shared by several mirrors.

/// Whether archived repositories are mirrored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ArchivedRepos {
    Include,
    #[default]
    Exclude,
}

/// Whether forks are mirrored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ForkedRepos {
    Include,
    #[default]
    Exclude,
}

/// What happens to local repositories that are gone from the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum StaleRepos {
    Keep,
    #[default]
    Delete,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_exclude_archived_and_forks_and_delete_stale_repos() {
        assert_eq!(ArchivedRepos::default(), ArchivedRepos::Exclude);
        assert_eq!(ForkedRepos::default(), ForkedRepos::Exclude);
        assert_eq!(StaleRepos::default(), StaleRepos::Delete);
    }
}
