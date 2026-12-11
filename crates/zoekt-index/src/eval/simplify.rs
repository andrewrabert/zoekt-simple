//! Go indexData.simplify / simplifyMultiRepo (index/eval.go): resolve
//! repository and language atoms against this shard before searching.

use zoekt_query::{
    Case, Const, Flags, GoRegex, MatchOutcome, Membership, Q, RegexpQuery, Scope, Substring,
};

use crate::repository::{RepoMetadata, Tombstone};
use crate::shard::data::{Shard, ShardRepo};
use crate::shard::repo_flags::FlagMatch;

/// Whether a repository satisfies a repository atom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RepoSelection {
    Selected,
    Rejected,
}

impl Shard {
    pub(crate) fn simplify(&self, q: Q) -> Q {
        let evaluated = q.map(&mut |q| match q {
            Q::Repo(repo) => {
                let regex = repo.regex.clone();
                self.simplify_repo(Q::Repo(repo), move |r: &ShardRepo| {
                    match regex.is_match(r.repository().name.as_str().as_bytes()) {
                        MatchOutcome::Matched => RepoSelection::Selected,
                        MatchOutcome::Unmatched => RepoSelection::Rejected,
                    }
                })
            }
            Q::RepoSet(set) => {
                let wanted = set.clone();
                self.simplify_repo(Q::RepoSet(set), move |r: &ShardRepo| {
                    match wanted.contains(r.repository().name.as_str()) {
                        Membership::Member => RepoSelection::Selected,
                        Membership::NonMember => RepoSelection::Rejected,
                    }
                })
            }
            Q::RawConfig(config) => {
                // Go reads the flags encoded at load time (rawConfigMasks).
                self.simplify_repo(Q::RawConfig(config), move |r: &ShardRepo| {
                    match r.flags().satisfies(config) {
                        FlagMatch::Satisfied => RepoSelection::Selected,
                        FlagMatch::Unsatisfied => RepoSelection::Rejected,
                    }
                })
            }
            Q::RepoIds(ids) => {
                let wanted = ids.clone();
                self.simplify_repo(Q::RepoIds(ids), move |r: &ShardRepo| {
                    match wanted.contains(r.repository().id) {
                        Membership::Member => RepoSelection::Selected,
                        Membership::NonMember => RepoSelection::Rejected,
                    }
                })
            }
            Q::Meta(meta) => {
                let field = meta.field.clone();
                let value = meta.value.clone();
                self.simplify_repo(Q::Meta(meta), move |r: &ShardRepo| {
                    match &r.repository().metadata {
                        RepoMetadata::Entries(entries) => match entries.get(&field) {
                            Some(v) => match value.is_match(v.as_bytes()) {
                                MatchOutcome::Matched => RepoSelection::Selected,
                                MatchOutcome::Unmatched => RepoSelection::Rejected,
                            },
                            None => RepoSelection::Rejected,
                        },
                        RepoMetadata::Unset => RepoSelection::Rejected,
                    }
                })
            }
            Q::Language(language) => {
                let metadata = self.metadata();
                let known = metadata.language_map.contains_key(language.as_str());
                if !known && metadata.index_feature_version.0 < 12 {
                    // Shards indexed before go-enry: fall back to matching
                    // file extensions, even if the shard lacks the language.
                    let extensions = language.linguist_extensions();
                    if !extensions.is_empty() {
                        let fragments: Vec<String> = extensions
                            .iter()
                            .map(|ext| GoRegex::quote_meta(ext))
                            .collect();
                        let pattern = format!("(?i)({})$", fragments.join("|"));
                        // An inlined copy of query.regexpQuery.
                        return match zoekt_query::Regexp::parse(&pattern, Flags::PERL) {
                            Err(_) => Q::Const(Const::MatchNothing),
                            Ok(re) => match &re.node {
                                zoekt_query::Node::Literal(literal) => Q::Substring(Substring {
                                    pattern: String::from(literal),
                                    case: Case::Insensitive,
                                    scope: Scope::FileName,
                                }),
                                _ => Q::Regexp(RegexpQuery {
                                    regexp: re,
                                    case: Case::Insensitive,
                                    scope: Scope::FileName,
                                }),
                            },
                        };
                    }
                }
                if known {
                    Q::Language(language)
                } else {
                    Q::Const(Const::MatchNothing)
                }
            }
            q => q,
        });
        evaluated.simplify()
    }

