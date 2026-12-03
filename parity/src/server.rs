//! Starts a server build on a free port and talks HTTP to it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const READY_TIMEOUT: Duration = Duration::from_secs(30);
const INDEX_TIMEOUT: Duration = Duration::from_secs(600);
const POLL: Duration = Duration::from_secs(1);
/// Consecutive identical index-directory listings that count as "indexing finished".
const QUIET_POLLS: u32 = 5;

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("empty server command")]
    EmptyCommand,
    #[error("reserve a port")]
    Port(#[source] std::io::Error),
    #[error("open log {}", .0.display())]
    Log(PathBuf, #[source] std::io::Error),
    #[error("start {0}")]
    Spawn(String, #[source] std::io::Error),
    #[error("server exited early with {0}; see its log")]
    Exited(std::process::ExitStatus),
    #[error("server not healthy after {READY_TIMEOUT:?}")]
    NotReady,
    #[error("indexing not finished after {INDEX_TIMEOUT:?}; indexed {indexed:?}")]
    NotIndexed { indexed: BTreeSet<String> },
    #[error("indexing settled with repos {indexed:?}, expected {expected:?}")]
    WrongRepos {
        indexed: BTreeSet<String>,
        expected: BTreeSet<String>,
    },
    #[error("read index dir {}", .0.display())]
    IndexDir(PathBuf, #[source] std::io::Error),
    #[error("{method} {path}")]
    Http {
        method: &'static str,
        path: String,
        source: ureq::Error,
    },
}

/// One HTTP exchange as the comparison sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchange {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
}

#[derive(Debug)]
pub struct RunningServer {
    child: Child,
    base: String,
    agent: ureq::Agent,
}

impl RunningServer {
    pub fn start(
        command: &[String],
        config: &Path,
        log: &Path,
    ) -> Result<RunningServer, ServerError> {
        let (program, args) = command.split_first().ok_or(ServerError::EmptyCommand)?;
        let listen = free_address()?;
        let log_file =
            std::fs::File::create(log).map_err(|e| ServerError::Log(log.to_owned(), e))?;
        let err_file = log_file
            .try_clone()
            .map_err(|e| ServerError::Log(log.to_owned(), e))?;
        // One CPU: Go's search workers (GOMAXPROCS) and Rust's
        // (available_parallelism) both follow the affinity mask, so shards are
        // searched one at a time in rank order and equal scores keep a
        // deterministic order on both sides.
        let child = Command::new("taskset")
            .args(["-c", "0"])
            .arg(program)
            .args(args)
            .arg("--config")
            .arg(config)
            .arg("--listen")
            .arg(&listen)
            .env_remove("ZOEKT_CONFIG")
            .env_remove("ZOEKT_LISTEN")
            .env_remove("ZOEKT_URL")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .stdout(log_file)
            .stderr(err_file)
            .spawn()
            .map_err(|e| ServerError::Spawn(command.join(" "), e))?;
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(120)))
            .build()
            .into();
        let mut server = RunningServer {
            child,
            base: format!("http://{listen}"),
            agent,
        };
        server.wait_ready()?;
        Ok(server)
    }

    pub fn get(&self, path: &str) -> Result<Exchange, ServerError> {
        let response = self
            .agent
            .get(format!("{}{path}", self.base))
            .call()
            .map_err(|source| ServerError::Http {
                method: "GET",
                path: path.to_owned(),
                source,
            })?;
        capture(response, "GET", path)
    }

    pub fn post(
        &self,
        path: &str,
        content_type: &str,
        accept: &str,
        body: &str,
    ) -> Result<Exchange, ServerError> {
        let response = self
            .agent
            .post(format!("{}{path}", self.base))
            .header("Content-Type", content_type)
            .header("Accept", accept)
            .send(body)
            .map_err(|source| ServerError::Http {
                method: "POST",
                path: path.to_owned(),
                source,
            })?;
        capture(response, "POST", path)
    }

    /// Waits until every expected repository is listed and the index directory stops changing.
    pub fn wait_indexed(
        &mut self,
        index_dir: &Path,
        expected: &[String],
    ) -> Result<(), ServerError> {
        let expected: BTreeSet<String> = expected.iter().cloned().collect();
        let deadline = Instant::now() + INDEX_TIMEOUT;
        let mut last_listing = Vec::new();
        let mut quiet = 0;
        let mut indexed = BTreeSet::new();
        while Instant::now() < deadline {
            self.check_alive()?;
            indexed = self.listed_repos()?;
            let listing = listing(index_dir)?;
            let settled = listing.iter().all(|(name, _)| !name.ends_with(".tmp"));
            if settled && !listing.is_empty() && listing == last_listing {
                quiet += 1;
                if quiet >= QUIET_POLLS {
                    return match indexed == expected {
                        true => Ok(()),
                        false => Err(ServerError::WrongRepos { indexed, expected }),
                    };
                }
            } else {
                quiet = 0;
            }
            last_listing = listing;
            std::thread::sleep(POLL);
        }
        Err(ServerError::NotIndexed { indexed })
    }

    fn listed_repos(&self) -> Result<BTreeSet<String>, ServerError> {
        let exchange = self.post(
            "/api/list",
            "application/json",
            "application/json",
            r#"{"Q":""}"#,
        )?;
        let reply: serde_json::Value = serde_json::from_slice(&exchange.body).unwrap_or_default();
        let names = reply["List"]["Repos"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| entry["Repository"]["Name"].as_str().map(str::to_owned))
            .collect();
        Ok(names)
    }

    fn wait_ready(&mut self) -> Result<(), ServerError> {
        let deadline = Instant::now() + READY_TIMEOUT;
        while Instant::now() < deadline {
            self.check_alive()?;
            if self
                .get("/healthz")
                .is_ok_and(|exchange| exchange.status == 200)
            {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Err(ServerError::NotReady)
    }

    fn check_alive(&mut self) -> Result<(), ServerError> {
        match self.child.try_wait() {
            Ok(Some(status)) => Err(ServerError::Exited(status)),
            _ => Ok(()),
        }
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn capture(
    mut response: ureq::http::Response<ureq::Body>,
    method: &'static str,
    path: &str,
) -> Result<Exchange, ServerError> {
    let status = response.status().as_u16();
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body = response
        .body_mut()
        .with_config()
        .limit(u64::MAX)
        .read_to_vec()
        .map_err(|source| ServerError::Http {
            method,
            path: path.to_owned(),
            source,
        })?;
    Ok(Exchange {
        status,
        content_type,
        body,
    })
}

fn free_address() -> Result<String, ServerError> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(ServerError::Port)?;
    let address = listener.local_addr().map_err(ServerError::Port)?;
    Ok(address.to_string())
}

fn listing(dir: &Path) -> Result<Vec<(String, u64)>, ServerError> {
    let mut entries = Vec::new();
    let read = match std::fs::read_dir(dir) {
        Ok(read) => read,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(entries),
        Err(err) => return Err(ServerError::IndexDir(dir.to_owned(), err)),
    };
    for entry in read {
        let entry = entry.map_err(|e| ServerError::IndexDir(dir.to_owned(), e))?;
        let size = entry.metadata().map(|m| m.len()).unwrap_or_default();
        entries.push((entry.file_name().to_string_lossy().into_owned(), size));
    }
    entries.sort();
    Ok(entries)
}
