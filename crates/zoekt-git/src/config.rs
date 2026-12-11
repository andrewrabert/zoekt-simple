use std::{collections::BTreeMap, sync::LazyLock};

use bstr::ByteSlice;
use zoekt_index::{GoUrl, GoUrlError, Rank, RepoName, RepoSource, RepoUrl, Repository, TenantId};

use crate::hosting::{self, TemplateError, WebTemplates, WebUrlType};
use crate::repo::GitRepo;

/// The parts of a repository's local git config that describe it to zoekt:
/// the `[zoekt]` section and the origin remote.
#[derive(Debug, Clone)]
pub(crate) struct ZoektConfig {
    pub(crate) web_url: WebUrlSetting,
    /// zoekt.name; None when the key is missing or empty.
    pub(crate) name: Option<RepoName>,
    pub(crate) origin: Origin,
    pub(crate) repo_id: zoekt_query::RepoId,
    pub(crate) tenant_id: TenantId,
    pub(crate) traction: Traction,
    pub(crate) raw: BTreeMap<String, String>,
}

/// A repository with no zoekt.name, no origin remote and no URL to take a
/// name from.
#[derive(Debug, Clone, thiserror::Error)]
#[error("repository name is required")]
pub struct MissingName;

/// The config file, or why it could not be read; an unreadable config is
/// logged and indexing goes on without it.
#[derive(Debug)]
pub(crate) enum RepoConfig {
    Loaded(Box<ZoektConfig>),
    Unreadable(gix::Error),
}

/// zoekt.web-url, with zoekt.web-url-type when both are set.
#[derive(Debug, Clone)]
pub(crate) enum WebUrlSetting {
    Unset,
    Plain(RepoUrl),
    Typed { url: Box<GoUrl>, kind: String },
    InvalidTyped(GoUrlError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Origin {
    Remote(RemoteUrl),
    Missing,
}

/// The first URL of the origin remote, after url.<base>.insteadOf rewriting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteUrl(String);

/// The sum of the GitHub popularity counters in the zoekt section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Traction(i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TractionRank {
    Ranked(Rank),
    Unranked,
}

#[derive(Debug, thiserror::Error)]
pub enum InvalidConfig {
    #[error("zoekt.repoid")]
    RepoId(#[source] zoekt_index::ParseRepoIdError),
    #[error(transparent)]
    TenantId(InvalidTenantId),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid zoekt.tenantID {0:?}")]
pub struct InvalidTenantId(String);

/// "user@host:path", the scp-like form of an SSH URL.
static SSH_RELATIVE_URL: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^([^@]+)@([^:]+):(.*)$").expect("the SSH URL pattern is valid")
});

const TRACTION_KEYS: [&str; 4] = [
    "github-stars",
    "github-forks",
    "github-watchers",
    "github-subscribers",
];

impl ZoektConfig {
    /// The repository this config describes, read from the repository at
    /// `source`.
    ///
    /// zoekt.web-url and zoekt.web-url-type set the URL and the link
    /// templates. zoekt.name sets the name. When zoekt.name is missing, the
    /// origin remote sets the name and the templates. When both are missing,
    /// the name comes from the URL. An invalid web-url leaves the repository
    /// unnamed by zoekt.name and the origin remote. Problems with the URL and
    /// templates are logged.
    pub(crate) fn into_repository(self, source: RepoSource) -> Result<Repository, MissingName> {
        let mut templates = WebTemplates::default();
        let mut name = None;
        let applied = 'apply: {
            match &self.web_url {
                WebUrlSetting::Typed { url, kind } => match kind.parse::<WebUrlType>() {
                    Ok(kind) => templates = kind.templates(url),
                    Err(error) => {
                        let url = if url.scheme() == "ssh+git" {
                            (**url)
                                .clone()
                                .with_scheme("https".to_owned())
                                .without_user()
                        } else {
                            (**url).clone()
                        };
                        templates.url = RepoUrl(url.to_string());
                        break 'apply Err(TemplateError::from(error));
                    }
                },
                WebUrlSetting::InvalidTyped(error) => {
                    break 'apply Err(TemplateError::WebUrl(error.clone()));
                }
                WebUrlSetting::Plain(url) => templates.url = url.clone(),
                WebUrlSetting::Unset => {}
            }
            match (self.name, &self.origin) {
                (Some(configured), _) => {
                    name = Some(configured);
                    Ok(())
                }
                (None, Origin::Missing) => Ok(()),
                (None, Origin::Remote(remote)) => match remote.to_url() {
                    Ok(url) => {
                        let (origin_name, origin_templates) = hosting::origin(&url);
                        name = origin_name;
                        origin_templates.map(|origin_templates| templates = origin_templates)
                    }
                    Err(error) => Err(TemplateError::OriginUrl(error)),
                },
            }
        };
        if let Err(error) = applied {
            tracing::warn!(
                repo = name.as_ref().map_or("", RepoName::as_str),
                %error,
                "setting repository name and URL templates from git config failed"
            );
        }
        let rank = self.traction.rank(name.as_ref());

