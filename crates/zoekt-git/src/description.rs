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

#[cfg(test)]
mod tests {
    use bstr::BString;
    use zoekt_index::{
        CommitUrlTemplate, FileUrlTemplate, LineFragmentTemplate, Rank, TenantId, Timestamp,
    };

    use super::*;
    use crate::{config::RepoConfig, repo::GitRepo};

    /// The zoekt config of a fresh bare repository whose config file is `text`.
    fn config(text: &str) -> ZoektConfig {
        let dir = tempfile::tempdir().expect("tempdir");
        gix::init_bare(dir.path()).expect("init bare repository");
        let repo = GitRepo::open(dir.path()).expect("open repository");
        std::fs::write(dir.path().join("config"), text).expect("write config");
        match ZoektConfig::read(&repo).expect("the config is valid") {
            RepoConfig::Loaded(config) => *config,
            RepoConfig::Unreadable(error) => panic!("config unreadable: {error}"),
        }
    }

    fn configured(text: &str) -> Repository {
        let mut description =
            RepoDescription::new(&GitDir::from(std::path::PathBuf::from("/r.git")));
        description.apply_config(config(text));
        description.into_repository()
    }

    fn commit(hex: &str, unix_seconds: i64) -> ResolvedCommit {
        let offset = chrono::FixedOffset::east_opt(0).expect("zero offset");
        ResolvedCommit {
            id: gix::ObjectId::from_hex(hex.as_bytes()).expect("valid hex"),
            tree: gix::ObjectId::empty_tree(gix::hash::Kind::Sha1),
            committed: Timestamp::from(
                chrono::DateTime::from_timestamp(unix_seconds, 0)
                    .expect("valid time")
                    .with_timezone(&offset),
            ),
        }
    }

    #[test]
    fn new_description_records_the_source_directory() {
        let description =
            RepoDescription::new(&GitDir::from(std::path::PathBuf::from("/srv/a.git")));
        assert_eq!(
            description.repository().source,
            RepoSource("/srv/a.git".to_owned())
        );
        assert_eq!(description.repository().name, RepoName::default());
    }

    #[test]
    fn config_sets_name_id_tenant_and_raw_options() {
        let repository = configured("[zoekt]\n\tname = acme/repo\n\trepoid = 9\n\ttenantid = 3\n");
        assert_eq!(repository.name, RepoName("acme/repo".to_owned()));
        assert_eq!(repository.id, zoekt_query::RepoId::from(9));
        assert_eq!(repository.tenant_id, TenantId(3));
        assert_eq!(
            repository.raw_config.get("name").map(String::as_str),
            Some("acme/repo")
        );
        assert_eq!(
            repository.raw_config.get("repoid").map(String::as_str),
            Some("9")
        );
        assert_eq!(repository.url, RepoUrl::default());
    }

    #[test]
    fn github_origin_names_the_repository_and_sets_templates_without_dot_git() {
        let repository = configured("[remote \"origin\"]\n\turl = git@github.com:org/repo.git\n");
        assert_eq!(repository.name, RepoName("github.com/org/repo".to_owned()));
        assert_eq!(
            repository.url,
            RepoUrl("https://github.com/org/repo".to_owned())
        );
        assert_eq!(
            repository.commit_url_template,
            CommitUrlTemplate(
                "{{URLJoinPath \"https://github.com/org/repo\" \"commit\" .Version}}".to_owned()
            )
        );
        assert_eq!(
            repository.line_fragment_template,
            LineFragmentTemplate("#L{{.LineNumber}}".to_owned())
        );
    }

