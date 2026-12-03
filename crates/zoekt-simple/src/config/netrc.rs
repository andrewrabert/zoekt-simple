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