        let name = match name {
            Some(name) => name,
            None => templates
                .url
                .0
                .parse::<GoUrl>()
                .ok()
                .and_then(|url| RepoName::try_from(&url).ok())
                .ok_or(MissingName)?,
        };
        let mut repository = Repository::new(name);
        repository.id = self.repo_id;
        repository.tenant_id = self.tenant_id;
        repository.source = source;
        repository.url = templates.url;
        repository.commit_url_template = templates.commit;
        repository.file_url_template = templates.file;
        repository.line_fragment_template = templates.line;
        repository.raw_config = self.raw;
        if let TractionRank::Ranked(rank) = rank {
            repository.rank = rank;
        }
        Ok(repository)
    }

    /// Reads $GIT_DIR/config the way go-git's `Repository.Config` does: only
    /// that file, no includes, a missing file reads as empty. All `[zoekt]`
    /// sections are merged; keys match case-insensitively with the last value
    /// winning. An invalid zoekt.repoid or zoekt.tenantID is an error.
    pub(crate) fn read(repo: &GitRepo) -> Result<RepoConfig, InvalidConfig> {
        let bytes = match std::fs::read(repo.git_dir().join("config")) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Ok(RepoConfig::Unreadable(gix::Error::from_error(error))),
        };
        let file = match gix::config::File::from_bytes_no_includes(
            &bytes,
            gix::config::file::Metadata::api(),
            gix::config::file::init::Options::default(),
        ) {
            Ok(file) => file,
            Err(error) => return Ok(RepoConfig::Unreadable(error)),
        };

        let mut options: Vec<(String, String)> = Vec::new();
        // url.<base>.insteadOf rules: (base, insteadOf), merged by base.
        let mut instead_of: Vec<(String, String)> = Vec::new();
        let mut origin_urls: Vec<String> = Vec::new();
        let mut origin_push_urls: Vec<String> = Vec::new();
        for section in file.sections() {
            let header = section.header();
            let name = header.name();
            match header.subsection_name() {
                None if name.eq_ignore_ascii_case(b"zoekt") => {
                    for (key, value) in section.body() {
                        options.push((key, value.to_str_lossy().into_owned()));
                    }
                }
                Some(subsection)
                    if name.eq_ignore_ascii_case(b"remote")
                        && subsection.as_bytes() == b"origin".as_slice() =>
                {
                    for (key, value) in section.body() {
                        if key.eq_ignore_ascii_case("url") {
                            origin_urls.push(value.to_str_lossy().into_owned());
                        } else if key.eq_ignore_ascii_case("pushurl") {
                            origin_push_urls.push(value.to_str_lossy().into_owned());
                        }
                    }
                }
                Some(subsection) if name.eq_ignore_ascii_case(b"url") => {
                    let base = subsection.to_str_lossy().into_owned();
                    let value = section
                        .body()
                        .into_iter()
                        .filter(|(key, _)| key.eq_ignore_ascii_case("insteadOf"))
                        .last()
                        .map(|(_, value)| value.to_str_lossy().into_owned());
                    match instead_of
                        .iter_mut()
                        .find(|(existing, _)| *existing == base)
                    {
                        Some(rule) => {
                            if let Some(value) = value {
                                rule.1 = value;
                            }
                        }
                        None => instead_of.push((base, value.unwrap_or_default())),
                    }
                }
                _ => {}
            }
        }

        let get = |key: &str| -> String {
            options
                .iter()
                .rev()
                .find(|(name, _)| name.eq_ignore_ascii_case(key))
                .map_or_else(String::new, |(_, value)| value.clone())
        };

        let repo_id = match get("repoid").as_str() {
            "" => zoekt_query::RepoId::default(),
            value => Repository::parse_id(value).map_err(InvalidConfig::RepoId)?,
        };

