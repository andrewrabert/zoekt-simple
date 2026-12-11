use zoekt_index::{
    BranchName, CommitId, GoVec, ListedRepos, RepoList, RepoListEntry, RepoMetadata, RepoName,
    RepoStats, RepoUrl, TemplateData, Timestamp, UrlTemplate,
};

use crate::last_input::{AutoFocus, LastInput, MaxResults};
use crate::page_error::PageError;
use crate::request::{RepoLimit, RepoListRequest};

/// A branch's commit link, from the repository's commit URL template.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CommitUrl(pub(crate) String);

/// The repository list page (Go RepoListInput).
#[derive(Clone, Debug)]
pub(crate) struct RepoListInput {
    pub(crate) last: LastInput,
    pub(crate) stats: RepoStats,
    pub(crate) repos: GoVec<RepoRow>,
}

/// One repository of the list (Go web.Repository).
#[derive(Clone, Debug)]
pub(crate) struct RepoRow {
    pub(crate) name: RepoName,
    pub(crate) url: RepoUrl,
    pub(crate) index_time: Timestamp,
    pub(crate) branches: GoVec<BranchRow>,
    pub(crate) files: usize,
    pub(crate) metadata: RepoMetadata,
    pub(crate) size: u64,
    pub(crate) memory_size: u64,
}

/// One indexed branch of a repository (Go web.Branch).
#[derive(Clone, Debug)]
pub(crate) struct BranchRow {
    pub(crate) name: BranchName,
    pub(crate) version: CommitId,
    pub(crate) url: CommitUrl,
}

impl RepoListInput {
    /// Go serveListReposErr after List: order, aggregate the statistics of every
    /// listed repository, then keep the first num.
    pub(crate) fn new(
        request: RepoListRequest,
        list: RepoList,
    ) -> Result<RepoListInput, PageError> {
        let mut repos = match list.repos {
            ListedRepos::Entries(repos) => repos,
            ListedRepos::Unset => Vec::new(),
        };
        request.order.sort(&mut repos);

        let mut stats = RepoStats {
            repos: repos.len(),
            ..Default::default()
        };
        for repo in &repos {
            stats.add(&repo.stats);
        }

        let num = match request.limit {
            RepoLimit::All => MaxResults(0),
            RepoLimit::First(num) => {
                let kept = usize::try_from(num.0)
                    .unwrap_or(usize::MAX)
                    .min(repos.len());
                repos.truncate(kept);
                MaxResults(i64::try_from(kept).unwrap_or(i64::MAX))
            }
        };

        Ok(RepoListInput {
            last: LastInput {
                query: request.query_text,
                num,
                auto_focus: AutoFocus::Focused,
                ..Default::default()
            },
            stats,
            repos: repos.iter().map(RepoRow::new).collect::<Result<_, _>>()?,
        })
    }
}

