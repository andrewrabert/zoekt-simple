use std::{collections::BTreeMap, sync::LazyLock};

use bstr::ByteSlice;
use zoekt_index::{GoUrl, GoUrlError, Rank, RepoName, RepoUrl, Repository, TenantId};

use crate::repo::GitRepo;

/// The parts of a repository's local git config that describe it to zoekt:
/// the `[zoekt]` section and the origin remote.
#[derive(Debug, Clone)]
pub(crate) struct ZoektConfig {
    pub(crate) web_url: WebUrlSetting,
    pub(crate) name: ConfiguredName,
    pub(crate) origin: Origin,
    pub(crate) repo_id: zoekt_query::RepoId,
    pub(crate) tenant_id: TenantId,
    pub(crate) traction: Traction,
    pub(crate) raw: BTreeMap<String, String>,
}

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

#[derive(Debug, Clone)]
pub(crate) enum ConfiguredName {
    Named(RepoName),
    Unnamed,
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

        let name = match get("name").as_str() {
            "" => ConfiguredName::Unnamed,
            name => ConfiguredName::Named(RepoName(name.to_owned())),
        };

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
    pub(crate) fn rank(self, name: &RepoName) -> TractionRank {
        let traction = if name.0.contains("googlesource.com/") && self.0 == 0 {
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
        assert!(matches!(config.name, ConfiguredName::Unnamed));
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
        assert!(matches!(config.name, ConfiguredName::Unnamed));
        assert!(config.raw.is_empty());
    }

    #[test]
    fn reads_name_and_plain_web_url() {
        let config = loaded("[zoekt]\n\tname = my/repo\n\tweb-url = https://example.com/r\n");
        assert!(
            matches!(config.name, ConfiguredName::Named(RepoName(ref name)) if name == "my/repo")
        );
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
        assert!(
            matches!(config.name, ConfiguredName::Named(RepoName(ref name)) if name == "second")
        );
    }

    #[test]
    fn zoekt_subsections_are_ignored() {
        let config = loaded("[zoekt \"x\"]\n\tname = sub\n");
        assert!(matches!(config.name, ConfiguredName::Unnamed));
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
            Traction(0).rank(&RepoName("github.com/a/b".to_owned())),
            TractionRank::Unranked
        );
        assert_eq!(
            Traction(-5).rank(&RepoName("github.com/a/b".to_owned())),
            TractionRank::Unranked
        );
    }

    #[test]
    fn traction_rank_grows_with_traction() {
        let name = RepoName("github.com/a/b".to_owned());
        assert_eq!(Traction(1).rank(&name), TractionRank::Ranked(Rank(0)));
        assert_eq!(Traction(100).rank(&name), TractionRank::Ranked(Rank(6444)));
        assert_eq!(Traction(1000).rank(&name), TractionRank::Ranked(Rank(7108)));
    }

    #[test]
    fn googlesource_without_traction_counts_as_a_thousand_stars() {
        let name = RepoName("chromium.googlesource.com/chromium/src".to_owned());
        assert_eq!(Traction(0).rank(&name), TractionRank::Ranked(Rank(7108)));
        assert_eq!(Traction(100).rank(&name), TractionRank::Ranked(Rank(6444)));
    }
}