        // Tenant 0 means no tenant, so a malformed ID fails instead of becoming 0.
        let tenant_id = match get("tenantID").as_str() {
            "" => TenantId::default(),
            value => match value.parse::<i64>() {
                Ok(id) if id >= 0 => TenantId(id),
                _ => return Err(InvalidConfig::TenantId(InvalidTenantId(value.to_owned()))),
            },
        };

        let web_url = match (get("web-url").as_str(), get("web-url-type").as_str()) {
            ("", _) => WebUrlSetting::Unset,
            (url, "") => WebUrlSetting::Plain(RepoUrl(url.to_owned())),
            (url, kind) => match url.parse::<GoUrl>() {
                Ok(url) => WebUrlSetting::Typed {
                    url: Box::new(url),
                    kind: kind.to_owned(),
                },
                Err(error) => WebUrlSetting::InvalidTyped(error),
            },
        };

        let name = RepoName::try_from(get("name")).ok();

        let traction = Traction(
            TRACTION_KEYS
                .iter()
                .filter_map(|key| get(key).parse::<i64>().ok())
                .fold(0, i64::wrapping_add),
        );

        // go-git rewrites every remote URL with the longest matching insteadOf.
        let origin = match origin_urls.into_iter().chain(origin_push_urls).next() {
            Some(url) => {
                let mut longest: Option<&(String, String)> = None;
                for rule in &instead_of {
                    if url.starts_with(rule.1.as_str())
                        && longest.is_none_or(|current| current.1.len() < rule.1.len())
                    {
                        longest = Some(rule);
                    }
                }
                let url = match longest {
                    Some((base, prefix)) => format!("{base}{}", &url[prefix.len()..]),
                    None => url,
                };
                if url.is_empty() {
                    Origin::Missing
                } else {
                    Origin::Remote(RemoteUrl(url))
                }
            }
            None => Origin::Missing,
        };

        let raw = options.iter().cloned().collect();

        Ok(RepoConfig::Loaded(Box::new(ZoektConfig {
            web_url,
            name,
            origin,
            repo_id,
            tenant_id,
            traction,
            raw,
        })))
    }
}

impl RemoteUrl {
    /// Parses the remote URL, first turning the scp-like "user@host:path" into
    /// "ssh+git://user@host/path".
    pub(crate) fn to_url(&self) -> Result<GoUrl, GoUrlError> {
        let rewritten = match SSH_RELATIVE_URL.captures(&self.0) {
            Some(parts) => format!("ssh+git://{}@{}/{}", &parts[1], &parts[2], &parts[3]),
            None => self.0.clone(),
        };
        rewritten.parse()
    }
}