    #[test]
    fn googlesource_origin_keeps_dot_git_in_templates_and_ranks_by_default() {
        let repository = configured(
            "[remote \"origin\"]\n\turl = https://chromium.googlesource.com/chromium/src.git\n",
        );
        assert_eq!(
            repository.name,
            RepoName("chromium.googlesource.com/chromium/src".to_owned())
        );
        assert_eq!(
            repository.url,
            RepoUrl("https://chromium.googlesource.com/chromium/src.git".to_owned())
        );
        assert_eq!(
            repository.file_url_template,
            FileUrlTemplate(
                "{{URLJoinPath \"https://chromium.googlesource.com/chromium/src.git\" \"+\" .Version .Path}}"
                    .to_owned()
            )
        );
        assert_eq!(repository.rank, Rank(7108));
    }

    #[test]
    fn unknown_origin_host_names_the_repository_without_templates() {
        let repository =
            configured("[remote \"origin\"]\n\turl = https://example.com/team/r.git\n");
        assert_eq!(repository.name, RepoName("example.com/team/r".to_owned()));
        assert_eq!(repository.url, RepoUrl::default());
        assert_eq!(repository.commit_url_template, CommitUrlTemplate::default());
    }

    #[test]
    fn unparsable_origin_leaves_the_repository_unnamed_but_applies_the_id() {
        let repository = configured("[zoekt]\n\trepoid = 5\n[remote \"origin\"]\n\turl = ://bad\n");
        assert_eq!(repository.name, RepoName::default());
        assert_eq!(repository.id, zoekt_query::RepoId::from(5));
    }

    #[test]
    fn configured_name_takes_precedence_over_origin() {
        let repository = configured(
            "[zoekt]\n\tname = mine\n[remote \"origin\"]\n\turl = https://github.com/org/repo\n",
        );
        assert_eq!(repository.name, RepoName("mine".to_owned()));
        assert_eq!(repository.url, RepoUrl::default());
        assert_eq!(repository.commit_url_template, CommitUrlTemplate::default());
    }

    #[test]
    fn typed_web_url_sets_templates_and_name_still_applies() {
        let repository = configured(
            "[zoekt]\n\tname = mine\n\tweb-url = https://git.example.com/r\n\tweb-url-type = gitea\n",
        );
        assert_eq!(repository.name, RepoName("mine".to_owned()));
        assert_eq!(
            repository.url,
            RepoUrl("https://git.example.com/r".to_owned())
        );
        assert_eq!(
            repository.file_url_template,
            FileUrlTemplate(
                "{{URLJoinPath \"https://git.example.com/r\" \"src/commit\" .Version .Path}}?display=source"
                    .to_owned()
            )
        );
    }

    #[test]
    fn unknown_web_url_type_sets_only_the_https_url_and_skips_the_name() {
        let repository = configured(
            "[zoekt]\n\tname = mine\n\tweb-url = ssh+git://git@host.example/r\n\tweb-url-type = bogus\n",
        );
        assert_eq!(repository.url, RepoUrl("https://host.example/r".to_owned()));
        assert_eq!(repository.name, RepoName::default());
        assert_eq!(repository.commit_url_template, CommitUrlTemplate::default());
    }

    #[test]
    fn invalid_typed_web_url_skips_url_and_name() {
        let repository =
            configured("[zoekt]\n\tname = mine\n\tweb-url = ://x\n\tweb-url-type = github\n");
        assert_eq!(repository.url, RepoUrl::default());
        assert_eq!(repository.name, RepoName::default());
    }

    #[test]
    fn plain_web_url_is_replaced_by_origin_templates_without_a_name() {
        let repository = configured(
            "[zoekt]\n\tweb-url = https://mirror.example/r\n[remote \"origin\"]\n\turl = https://github.com/org/repo\n",
        );
        assert_eq!(
            repository.url,
            RepoUrl("https://github.com/org/repo".to_owned())
        );
    }

    #[test]
    fn plain_web_url_is_kept_with_a_name() {
        let repository = configured("[zoekt]\n\tname = n\n\tweb-url = https://mirror.example/r\n");
        assert_eq!(
            repository.url,
            RepoUrl("https://mirror.example/r".to_owned())
        );
        assert_eq!(repository.commit_url_template, CommitUrlTemplate::default());
    }

