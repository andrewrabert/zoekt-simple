use zoekt_query::{GoRegex, MatchOutcome, SyntaxError};

use crate::bare_repo::BareRepo;
use crate::config::{IndexConfig, IndexName};
use crate::repos_dir::RepoPath;

/// A named index with its include/exclude filters compiled (Go IndexTarget).
#[derive(Debug, Clone)]
pub(crate) struct IndexTarget {
    name: IndexName,
    index_dir: zoekt_index::IndexDir,
    include: Vec<IncludeRule>,
    exclude: Vec<GoRegex>,
}

/// Go CompiledInclude: a repository pattern and the refs indexed for it.
#[derive(Debug, Clone)]
pub(crate) struct IncludeRule {
    repo: GoRegex,
    refs: RefSelection,
}

#[derive(Debug, Clone)]
pub(crate) enum RefSelection {
    /// No refs pattern: index HEAD only.
    Head,
    /// Index the branches and tags whose short names match.
    Matching(GoRegex),
}

/// How a target's filters treat one repository.
#[derive(Debug, Clone, Copy)]
pub(crate) enum RepoMatch<'a> {
    Excluded,
    Unmatched,
    /// The target has no include rules and takes every repository.
    CatchAll,
    Included(&'a RefSelection),
}

#[derive(Debug, thiserror::Error)]
pub enum TargetError {
    #[error("invalid include repo pattern {pattern:?}")]
    IncludeRepo {
        pattern: String,
        source: SyntaxError,
    },
    #[error("invalid include refs pattern {pattern:?}")]
    IncludeRefs {
        pattern: String,
        source: SyntaxError,
    },
    #[error("invalid exclude pattern {pattern:?}")]
    Exclude {
        pattern: String,
        source: SyntaxError,
    },
}

impl IndexTarget {
    /// Go compileTarget.
    pub(crate) fn compile(
        name: IndexName,
        index_dir: zoekt_index::IndexDir,
        config: &IndexConfig,
    ) -> Result<IndexTarget, TargetError> {
        let mut include = Vec::with_capacity(config.include.len());
        for entry in &config.include {
            let repo =
                entry
                    .repo
                    .parse::<GoRegex>()
                    .map_err(|source| TargetError::IncludeRepo {
                        pattern: entry.repo.clone(),
                        source,
                    })?;
            let refs = if entry.refs.is_empty() {
                RefSelection::Head
            } else {
                RefSelection::Matching(entry.refs.parse::<GoRegex>().map_err(|source| {
                    TargetError::IncludeRefs {
                        pattern: entry.refs.clone(),
                        source,
                    }
                })?)
            };
            include.push(IncludeRule { repo, refs });
        }
        let exclude = config
            .exclude
            .iter()
            .map(|pattern| {
                pattern
                    .parse::<GoRegex>()
                    .map_err(|source| TargetError::Exclude {
                        pattern: pattern.clone(),
                        source,
                    })
            })
            .collect::<Result<Vec<GoRegex>, TargetError>>()?;
        Ok(IndexTarget {
            name,
            index_dir,
            include,
            exclude,
        })
    }

    pub(crate) fn name(&self) -> &IndexName {
        &self.name
    }

    pub(crate) fn index_dir(&self) -> &zoekt_index::IndexDir {
        &self.index_dir
    }

    /// Go resolveBranchesForTarget's filter half, and targetIncludesRepo.
    pub(crate) fn match_repo(&self, repo: &RepoPath) -> RepoMatch<'_> {
        let name = repo.as_str().as_bytes();
        if self
            .exclude
            .iter()
            .any(|exclude| exclude.is_match(name) == MatchOutcome::Matched)
        {
            return RepoMatch::Excluded;
        }
        if self.include.is_empty() {
            return RepoMatch::CatchAll;
        }
        self.include
            .iter()
            .find(|rule| rule.repo.is_match(name) == MatchOutcome::Matched)
            .map_or(RepoMatch::Unmatched, |rule| RepoMatch::Included(&rule.refs))
    }
}

impl RepoMatch<'_> {
    /// The branches to index; empty means skip the repository.
    pub(crate) fn branches(self, dir: &zoekt_git::GitDir) -> Vec<zoekt_index::BranchName> {
        let head = || vec![zoekt_index::BranchName("HEAD".to_owned())];
        match self {
            RepoMatch::Excluded | RepoMatch::Unmatched => Vec::new(),
            RepoMatch::CatchAll | RepoMatch::Included(RefSelection::Head) => head(),
            RepoMatch::Included(RefSelection::Matching(pattern)) => {
                // Go resolveRefs: list branches and tags, keep matching
                // short names; a listing failure is logged and skips.
                match BareRepo::at(dir.clone()).branches_and_tags() {
                    Ok(names) => names
                        .into_iter()
                        .filter(|name| pattern.is_match(name.0.as_bytes()) == MatchOutcome::Matched)
                        .collect(),
                    Err(err) => {
                        tracing::warn!(dir = %dir, error = %zoekt_http::ErrorChain(&err), "list refs");
                        Vec::new()
                    }
                }
            }
        }
    }
}
