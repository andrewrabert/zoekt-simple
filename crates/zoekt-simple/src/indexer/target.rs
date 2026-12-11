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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::config::Config;

    /// Compiles the only index of a config with the given index body.
    fn compile(index_yaml: &str) -> Result<IndexTarget, TargetError> {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.yaml");
        std::fs::write(&path, format!("indexes:\n  main:\n{index_yaml}")).unwrap();
        let config = Config::load(&path).unwrap();
        let (name, index) = config.resolved_indexes().into_iter().next().unwrap();
        IndexTarget::compile(
            name,
            zoekt_index::IndexDir::from(PathBuf::from("/data/index/main")),
            &index,
        )
    }

    fn repo(name: &str) -> RepoPath {
        RepoPath::from(name.to_owned())
    }

    fn branch_names(branches: Vec<zoekt_index::BranchName>) -> Vec<String> {
        branches.into_iter().map(|branch| branch.0).collect()
    }

    #[test]
    fn keeps_its_name_and_index_dir() {
        let target = compile("    exclude: []\n").unwrap();
        assert_eq!(target.name().as_str(), "main");
        assert_eq!(
            target.index_dir().as_path(),
            std::path::Path::new("/data/index/main")
        );
    }

    #[test]
    fn a_target_without_include_rules_takes_every_repository() {
        let target = compile("    exclude: []\n").unwrap();
        assert!(matches!(
            target.match_repo(&repo("github.com/o/r")),
            RepoMatch::CatchAll
        ));
    }

    #[test]
    fn exclusions_win_over_inclusions() {
        let target =
            compile("    include:\n      - repo: github.com/\n    exclude:\n      - /archive-\n")
                .unwrap();
        assert!(matches!(
            target.match_repo(&repo("github.com/o/archive-old")),
            RepoMatch::Excluded
        ));
        assert!(matches!(
            target.match_repo(&repo("github.com/o/live")),
            RepoMatch::Included(RefSelection::Head)
        ));
    }

    #[test]
    fn exclusions_apply_to_catch_all_targets() {
        let target = compile("    exclude:\n      - ^gitlab\\.com/\n").unwrap();
        assert!(matches!(
            target.match_repo(&repo("gitlab.com/o/r")),
            RepoMatch::Excluded
        ));
        assert!(matches!(
            target.match_repo(&repo("github.com/o/r")),
            RepoMatch::CatchAll
        ));
    }

    #[test]
    fn a_repository_matching_no_include_rule_is_unmatched() {
        let target = compile("    include:\n      - repo: ^github\\.com/core/\n").unwrap();
        assert!(matches!(
            target.match_repo(&repo("github.com/other/r")),
            RepoMatch::Unmatched
        ));
    }

    #[test]
    fn the_first_matching_include_rule_selects_the_refs() {
        let target = compile(concat!(
            "    include:\n",
            "      - repo: ^github\\.com/core/\n",
            "        refs: ^release/\n",
            "      - repo: ^github\\.com/\n",
        ))
        .unwrap();
        assert!(matches!(
            target.match_repo(&repo("github.com/core/api")),
            RepoMatch::Included(RefSelection::Matching(_))
        ));
        assert!(matches!(
            target.match_repo(&repo("github.com/misc/api")),
            RepoMatch::Included(RefSelection::Head)
        ));
    }

    #[test]
    fn invalid_patterns_name_the_offending_pattern() {
        let err = compile("    include:\n      - repo: \"(\"\n").unwrap_err();
        assert!(matches!(&err, TargetError::IncludeRepo { pattern, .. } if pattern == "("));
        assert_eq!(err.to_string(), "invalid include repo pattern \"(\"");

        let err = compile("    include:\n      - repo: x\n        refs: \"[\"\n").unwrap_err();
        assert!(matches!(&err, TargetError::IncludeRefs { pattern, .. } if pattern == "["));
        assert_eq!(err.to_string(), "invalid include refs pattern \"[\"");

        let err = compile("    exclude:\n      - \"*\"\n").unwrap_err();
        assert!(matches!(&err, TargetError::Exclude { pattern, .. } if pattern == "*"));
        assert_eq!(err.to_string(), "invalid exclude pattern \"*\"");
    }

    #[test]
    fn excluded_and_unmatched_repositories_have_no_branches() {
        let dir = zoekt_git::GitDir::from(PathBuf::from("/nonexistent.git"));
        assert!(RepoMatch::Excluded.branches(&dir).is_empty());
        assert!(RepoMatch::Unmatched.branches(&dir).is_empty());
    }

    #[test]
    fn head_selections_index_head_only() {
        let dir = zoekt_git::GitDir::from(PathBuf::from("/nonexistent.git"));
        assert_eq!(branch_names(RepoMatch::CatchAll.branches(&dir)), ["HEAD"]);
        assert_eq!(
            branch_names(RepoMatch::Included(&RefSelection::Head).branches(&dir)),
            ["HEAD"]
        );
    }

    #[test]
    fn a_refs_pattern_keeps_matching_branches_and_tags() {
        let temp = tempfile::tempdir().unwrap();
        gix::init_bare(temp.path()).unwrap();
        for name in [
            "refs/heads/main",
            "refs/heads/release/1.0",
            "refs/tags/v1.0",
            "refs/tags/release/2.0",
        ] {
            let path = temp.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "0123456789012345678901234567890123456789\n").unwrap();
        }
        let dir = zoekt_git::GitDir::from(temp.path().to_path_buf());
        let pattern = RefSelection::Matching("^(main|release/)".parse().unwrap());
        assert_eq!(
            branch_names(RepoMatch::Included(&pattern).branches(&dir)),
            ["main", "release/1.0", "release/2.0"]
        );
    }

    #[test]
    fn a_refs_pattern_on_an_unreadable_repository_skips_it() {
        let temp = tempfile::tempdir().unwrap();
        let dir = zoekt_git::GitDir::from(temp.path().join("missing.git"));
        let pattern = RefSelection::Matching(".*".parse().unwrap());
        assert!(RepoMatch::Included(&pattern).branches(&dir).is_empty());
    }
}
