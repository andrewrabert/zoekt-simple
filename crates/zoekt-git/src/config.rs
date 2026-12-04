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
