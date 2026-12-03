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