    #[test]
    fn github_counters_rank_the_repository() {
        let repository = configured("[zoekt]\n\tname = n\n\tgithub-stars = 100\n");
        assert_eq!(repository.rank, Rank(6444));
    }

    #[test]
    fn no_traction_leaves_the_rank_unset() {
        assert_eq!(configured("[zoekt]\n\tname = n\n").rank, Rank::default());
    }

    #[test]
    fn branches_keep_their_order_and_the_latest_commit_date() {
        let mut description =
            RepoDescription::new(&GitDir::from(std::path::PathBuf::from("/r.git")));
        let newer = commit("1111111111111111111111111111111111111111", 2_000);
        let older = commit("2222222222222222222222222222222222222222", 1_000);
        description.add_branch(BranchName("main".to_owned()), &newer);
        description.add_branch(BranchName("dev".to_owned()), &older);
        let repository = description.into_repository();
        assert_eq!(
            repository.branches.iter().cloned().collect::<Vec<_>>(),
            vec![
                RepositoryBranch {
                    name: BranchName("main".to_owned()),
                    version: CommitId("1111111111111111111111111111111111111111".to_owned()),
                },
                RepositoryBranch {
                    name: BranchName("dev".to_owned()),
                    version: CommitId("2222222222222222222222222222222222222222".to_owned()),
                },
            ]
        );
        assert_eq!(repository.latest_commit_date, newer.committed);
    }

    #[test]
    fn branch_version_is_recorded_as_given() {
        let mut description =
            RepoDescription::new(&GitDir::from(std::path::PathBuf::from("/r.git")));
        description.add_branch_version(BranchName("main".to_owned()), CommitId("abc".to_owned()));
        assert_eq!(
            description
                .repository()
                .branches
                .iter()
                .cloned()
                .collect::<Vec<_>>(),
            vec![RepositoryBranch {
                name: BranchName("main".to_owned()),
                version: CommitId("abc".to_owned()),
            }]
        );
        assert_eq!(
            description.repository().latest_commit_date,
            Timestamp::default()
        );
    }

    #[test]
    fn submodule_without_url_is_named_by_its_path() {
        let description = RepoDescription::submodule(
            &TreePath::from(BString::from("third_party/lib")),
            &BaseUrl::Unknown,
        );
        assert_eq!(
            description.repository().name,
            RepoName("third_party/lib".to_owned())
        );
        assert_eq!(description.repository().url, RepoUrl::default());
    }

    #[test]
    fn github_submodule_gets_origin_name_and_templates() {
        let url = BaseUrl::Known(Box::new(
            "https://github.com/org/lib.git"
                .parse()
                .expect("the URL parses"),
        ));
        let description = RepoDescription::submodule(&TreePath::from(BString::from("lib")), &url);
        assert_eq!(
            description.repository().name,
            RepoName("github.com/org/lib".to_owned())
        );
        assert_eq!(
            description.repository().url,
            RepoUrl("https://github.com/org/lib".to_owned())
        );
        assert_eq!(
            description.repository().line_fragment_template,
            LineFragmentTemplate("#L{{.LineNumber}}".to_owned())
        );
    }

    #[test]
    fn submodule_on_unknown_host_keeps_its_url_and_origin_name() {
        let url = BaseUrl::Known(Box::new(
            "https://example.com/lib.git"
                .parse()
                .expect("the URL parses"),
        ));
        let description = RepoDescription::submodule(&TreePath::from(BString::from("lib")), &url);
        assert_eq!(
            description.repository().name,
            RepoName("example.com/lib".to_owned())
        );
        assert_eq!(
            description.repository().url,
            RepoUrl("https://example.com/lib.git".to_owned())
        );
        assert_eq!(
            description.repository().commit_url_template,
            CommitUrlTemplate::default()
        );
    }
}
