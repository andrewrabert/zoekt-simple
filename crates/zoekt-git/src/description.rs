use zoekt_index::{
    BranchName, CommitId, GoUrl, GoUrlError, RepoName, RepoSource, RepoUrl, Repository,
    RepositoryBranch,
};

use crate::{
    config::{ConfiguredName, Origin, TractionRank, WebUrlSetting, ZoektConfig},
    git_dir::GitDir,
    hosting::{OriginHost, UnknownWebUrlType, WebTemplates, WebUrlType},
    repo::ResolvedCommit,
    submodule::BaseUrl,
    tree_path::TreePath,
};

/// The description of an indexed repository, built up from its config and
/// branches (Go: Options.BuildOptions.RepositoryDescription).
#[derive(Debug, Clone)]
pub(crate) struct RepoDescription(Repository);

#[derive(Debug, thiserror::Error)]
pub(crate) enum TemplateError {
    #[error(transparent)]
    WebUrl(GoUrlError),
    #[error(transparent)]
    UnknownType(#[from] UnknownWebUrlType),
    #[error(transparent)]
    OriginUrl(GoUrlError),
    #[error("unknown git hosting site {:?}", .0.to_string())]
    UnknownHost(Box<GoUrl>),
}

impl RepoDescription {
    pub(crate) fn new(source: &GitDir) -> RepoDescription {
        let mut repository = Repository::default();
        repository.source = RepoSource(source.to_string());
        RepoDescription(repository)
    }

    /// The description of a sub-repository at `path` reached through `url`:
    /// templates from the origin URL when they can be derived, and the path
    /// as name when nothing else names it.
    pub(crate) fn submodule(path: &TreePath, url: &BaseUrl) -> RepoDescription {
        let url_text = match url {
            BaseUrl::Known(url) => url.to_string(),
            BaseUrl::Unknown => String::new(),
        };
        let mut repository = Repository::default();
        repository.url = RepoUrl(url_text.clone());
        let mut description = RepoDescription(repository);
        if let BaseUrl::Known(url) = url
            && !url_text.is_empty()
            && let Err(error) = description.set_templates_from_origin((**url).clone())
        {
            tracing::warn!(path = %path, url = %url_text, %error, "setting templates from origin failed");
        }
        if description.0.name.0.is_empty() {
            description.0.name = RepoName(path.to_string());
        }
        description
    }

    /// Applies the repository's zoekt config (Go `setTemplatesFromRepoConfig`).
    /// Problems with the name or URL templates are logged; the ID, tenant, raw
    /// config and rank still apply.
    pub(crate) fn apply_config(&mut self, config: ZoektConfig) {
        self.0.id = config.repo_id;
        self.0.tenant_id = config.tenant_id;

        if let Err(error) = self.set_name_and_url(&config) {
            tracing::warn!(
                repo = %self.0.name.0,
                %error,
                "setting repository name and URL templates from git config failed"
            );
        }

        self.0.raw_config.extend(config.raw);

        if let TractionRank::Ranked(rank) = config.traction.rank(&self.0.name) {
            self.0.rank = rank;
        }
    }

    /// Records an indexed branch and keeps the latest commit date.
    pub(crate) fn add_branch(&mut self, branch: BranchName, commit: &ResolvedCommit) {
        self.0.branches.push(RepositoryBranch {
            name: branch,
            version: CommitId(commit.id.to_string()),
        });
        if commit.committed > self.0.latest_commit_date {
            self.0.latest_commit_date = commit.committed;
        }
    }

    pub(crate) fn add_branch_version(&mut self, branch: BranchName, version: CommitId) {
        self.0.branches.push(RepositoryBranch {
            name: branch,
            version,
        });
    }

    pub(crate) fn repository(&self) -> &Repository {
        &self.0
    }

    pub(crate) fn into_repository(self) -> Repository {
        self.0
    }

    /// Go `setNameAndURLFromRepoConfig`: zoekt.web-url (with its type) sets
    /// the URL and templates, zoekt.name the name; without a name the origin
    /// remote provides name and templates.
    fn set_name_and_url(&mut self, config: &ZoektConfig) -> Result<(), TemplateError> {
        match &config.web_url {
            WebUrlSetting::Typed { url, kind } => self.set_templates((**url).clone(), kind)?,
            WebUrlSetting::InvalidTyped(error) => return Err(TemplateError::WebUrl(error.clone())),
            WebUrlSetting::Plain(url) => self.0.url = url.clone(),
            WebUrlSetting::Unset => {}
        }

        match &config.name {
            ConfiguredName::Named(name) => self.0.name = name.clone(),
            ConfiguredName::Unnamed => match &config.origin {
                Origin::Missing => {}
                Origin::Remote(remote) => {
                    let url = remote.to_url().map_err(TemplateError::OriginUrl)?;
                    self.set_templates_from_origin(url)?;
                }
            },
        }
        Ok(())
    }

    /// Go `setTemplates`: the URL is set even when the type is unknown.
    fn set_templates(&mut self, url: GoUrl, kind: &str) -> Result<(), UnknownWebUrlType> {
        match kind.parse::<WebUrlType>() {
            Ok(kind) => {
                self.apply_templates(kind.templates(&url));
                Ok(())
            }
            Err(error) => {
                let url = if url.scheme() == "ssh+git" {
                    url.with_scheme("https".to_owned()).without_user()
                } else {
                    url
                };
                self.0.url = RepoUrl(url.to_string());
                Err(error)
            }
        }
    }

    /// Go `SetTemplatesFromOrigin`: the name is host plus path without
    /// ".git"; googlesource.com hosts get gitiles templates and github.com
    /// GitHub templates (for the path without ".git").
    fn set_templates_from_origin(&mut self, url: GoUrl) -> Result<(), TemplateError> {
        let trimmed = url
            .path()
            .strip_suffix(".git")
            .unwrap_or(url.path())
            .to_owned();
        let trimmed_url = url.clone().with_path(trimmed);
        self.0.name = RepoName::from(&trimmed_url);

        match WebUrlType::of_origin(&url) {
            OriginHost::Known(WebUrlType::Github) => {
                self.apply_templates(WebUrlType::Github.templates(&trimmed_url))
            }
            OriginHost::Known(kind) => self.apply_templates(kind.templates(&url)),
            OriginHost::Unknown => return Err(TemplateError::UnknownHost(Box::new(url))),
        }
        Ok(())
    }

    fn apply_templates(&mut self, templates: WebTemplates) {
        self.0.url = templates.url;
        self.0.commit_url_template = templates.commit;
        self.0.file_url_template = templates.file;
        self.0.line_fragment_template = templates.line;
    }
}
