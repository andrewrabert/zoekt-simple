//! Go selectRepoSet / doSelectRepoSet: narrow the shards to search from a
//! repository filter at the top of the query.

use std::sync::Arc;

use super::ranked::RankedShard;
use super::set::Loaded;
use crate::eval::simplify::RepoSelection;
use crate::{RepoMetadata, Repository};
use zoekt_query::{Const, MatchOutcome, Membership, Q};

/// The shards a repository filter selects (Go's filtered and filteredAll).
#[derive(Debug)]
struct Filtered {
    shards: Vec<Arc<RankedShard>>,
    coverage: Coverage,
}

/// Whether the selected shards hold only wanted repositories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Coverage {
    Complete,
    Partial,
}

/// The shards a query must visit, and the query to run on them.
#[derive(Debug)]
pub(crate) struct Selection {
    pub(crate) shards: Vec<Arc<RankedShard>>,
    pub(crate) q: Q,
}

impl Loaded {
    /// Go selectRepoSet. A query that is not an And is wrapped in one and
    /// simplified afterwards, so a bare repository filter also selects.
    pub(crate) fn select(&self, q: Q) -> Selection {
        match q {
            Q::And(children) => self.select_children(children),
            other => {
                let Selection { shards, q } = self.select_children(vec![other]);
                Selection {
                    shards,
                    q: q.simplify(),
                }
            }
        }
    }

    /// Go doSelectRepoSet over the children of an And. Only the first
    /// repository filter is used.
    fn select_children(&self, mut children: Vec<Q>) -> Selection {
        for i in 0..children.len() {
            let filtered = match &children[i] {
                Q::RepoSet(set) => self.filter(|repo| match set.contains(&repo.name.0) {
                    Membership::Member => RepoSelection::Selected,
                    Membership::NonMember => RepoSelection::Rejected,
                }),
                Q::RepoIds(ids) => self.filter(|repo| match ids.contains(repo.id) {
                    Membership::Member => RepoSelection::Selected,
                    Membership::NonMember => RepoSelection::Rejected,
                }),
                Q::Repo(pattern) => {
                    self.filter(
                        |repo| match pattern.regex.is_match(repo.name.0.as_bytes()) {
                            MatchOutcome::Matched => RepoSelection::Selected,
                            MatchOutcome::Unmatched => RepoSelection::Rejected,
                        },
                    )
                }
                // Meta filters on repository metadata, so whole shards
                // without a matching repository are skipped.
                Q::Meta(meta) => self.filter(|repo| match &repo.metadata {
                    RepoMetadata::Unset => RepoSelection::Rejected,
                    RepoMetadata::Entries(entries) => match entries.get(&meta.field) {
                        None => RepoSelection::Rejected,
                        Some(value) => match meta.value.is_match(value.as_bytes()) {
                            MatchOutcome::Matched => RepoSelection::Selected,
                            MatchOutcome::Unmatched => RepoSelection::Rejected,
                        },
                    },
                }),
                _ => continue,
            };

            let Filtered { shards, coverage } = filtered;
            // Nothing to search, so the query need not change.
            if shards.is_empty() {
                return Selection {
                    shards,
                    q: Q::And(children),
                };
            }
            // Some selected shard holds repositories that are not wanted, so
            // the filter must stay.
            if coverage == Coverage::Partial {
                return Selection {
                    shards,
                    q: Q::And(children),
                };
            }

            // Every selected shard holds only wanted repositories, so the
            // filter is already applied: replace it by true once here instead
            // of in every shard's simplify.
            children[i] = Q::Const(Const::MatchAll);
            return Selection {
                shards,
                q: Q::And(children).simplify(),
            };
        }

        Selection {
            shards: self.shards.to_vec(),
            q: Q::And(children),
        }
    }

    /// The shards with any wanted repository, in rank order, and whether
    /// all of their repositories are wanted. A shard that lists no
    /// repository is never selected.
    fn filter(&self, wanted: impl Fn(&Repository) -> RepoSelection) -> Filtered {
        let mut shards = Vec::new();
        let mut coverage = Coverage::Complete;
        for shard in self.shards.iter() {
            let mut any = false;
            let mut all = true;
            for repo in shard.repos() {
                let selected = wanted(repo) == RepoSelection::Selected;
                any |= selected;
                all &= selected;
            }
            if any {
                shards.push(Arc::clone(shard));
                if !all {
                    coverage = Coverage::Partial;
                }
            }
        }
        Filtered { shards, coverage }
    }
}