impl Traction {
    /// The repository rank from its traction. Everything on googlesource.com
    /// counts as 1000 stars when it has none.
    pub(crate) fn rank(self, name: Option<&RepoName>) -> TractionRank {
        let on_googlesource = name.is_some_and(|name| name.as_str().contains("googlesource.com/"));
        let traction = if on_googlesource && self.0 == 0 {
            1000
        } else {
            self.0
        };
        if traction <= 0 {
            return TractionRank::Unranked;
        }
        let log = (traction as f64).ln();
        TractionRank::Ranked(Rank(((1.0 - 1.0 / (1.0 + log).powf(0.6)) * 10000.0) as u16))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zoekt_index::{CommitUrlTemplate, FileUrlTemplate, LineFragmentTemplate};

    /// Reads `text` as the config file of a fresh bare repository.
    fn read(text: &str) -> Result<RepoConfig, InvalidConfig> {
        let dir = tempfile::tempdir().expect("tempdir");
        gix::init_bare(dir.path()).expect("init bare repository");
        let repo = GitRepo::open(dir.path()).expect("open repository");
        std::fs::write(dir.path().join("config"), text).expect("write config");
        ZoektConfig::read(&repo)
    }

    fn loaded(text: &str) -> ZoektConfig {
        match read(text).expect("the config is valid") {
            RepoConfig::Loaded(config) => *config,
            RepoConfig::Unreadable(error) => panic!("config unreadable: {error}"),
        }
    }

    #[test]
    fn missing_config_file_reads_as_empty() {
        let dir = tempfile::tempdir().expect("tempdir");
        gix::init_bare(dir.path()).expect("init bare repository");
        let repo = GitRepo::open(dir.path()).expect("open repository");
        std::fs::remove_file(dir.path().join("config")).expect("remove config");
        let RepoConfig::Loaded(config) = ZoektConfig::read(&repo).expect("valid") else {
            panic!("a missing config is loaded as empty");
        };
        assert!(matches!(config.web_url, WebUrlSetting::Unset));
        assert!(config.name.is_none());
        assert_eq!(config.origin, Origin::Missing);
        assert_eq!(config.repo_id, zoekt_query::RepoId::default());
        assert_eq!(config.tenant_id, TenantId::default());
        assert_eq!(config.traction, Traction(0));
        assert!(config.raw.is_empty());
    }

    #[test]
    fn config_without_zoekt_section_has_defaults() {
        let config = loaded("[core]\n\tbare = true\n");
        assert!(matches!(config.web_url, WebUrlSetting::Unset));
        assert!(config.name.is_none());
        assert!(config.raw.is_empty());
    }

    #[test]
    fn reads_name_and_plain_web_url() {
        let config = loaded("[zoekt]\n\tname = my/repo\n\tweb-url = https://example.com/r\n");
        assert!(matches!(config.name, Some(ref name) if name.as_str() == "my/repo"));
        assert!(matches!(
            config.web_url,
            WebUrlSetting::Plain(RepoUrl(ref url)) if url == "https://example.com/r"
        ));
    }

    #[test]
    fn plain_web_url_is_not_parsed() {
        let config = loaded("[zoekt]\n\tweb-url = ://not a url\n");
        assert!(matches!(
            config.web_url,
            WebUrlSetting::Plain(RepoUrl(ref url)) if url == "://not a url"
        ));
    }

    #[test]
    fn web_url_with_type_is_typed() {
        let config = loaded("[zoekt]\n\tweb-url = https://example.com/r\n\tweb-url-type = gitea\n");
        let WebUrlSetting::Typed { url, kind } = config.web_url else {
            panic!("expected a typed web URL, got {:?}", config.web_url);
        };
        assert_eq!(url.to_string(), "https://example.com/r");
        assert_eq!(kind, "gitea");
    }

    #[test]
    fn web_url_type_alone_leaves_web_url_unset() {
        let config = loaded("[zoekt]\n\tweb-url-type = github\n");
        assert!(matches!(config.web_url, WebUrlSetting::Unset));
    }

    #[test]
    fn unparsable_typed_web_url_is_invalid() {
        let config = loaded("[zoekt]\n\tweb-url = ://x\n\tweb-url-type = github\n");
        assert!(matches!(config.web_url, WebUrlSetting::InvalidTyped(_)));
    }

    #[test]
    fn zoekt_sections_merge_with_case_insensitive_keys_and_last_value_winning() {
        let config = loaded("[zoekt]\n\tName = first\n[ZOEKT]\n\tname = second\n");
        assert!(matches!(config.name, Some(ref name) if name.as_str() == "second"));
    }

    #[test]
    fn zoekt_subsections_are_ignored() {
        let config = loaded("[zoekt \"x\"]\n\tname = sub\n");
        assert!(config.name.is_none());
    }

    #[test]
    fn reads_repo_id_and_tenant_id() {
        let config = loaded("[zoekt]\n\trepoid = 42\n\ttenantID = 7\n");
        assert_eq!(config.repo_id, zoekt_query::RepoId::from(42));
        assert_eq!(config.tenant_id, TenantId(7));
    }

    #[test]
    fn invalid_repo_id_fails() {
        assert!(matches!(
            read("[zoekt]\n\trepoid = abc\n"),
            Err(InvalidConfig::RepoId(_))
        ));
    }

    #[test]
    fn negative_tenant_id_fails() {
        assert!(matches!(
            read("[zoekt]\n\ttenantid = -1\n"),
            Err(InvalidConfig::TenantId(InvalidTenantId(ref value))) if value == "-1"
        ));
    }

    #[test]
    fn non_numeric_tenant_id_fails() {
        let Err(InvalidConfig::TenantId(error)) = read("[zoekt]\n\ttenantID = acme\n") else {
            panic!("a non-numeric tenant fails");
        };
        assert_eq!(error, InvalidTenantId("acme".to_owned()));
        assert_eq!(error.to_string(), "invalid zoekt.tenantID \"acme\"");
    }

    #[test]
    fn traction_sums_numeric_github_counters() {
        let config = loaded(
            "[zoekt]\n\tgithub-stars = 10\n\tgithub-forks = 5\n\tgithub-watchers = many\n\tgithub-subscribers = 2\n",
        );
        assert_eq!(config.traction, Traction(17));
    }

    #[test]
    fn raw_config_keeps_every_zoekt_option() {
        let config =
            loaded("[zoekt]\n\tname = r\n\tcustom = v\n\tcustom = w\n[core]\n\tbare = true\n");
        assert_eq!(
            config.raw,
            BTreeMap::from([
                ("custom".to_owned(), "w".to_owned()),
                ("name".to_owned(), "r".to_owned()),
            ])
        );
    }

    #[test]
    fn origin_is_the_first_origin_url() {
        let config = loaded(
            "[remote \"upstream\"]\n\turl = https://example.com/up\n[remote \"origin\"]\n\turl = https://example.com/a\n\turl = https://example.com/b\n",
        );
        assert_eq!(
            config.origin,
            Origin::Remote(RemoteUrl("https://example.com/a".to_owned()))
        );
    }

    #[test]
    fn origin_falls_back_to_the_push_url() {
        let config = loaded("[remote \"origin\"]\n\tpushurl = https://example.com/push\n");
        assert_eq!(
            config.origin,
            Origin::Remote(RemoteUrl("https://example.com/push".to_owned()))
        );
    }

    #[test]
    fn origin_url_is_preferred_over_an_earlier_push_url() {
        let config = loaded(
            "[remote \"origin\"]\n\tpushurl = https://example.com/push\n\turl = https://example.com/fetch\n",
        );
        assert_eq!(
            config.origin,
            Origin::Remote(RemoteUrl("https://example.com/fetch".to_owned()))
        );
    }

    #[test]
    fn other_remotes_do_not_count_as_origin() {
        let config = loaded("[remote \"upstream\"]\n\turl = https://example.com/up\n");
        assert_eq!(config.origin, Origin::Missing);
    }

    #[test]
    fn empty_origin_url_is_missing() {
        let config = loaded("[remote \"origin\"]\n\turl =\n");
        assert_eq!(config.origin, Origin::Missing);
    }

    #[test]
    fn origin_is_rewritten_with_the_longest_instead_of_prefix() {
        let config = loaded(
            "[url \"https://short.example/\"]\n\tinsteadOf = gh:\n[url \"https://long.example/org/\"]\n\tinsteadOf = gh:org/\n[remote \"origin\"]\n\turl = gh:org/repo\n",
        );
        assert_eq!(
            config.origin,
            Origin::Remote(RemoteUrl("https://long.example/org/repo".to_owned()))
        );
    }

    #[test]
    fn instead_of_rules_for_the_same_base_merge_with_the_last_value_winning() {
        let config = loaded(
            "[url \"https://example.com/\"]\n\tinsteadOf = old:\n[url \"https://example.com/\"]\n\tinsteadOf = new:\n[remote \"origin\"]\n\turl = new:repo\n",
        );
        assert_eq!(
            config.origin,
            Origin::Remote(RemoteUrl("https://example.com/repo".to_owned()))
        );
    }

    #[test]
    fn origin_without_a_matching_rule_is_unchanged() {
        let config = loaded(
            "[url \"https://example.com/\"]\n\tinsteadOf = ex:\n[remote \"origin\"]\n\turl = git@host:repo\n",
        );
        assert_eq!(
            config.origin,
            Origin::Remote(RemoteUrl("git@host:repo".to_owned()))
        );
    }

    #[test]
    fn malformed_config_is_unreadable() {
        assert!(matches!(
            read("[zoekt\n\tname = x\n"),
            Ok(RepoConfig::Unreadable(_))
        ));
    }

    #[test]
    fn config_that_cannot_be_read_is_unreadable() {
        let dir = tempfile::tempdir().expect("tempdir");
        gix::init_bare(dir.path()).expect("init bare repository");
        let repo = GitRepo::open(dir.path()).expect("open repository");
        std::fs::remove_file(dir.path().join("config")).expect("remove config");
        std::fs::create_dir(dir.path().join("config")).expect("create config dir");
        assert!(matches!(
            ZoektConfig::read(&repo),
            Ok(RepoConfig::Unreadable(_))
        ));
    }

    #[test]
    fn scp_like_remote_becomes_an_ssh_git_url() {
        let url = RemoteUrl("git@github.com:org/repo.git".to_owned())
            .to_url()
            .expect("the URL parses");
        assert_eq!(url.to_string(), "ssh+git://git@github.com/org/repo.git");
    }

    #[test]
    fn regular_remote_url_parses_unchanged() {
        let url = RemoteUrl("https://example.com/r.git".to_owned())
            .to_url()
            .expect("the URL parses");
        assert_eq!(url.to_string(), "https://example.com/r.git");
    }

    #[test]
    fn unparsable_remote_url_fails() {
        assert!(RemoteUrl("://r".to_owned()).to_url().is_err());
    }

    #[test]
    fn no_traction_is_unranked() {
        assert_eq!(
            Traction(0).rank(Some(
                &RepoName::try_from("github.com/a/b".to_owned()).unwrap()
            )),
            TractionRank::Unranked
        );
        assert_eq!(
            Traction(-5).rank(Some(
                &RepoName::try_from("github.com/a/b".to_owned()).unwrap()
            )),
            TractionRank::Unranked
        );
    }

    #[test]
    fn traction_rank_grows_with_traction() {
        let name = RepoName::try_from("github.com/a/b".to_owned()).unwrap();
        assert_eq!(Traction(1).rank(Some(&name)), TractionRank::Ranked(Rank(0)));
        assert_eq!(
            Traction(100).rank(Some(&name)),
            TractionRank::Ranked(Rank(6444))
        );
        assert_eq!(
            Traction(1000).rank(Some(&name)),
            TractionRank::Ranked(Rank(7108))
        );
    }

    #[test]
    fn an_unnamed_repository_ranks_by_its_traction_alone() {
        assert_eq!(Traction(0).rank(None), TractionRank::Unranked);
        assert_eq!(Traction(100).rank(None), TractionRank::Ranked(Rank(6444)));
    }

    #[test]
    fn googlesource_without_traction_counts_as_a_thousand_stars() {
        let name = RepoName::try_from("chromium.googlesource.com/chromium/src".to_owned()).unwrap();
        assert_eq!(
            Traction(0).rank(Some(&name)),
            TractionRank::Ranked(Rank(7108))
        );
        assert_eq!(
            Traction(100).rank(Some(&name)),
            TractionRank::Ranked(Rank(6444))
        );
    }

    fn configured(text: &str) -> Repository {
        loaded(text)
            .into_repository(RepoSource("/r.git".to_owned()))
            .expect("the repository is named")
    }

    fn named(name: &str) -> RepoName {
        RepoName::try_from(name.to_owned()).expect("a repository name")
    }

    #[test]
    fn the_repository_records_its_source_directory() {
        assert_eq!(
            configured("[zoekt]\n\tname = n\n").source,
            RepoSource("/r.git".to_owned())
        );
    }

    #[test]
    fn a_config_that_names_nothing_has_no_repository() {
        for text in [
            "",
            "[zoekt]\n\trepoid = 5\n[remote \"origin\"]\n\turl = ://bad\n",
            "[zoekt]\n\tname = mine\n\tweb-url = ://x\n\tweb-url-type = github\n",
            "[zoekt]\n\tweb-url = http://[::1\n",
        ] {
            assert!(
                matches!(
                    loaded(text).into_repository(RepoSource::default()),
                    Err(MissingName)
                ),
                "{text}"
            );
        }
    }

    #[test]
    fn config_sets_name_id_tenant_and_raw_options() {
        let repository = configured("[zoekt]\n\tname = acme/repo\n\trepoid = 9\n\ttenantid = 3\n");
        assert_eq!(repository.name, named("acme/repo"));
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
        assert_eq!(repository.name, named("github.com/org/repo"));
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
            named("chromium.googlesource.com/chromium/src")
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
        assert_eq!(repository.name, named("example.com/team/r"));
        assert_eq!(repository.url, RepoUrl::default());
        assert_eq!(repository.commit_url_template, CommitUrlTemplate::default());
    }

    #[test]
    fn configured_name_takes_precedence_over_origin() {
        let repository = configured(
            "[zoekt]\n\tname = mine\n[remote \"origin\"]\n\turl = https://github.com/org/repo\n",
        );
        assert_eq!(repository.name, named("mine"));
        assert_eq!(repository.url, RepoUrl::default());
        assert_eq!(repository.commit_url_template, CommitUrlTemplate::default());
    }

    #[test]
    fn typed_web_url_sets_templates_and_name_still_applies() {
        let repository = configured(
            "[zoekt]\n\tname = mine\n\tweb-url = https://git.example.com/r\n\tweb-url-type = gitea\n",
        );
        assert_eq!(repository.name, named("mine"));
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
        // The skipped zoekt.name leaves the URL to name the repository.
        assert_eq!(repository.name, named("host.example/r"));
        assert_eq!(repository.commit_url_template, CommitUrlTemplate::default());
    }

    #[test]
    fn plain_web_url_names_a_repository_with_no_name_or_origin() {
        let repository = configured("[zoekt]\n\tweb-url = https://mirror.example/team/r\n");
        assert_eq!(repository.name, named("mirror.example/team/r"));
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
}
