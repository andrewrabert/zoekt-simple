//! Go NetrcEntries / WriteNetrc: git needs a .netrc for HTTPS auth, while
//! the mirror subcommands only use the tokens for API calls.

use std::collections::HashSet;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::credential::{CredentialError, CredentialRef, ResolvedCredential};
use super::mirror_entry::{MirrorEntry, MirrorSource};
use crate::secret::Secret;

/// The login written for every entry; git only reads the password.
const NETRC_LOGIN: &str = "x-token-auth";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NetrcEntry {
    machine: String,
    password: Secret,
}

/// The .netrc entries, one per host, in mirror order.
#[derive(Debug, Clone)]
pub struct Netrc {
    entries: Vec<NetrcEntry>,
}

#[derive(Debug, Clone)]
pub enum NetrcFile {
    Needed(Netrc),
    NotNeeded,
}

#[derive(Debug, thiserror::Error)]
pub enum NetrcError {
    #[error("invalid mirror URL {url:?}")]
    Url {
        url: String,
        source: zoekt_index::GoUrlError,
    },
    #[error(transparent)]
    Credential(#[from] CredentialError),
}

impl Netrc {
    /// The first token seen for each host wins (GitHub, GitLab and Gitea
    /// mirrors only; GitLab and Gitea need both a URL and a token).
    pub fn from_mirrors(mirrors: &[MirrorEntry]) -> Result<NetrcFile, NetrcError> {
        let hostname = |url: &str| -> Result<String, NetrcError> {
            let parsed = url
                .parse::<zoekt_index::GoUrl>()
                .map_err(|source| NetrcError::Url {
                    url: url.to_owned(),
                    source,
                })?;
            Ok(parsed.hostname().to_owned())
        };
        let mut seen = HashSet::new();
        let mut netrc = Netrc {
            entries: Vec::new(),
        };
        for mirror in mirrors {
            let (host, token) = match mirror.source() {
                MirrorSource::GitHub(github) => {
                    let host = if github.url.is_empty() {
                        "github.com".to_owned()
                    } else {
                        hostname(&github.url)?
                    };
                    (host, &github.token)
                }
                MirrorSource::GitLab(gitlab)
                    if !gitlab.url.is_empty() && gitlab.token != CredentialRef::default() =>
                {
                    (hostname(&gitlab.url)?, &gitlab.token)
                }
                MirrorSource::Gitea(gitea)
                    if !gitea.url.is_empty() && gitea.token != CredentialRef::default() =>
                {
                    (hostname(&gitea.url)?, &gitea.token)
                }
                _ => continue,
            };
            if *token == CredentialRef::default() || seen.contains(&host) {
                continue;
            }
            let password = match token.resolve()? {
                ResolvedCredential::Secret(secret) => secret,
                ResolvedCredential::Empty => continue,
            };
            seen.insert(host.clone());
            netrc.entries.push(NetrcEntry {
                machine: host,
                password,
            });
        }
        if netrc.entries.is_empty() {
            Ok(NetrcFile::NotNeeded)
        } else {
            Ok(NetrcFile::Needed(netrc))
        }
    }