    /// Go simplifyMultiRepo: true when every live repository is wanted,
    /// false when none is, else the query unchanged.
    fn simplify_repo(&self, q: Q, wanted: impl Fn(&ShardRepo) -> RepoSelection) -> Q {
        let mut alive = 0;
        let mut count = 0;
        for repo in self.repos() {
            if repo.repository().tombstone == Tombstone::Searchable {
                alive += 1;
                if wanted(repo) == RepoSelection::Selected {
                    count += 1;
                }
            }
        }
        if count == alive {
            Q::Const(Const::MatchAll)
        } else if count > 0 {
            q
        } else {
            Q::Const(Const::MatchNothing)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use zoekt_query::{RepoId, RepoIds, RepoSet};

    use super::*;
    use crate::document::{Document, DocumentContent, Indexability, ShardDocument};
    use crate::file_match::FileName;
    use crate::go_vec::GoVec;
    use crate::metadata::ShardId;
    use crate::repository::{
        BranchName, CommitId, RepoName, Repository, RepositoryBranch, SubRepoPath,
    };
    use crate::shard::file::IndexFile;
    use crate::shard::shard_builder::ShardBuilder;
    use crate::time::Timestamp;

    /// Repository "repo" with ID 7 and branch "main".
    fn repository() -> Repository {
        Repository {
            id: zoekt_query::RepoId::from(7),
            branches: GoVec(vec![RepositoryBranch {
                name: BranchName("main".to_owned()),
                version: CommitId("abc123".to_owned()),
            }]),
            ..Repository::new(RepoName::try_from("repo".to_owned()).unwrap())
        }
    }

    /// A loaded shard of the repository holding one Go file, "main.go",
    /// that mentions "needle".
    fn shard(repository: Repository) -> (tempfile::TempDir, Shard) {
        let mut builder = ShardBuilder::new(
            repository,
            Timestamp::default(),
            ShardId("shard".to_owned()),
        )
        .unwrap();
        let document = Document {
            name: FileName::from(b"main.go".to_vec()),
            sub_repo_path: SubRepoPath::default(),
            branches: vec![BranchName("main".to_owned())],
            content: DocumentContent::Bytes(b"package main\n\nfunc needle() {}\n".to_vec()),
        };
        builder
            .add(ShardDocument::classify(document, Indexability::Indexable))
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("repo_v16.00000.zoekt");
        builder
            .write(std::fs::File::create(&path).unwrap())
            .unwrap();
        let shard = Shard::load(IndexFile::open(&path).unwrap()).unwrap();
        (dir, shard)
    }

    fn simplified(shard: &Shard, query: &str) -> Q {
        shard.simplify(query.parse().unwrap())
    }

    #[test]
    fn repo_regex_matching_every_repository_is_match_all() {
        let (_dir, shard) = shard(repository());
        assert!(matches!(
            simplified(&shard, "repo:^re"),
            Q::Const(Const::MatchAll)
        ));
    }

    #[test]
    fn repo_regex_matching_no_repository_is_match_nothing() {
        let (_dir, shard) = shard(repository());
        assert!(matches!(
            simplified(&shard, "repo:other"),
            Q::Const(Const::MatchNothing)
        ));
    }

    #[test]
    fn resolved_repository_atoms_fold_into_the_rest_of_the_query() {
        let (_dir, shard) = shard(repository());
        let Q::Substring(substring) = simplified(&shard, "repo:repo needle") else {
            panic!("the repository atom should fold away");
        };
        assert_eq!(substring.pattern, "needle");
        assert!(matches!(
            simplified(&shard, "repo:other needle"),
            Q::Const(Const::MatchNothing)
        ));
        assert!(matches!(
            simplified(&shard, "-repo:other"),
            Q::Const(Const::MatchAll)
        ));
    }

    #[test]
    fn content_atoms_are_left_for_the_search() {
        let (_dir, shard) = shard(repository());
        assert!(matches!(simplified(&shard, "needle"), Q::Substring(_)));
    }

    #[test]
    fn repo_set_resolves_by_repository_name() {
        let (_dir, shard) = shard(repository());
        let member: RepoSet = ["repo".to_owned(), "other".to_owned()]
            .into_iter()
            .collect();
        let stranger: RepoSet = ["other".to_owned()].into_iter().collect();
        assert!(matches!(
            shard.simplify(Q::RepoSet(member)),
            Q::Const(Const::MatchAll)
        ));
        assert!(matches!(
            shard.simplify(Q::RepoSet(stranger)),
            Q::Const(Const::MatchNothing)
        ));
    }

    #[test]
    fn repo_ids_resolve_by_repository_id() {
        let (_dir, shard) = shard(repository());
        let member: RepoIds = [RepoId::from(7), RepoId::from(9)].into_iter().collect();
        let stranger: RepoIds = [RepoId::from(9)].into_iter().collect();
        assert!(matches!(
            shard.simplify(Q::RepoIds(member)),
            Q::Const(Const::MatchAll)
        ));
        assert!(matches!(
            shard.simplify(Q::RepoIds(stranger)),
            Q::Const(Const::MatchNothing)
        ));
    }

    #[test]
    fn raw_config_filters_resolve_against_the_repository_flags() {
        let (_dir, shard) = shard(Repository {
            raw_config: BTreeMap::from([
                ("public".to_owned(), "1".to_owned()),
                ("fork".to_owned(), "0".to_owned()),
            ]),
            ..repository()
        });
        assert!(matches!(
            simplified(&shard, "public:yes"),
            Q::Const(Const::MatchAll)
        ));
        assert!(matches!(
            simplified(&shard, "public:no"),
            Q::Const(Const::MatchNothing)
        ));
        assert!(matches!(
            simplified(&shard, "fork:no"),
            Q::Const(Const::MatchAll)
        ));
        assert!(matches!(
            simplified(&shard, "archived:no"),
            Q::Const(Const::MatchAll)
        ));
        assert!(matches!(
            simplified(&shard, "archived:yes"),
            Q::Const(Const::MatchNothing)
        ));
    }

    #[test]
    fn meta_filters_match_the_metadata_field_value() {
        let (_dir, shard) = shard(Repository {
            metadata: RepoMetadata::Entries(BTreeMap::from([(
                "owner".to_owned(),
                "alice".to_owned(),
            )])),
            ..repository()
        });
        assert!(matches!(
            simplified(&shard, "meta.owner:^ali"),
            Q::Const(Const::MatchAll)
        ));
        assert!(matches!(
            simplified(&shard, "meta.owner:bob"),
            Q::Const(Const::MatchNothing)
        ));
        assert!(matches!(
            simplified(&shard, "meta.team:alice"),
            Q::Const(Const::MatchNothing)
        ));
    }

    #[test]
    fn meta_filters_never_match_a_repository_without_metadata() {
        let (_dir, shard) = shard(repository());
        assert!(matches!(
            simplified(&shard, "meta.owner:.*"),
            Q::Const(Const::MatchNothing)
        ));
    }

    #[test]
    fn language_present_in_the_shard_is_kept() {
        let (_dir, shard) = shard(repository());
        assert_eq!(simplified(&shard, "lang:go").to_string(), "lang:Go");
    }

    #[test]
    fn language_absent_from_the_shard_matches_nothing() {
        let (_dir, shard) = shard(repository());
        assert!(matches!(
            simplified(&shard, "lang:rust"),
            Q::Const(Const::MatchNothing)
        ));
    }

    #[test]
    fn shard_with_only_tombstoned_repositories_matches_every_repository_atom() {
        let (_dir, shard) = shard(Repository {
            tombstone: Tombstone::Tombstoned,
            ..repository()
        });
        assert!(matches!(
            simplified(&shard, "repo:other"),
            Q::Const(Const::MatchAll)
        ));
    }
}
