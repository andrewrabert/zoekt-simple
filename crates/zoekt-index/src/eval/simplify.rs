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
                    match regex.is_match(r.repository().name.0.as_bytes()) {
                        MatchOutcome::Matched => RepoSelection::Selected,
                        MatchOutcome::Unmatched => RepoSelection::Rejected,
                    }
                })
            }
            Q::RepoSet(set) => {
                let wanted = set.clone();
                self.simplify_repo(Q::RepoSet(set), move |r: &ShardRepo| {
                    match wanted.contains(&r.repository().name.0) {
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