    /// Writes "machine H login x-token-auth password P" lines, creating the
    /// file with mode 0600.
    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        let mut text = String::new();
        for entry in &self.entries {
            text.push_str(&format!(
                "machine {} login {NETRC_LOGIN} password {}\n",
                entry.machine,
                entry.password.expose()
            ));
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::config::Config;
    use crate::config::yaml::ConfigYaml;

    fn entries(yaml: &str) -> Vec<MirrorEntry> {
        let parsed: ConfigYaml = serde_norway::from_str(yaml).expect("parses");
        Config::try_from(parsed).expect("converts").mirrors
    }

    fn machines(yaml: &str) -> Vec<(String, String)> {
        match Netrc::from_mirrors(&entries(yaml)).expect("builds") {
            NetrcFile::Needed(netrc) => netrc
                .entries
                .into_iter()
                .map(|entry| (entry.machine, entry.password.expose().to_owned()))
                .collect(),
            NetrcFile::NotNeeded => Vec::new(),
        }
    }

    fn pair(machine: &str, password: &str) -> (String, String) {
        (machine.to_owned(), password.to_owned())
    }

    #[test]
    fn github_without_url_authenticates_github_com() {
        assert_eq!(
            machines("mirrors:\n  - github: {org: acme, token: t1}\n"),
            [pair("github.com", "t1")]
        );
    }

    #[test]
    fn enterprise_github_uses_the_url_hostname_without_port() {
        assert_eq!(
            machines(
                "mirrors:\n  - github: {url: \"https://ghe.example.com:8443/x\", token: t1}\n"
            ),
            [pair("ghe.example.com", "t1")]
        );
    }

    #[test]
    fn gitlab_and_gitea_need_url_and_token() {
        assert_eq!(
            machines(
                "mirrors:\n  - gitlab: {url: \"https://gitlab.example.com\", token: g}\n  - gitea: {url: \"https://gitea.example.com\", token: e}\n  - gitlab: {token: no-url}\n  - gitea: {url: \"https://other.example.com\"}\n"
            ),
            [
                pair("gitlab.example.com", "g"),
                pair("gitea.example.com", "e")
            ]
        );
    }

    #[test]
    fn first_token_for_a_host_wins() {
        assert_eq!(
            machines(
                "mirrors:\n  - github: {org: a, token: first}\n  - github: {org: b, token: second}\n  - gitlab: {url: \"https://github.com\", token: third}\n"
            ),
            [pair("github.com", "first")]
        );
    }

    #[test]
    fn mirrors_without_tokens_need_no_netrc() {
        assert!(matches!(
            Netrc::from_mirrors(&entries(
                "mirrors:\n  - github: {org: a}\n  - gerrit: {url: \"https://r.example.com\", credentials: c}\n  - bitbucket_server: {url: \"https://b.example.com\", credentials: c}\n  - gitiles: {url: \"https://g.example.com\"}\n  - git: {urls: [\"https://h.example.com/x.git\"]}\n"
            )),
            Ok(NetrcFile::NotNeeded)
        ));
        assert!(matches!(Netrc::from_mirrors(&[]), Ok(NetrcFile::NotNeeded)));
    }

    #[test]
    fn token_resolving_to_empty_does_not_claim_the_host() {
        assert_eq!(
            machines(
                "mirrors:\n  - github: {org: a, token: \"${ZOEKT_SIMPLE_TEST_VARIABLE_THAT_IS_NEVER_SET}\"}\n  - github: {org: b, token: real}\n"
            ),
            [pair("github.com", "real")]
        );
    }

    #[test]
    fn file_token_is_read_from_disk() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("token");
        std::fs::write(&path, "from-file\n").expect("write");
        assert_eq!(
            machines(&format!(
                "mirrors:\n  - github: {{org: a, token: \"file://{}\"}}\n",
                path.display()
            )),
            [pair("github.com", "from-file")]
        );
    }

    #[test]
    fn unreadable_token_file_is_a_credential_error() {
        let result = Netrc::from_mirrors(&entries(
            "mirrors:\n  - github: {org: a, token: \"file:///nonexistent/zoekt-simple/token\"}\n",
        ));
        assert!(
            matches!(
                result,
                Err(NetrcError::Credential(CredentialError::Read { .. }))
            ),
            "{result:?}"
        );
    }

    #[test]
    fn unparseable_mirror_url_is_a_url_error() {
        let result = Netrc::from_mirrors(&entries(
            "mirrors:\n  - gitlab: {url: \"://missing-scheme\", token: t}\n",
        ));
        match result {
            Err(NetrcError::Url { url, .. }) => assert_eq!(url, "://missing-scheme"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn writes_one_line_per_host_with_owner_only_permissions() {
        let NetrcFile::Needed(netrc) = Netrc::from_mirrors(&entries(
            "mirrors:\n  - github: {org: a, token: t1}\n  - gitea: {url: \"https://gitea.example.com\", token: t2}\n",
        ))
        .expect("builds") else {
            panic!("expected a netrc");
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(".netrc");
        std::fs::write(
            &path,
            "stale content that is longer than the new file\n".repeat(10),
        )
        .expect("write");
        netrc.write(&path).expect("writes");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "machine github.com login x-token-auth password t1\nmachine gitea.example.com login x-token-auth password t2\n"
        );
        let fresh = dir.path().join("fresh.netrc");
        netrc.write(&fresh).expect("writes");
        let mode = std::fs::metadata(&fresh)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn writing_into_a_missing_directory_fails() {
        let NetrcFile::Needed(netrc) =
            Netrc::from_mirrors(&entries("mirrors:\n  - github: {org: a, token: t}\n"))
                .expect("builds")
        else {
            panic!("expected a netrc");
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let error = netrc
            .write(&dir.path().join("missing").join(".netrc"))
            .expect_err("no directory");
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    }
}
