//! Repository filters (Go `query.Repo`, `RepoIDs`, `RepoSet`, `Meta` and `RawConfig`).

use std::collections::HashSet;
use std::fmt::{self, Display, Formatter};

use crate::regex::GoRegex;

/// A repository ID (Go `uint32` Repository.ID).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct RepoId(u32);

/// Matches repositories whose name matches the regex (Go `query.Repo`).
#[derive(Clone, Debug)]
pub struct Repo {
    pub regex: GoRegex,
}

/// Matches repositories by ID (Go `query.RepoIDs`).
#[derive(Clone, Debug, PartialEq)]
pub struct RepoIds(roaring::RoaringBitmap);

/// Matches repositories by name (Go `query.RepoSet`).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct RepoSet(HashSet<String>);

/// Matches repositories whose metadata field matches the regex (Go `query.Meta`).
#[derive(Clone, Debug)]
pub struct Meta {
    pub field: String,
    pub value: GoRegex,
}

/// Filters repositories on their raw config (Go `query.RawConfig`, one flag at a time).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawConfig {
    OnlyPublic,
    OnlyPrivate,
    OnlyForks,
    NoForks,
    OnlyArchived,
    NoArchived,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Membership {
    Member,
    NonMember,
}

#[allow(clippy::len_without_is_empty)]
impl RepoIds {
    pub fn contains(&self, id: RepoId) -> Membership {
        if self.0.contains(id.0) {
            Membership::Member
        } else {
            Membership::NonMember
        }
    }

    /// The number of IDs (Go `GetCardinality`).
    pub fn len(&self) -> u64 {
        self.0.len()
    }
}

#[allow(clippy::len_without_is_empty)]
impl RepoSet {
    pub fn contains(&self, name: &str) -> Membership {
        if self.0.contains(name) {
            Membership::Member
        } else {
            Membership::NonMember
        }
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
}

impl RawConfig {
    /// Go `uint8(r)`: the flag's bit.
    pub fn mask(self) -> u8 {
        match self {
            RawConfig::OnlyPublic => 1,
            RawConfig::OnlyPrivate => 2,
            RawConfig::OnlyForks => 1 << 2,
            RawConfig::NoForks => 2 << 2,
            RawConfig::OnlyArchived => 1 << 4,
            RawConfig::NoArchived => 2 << 4,
        }
    }
}

impl From<u32> for RepoId {
    fn from(id: u32) -> RepoId {
        RepoId(id)
    }
}

impl From<RepoId> for u32 {
    fn from(id: RepoId) -> u32 {
        id.0
    }
}

impl FromIterator<RepoId> for RepoIds {
    fn from_iter<I: IntoIterator<Item = RepoId>>(ids: I) -> RepoIds {
        RepoIds(ids.into_iter().map(u32::from).collect())
    }
}

impl FromIterator<String> for RepoSet {
    fn from_iter<I: IntoIterator<Item = String>>(names: I) -> RepoSet {
        RepoSet(names.into_iter().collect())
    }
}

impl Display for Repo {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "repo:{}", self.regex)
    }
}

impl Display for RepoIds {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let size = self.0.len();
        if size > 1 {
            return write!(f, "(repoids count:{size})");
        }
        // Go roaring Bitmap.String() of at most one ID.
        f.write_str("(repoids repoid={")?;
        for (i, id) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(",")?;
            }
            write!(f, "{id}")?;
        }
        f.write_str("})")
    }
}

impl Display for RepoSet {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        if self.0.len() > 5 {
            // Large sets being output are not useful.
            return write!(f, "(reposet size={})", self.0.len());
        }
        let mut repos: Vec<&str> = self.0.iter().map(String::as_str).collect();
        repos.sort_unstable();
        write!(f, "(reposet {})", repos.join(" "))
    }
}

impl Display for Meta {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "meta.{}:{}", self.field, self.value)
    }
}

impl Display for RawConfig {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let label = match self {
            RawConfig::OnlyPublic => "RcOnlyPublic",
            RawConfig::OnlyPrivate => "RcOnlyPrivate",
            RawConfig::OnlyForks => "RcOnlyForks",
            RawConfig::NoForks => "RcNoForks",
            RawConfig::OnlyArchived => "RcOnlyArchived",
            RawConfig::NoArchived => "RcNoArchived",
        };
        write!(f, "rawConfig:{label}")
    }
}