impl RepoRow {
    /// Renders each branch's commit link. A commit URL template that does not
    /// parse is logged and renders every link empty, as Go's fallback template does.
    pub(crate) fn new(entry: &RepoListEntry) -> Result<RepoRow, PageError> {
        let repository = &entry.repository;
        let branches = match repository.commit_url_template.0.parse::<UrlTemplate>() {
            Ok(template) => repository
                .branches
                .iter()
                .map(|branch| {
                    Ok(BranchRow {
                        name: branch.name.clone(),
                        version: branch.version.clone(),
                        url: CommitUrl(template.render(&TemplateData::Branch(branch))?),
                    })
                })
                .collect::<Result<GoVec<_>, PageError>>()?,
            Err(err) => {
                tracing::warn!(error = %err, "text template parse error");
                repository
                    .branches
                    .iter()
                    .map(|branch| BranchRow {
                        name: branch.name.clone(),
                        version: branch.version.clone(),
                        url: CommitUrl::default(),
                    })
                    .collect()
            }
        };
        Ok(RepoRow {
            name: repository.name.clone(),
            url: repository.url.clone(),
            index_time: entry.index_metadata.index_time,
            branches,
            files: entry.stats.documents,
            metadata: repository.metadata.clone(),
            size: entry.stats.content_bytes,
            memory_size: entry.stats.index_bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zoekt_index::{CommitUrlTemplate, IndexMetadata, RepoUrl, Repository, RepositoryBranch};

    use crate::last_input::QueryText;

    fn branch(name: &str, version: &str) -> RepositoryBranch {
        RepositoryBranch {
            name: BranchName(name.to_owned()),
            version: CommitId(version.to_owned()),
        }
    }

    fn entry(name: &str, content_bytes: u64, template: &str) -> RepoListEntry {
        let mut repository = Repository::default();
        repository.name = RepoName(name.to_owned());
        repository.url = RepoUrl(format!("https://example.com/{name}"));
        repository.commit_url_template = CommitUrlTemplate(template.to_owned());
        repository.branches = GoVec::from(vec![branch("main", "abc123"), branch("dev", "def456")]);
        RepoListEntry {
            repository,
            index_metadata: IndexMetadata::default(),
            stats: RepoStats {
                repos: 1,
                shards: 2,
                documents: 3,
                content_bytes,
                index_bytes: 5,
                ..Default::default()
            },
        }
    }

    fn request(order: &str, num: &str) -> RepoListRequest {
        RepoListRequest {
            query_text: QueryText::from("r:x"),
            q: "r:x".parse().unwrap(),
            order: order.parse().unwrap(),
            limit: RepoLimit::from(num),
        }
    }

    fn list(entries: Vec<RepoListEntry>) -> RepoList {
        RepoList {
            repos: ListedRepos::Entries(entries),
            ..Default::default()
        }
    }

    fn names(input: &RepoListInput) -> Vec<&str> {
        input
            .repos
            .iter()
            .map(|repo| repo.name.0.as_str())
            .collect()
    }

    #[test]
    fn lists_every_repository_in_order_when_unlimited() {
        let input = RepoListInput::new(
            request("revsize", ""),
            list(vec![
                entry("a", 10, ""),
                entry("b", 30, ""),
                entry("c", 20, ""),
            ]),
        )
        .unwrap();
        assert_eq!(names(&input), ["b", "c", "a"]);
        assert_eq!(input.last.num, MaxResults(0));
        assert_eq!(input.last.query, QueryText::from("r:x"));
        assert_eq!(input.last.auto_focus, AutoFocus::Focused);
    }

    #[test]
    fn statistics_cover_every_listed_repository_before_truncation() {
        let input = RepoListInput::new(
            request("name", "1"),
            list(vec![entry("b", 10, ""), entry("a", 30, "")]),
        )
        .unwrap();
        assert_eq!(names(&input), ["a"]);
        assert_eq!(input.last.num, MaxResults(1));
        assert_eq!(input.stats.repos, 2);
        assert_eq!(input.stats.shards, 4);
        assert_eq!(input.stats.documents, 6);
        assert_eq!(input.stats.content_bytes, 40);
        assert_eq!(input.stats.index_bytes, 10);
    }

    #[test]
    fn limit_above_the_count_reports_the_count_shown() {
        let input =
            RepoListInput::new(request("name", "10"), list(vec![entry("a", 1, "")])).unwrap();
        assert_eq!(names(&input), ["a"]);
        assert_eq!(input.last.num, MaxResults(1));
    }

    #[test]
    fn unset_repository_list_is_empty() {
        let input = RepoListInput::new(request("name", "5"), RepoList::default()).unwrap();
        assert!(input.repos.is_empty());
        assert_eq!(input.stats.repos, 0);
        assert_eq!(input.last.num, MaxResults(0));
    }

    #[test]
    fn row_shows_repository_details() {
        let row = RepoRow::new(&entry("a", 7, "")).unwrap();
        assert_eq!(row.name, RepoName("a".to_owned()));
        assert_eq!(row.url, RepoUrl("https://example.com/a".to_owned()));
        assert_eq!(row.files, 3);
        assert_eq!(row.size, 7);
        assert_eq!(row.memory_size, 5);
        assert_eq!(row.metadata, RepoMetadata::Unset);
    }

    #[test]
    fn branches_link_their_commit_through_the_template() {
        let row =
            RepoRow::new(&entry("a", 1, "https://example.com/a/commit/{{.Version}}")).unwrap();
        let branches: Vec<(&str, &str, &str)> = row
            .branches
            .iter()
            .map(|b| (b.name.0.as_str(), b.version.0.as_str(), b.url.0.as_str()))
            .collect();
        assert_eq!(
            branches,
            [
                ("main", "abc123", "https://example.com/a/commit/abc123"),
                ("dev", "def456", "https://example.com/a/commit/def456"),
            ]
        );
    }

    #[test]
    fn unparsable_template_leaves_commit_links_empty() {
        let row = RepoRow::new(&entry("a", 1, "https://x/{{.Version")).unwrap();
        assert_eq!(row.branches.len(), 2);
        assert!(row.branches.iter().all(|b| b.url == CommitUrl::default()));
    }

    #[test]
    fn template_naming_an_unknown_branch_field_fails() {
        let err = RepoRow::new(&entry("a", 1, "https://x/{{.Commit}}")).unwrap_err();
        assert!(matches!(err, PageError::CommitUrl(_)), "{err:?}");
    }
}
