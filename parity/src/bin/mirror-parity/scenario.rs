//! Scenario files: per mirror, the mock host's routes and the arguments both
//! implementations run with.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// A mirror command, named as its Go binary and Rust subcommand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mirror {
    Github,
    Gitlab,
    Gitea,
    Gerrit,
    BitbucketServer,
    Gitiles,
}

impl Mirror {
    pub fn go_binary(self) -> &'static str {
        match self {
            Mirror::Github => "zoekt-mirror-github",
            Mirror::Gitlab => "zoekt-mirror-gitlab",
            Mirror::Gitea => "zoekt-mirror-gitea",
            Mirror::Gerrit => "zoekt-mirror-gerrit",
            Mirror::BitbucketServer => "zoekt-mirror-bitbucket-server",
            Mirror::Gitiles => "zoekt-mirror-gitiles",
        }
    }

    pub fn subcommand(self) -> &'static str {
        match self {
            Mirror::Github => "github",
            Mirror::Gitlab => "gitlab",
            Mirror::Gitea => "gitea",
            Mirror::Gerrit => "gerrit",
            Mirror::BitbucketServer => "bitbucket-server",
            Mirror::Gitiles => "gitiles",
        }
    }
}

/// One scenario file as written.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScenarioFile {
    mirror: Mirror,
    /// Files written under {FILES} before any scenario runs.
    #[serde(default)]
    files: BTreeMap<String, String>,
    scenarios: Vec<ScenarioSpec>,
}

/// One scenario as written.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScenarioSpec {
    name: String,
    /// Arguments for both sides, unless one side has its own.
    #[serde(default)]
    args: Vec<String>,
    go_args: Option<Vec<String>>,
    rust_args: Option<Vec<String>>,
    #[serde(default)]
    existing: Vec<ExistingRepo>,
    #[serde(default)]
    routes: BTreeMap<String, RouteSpec>,
    #[serde(default)]
    order: RequestOrder,
    /// Why only the requests are compared.
    known_difference: Option<String>,
}

/// A route's replies: one for every request, or one per request in turn,
/// the last repeating.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum RouteSpec {
    Sequence(Vec<Reply>),
    Single(Reply),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    #[serde(default = "Reply::default_status")]
    pub status: u16,
    /// Replaces the default `Content-Type: application/json`.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub body: Body,
}

impl Reply {
    fn default_status() -> u16 {
        200
    }
}

/// A reply body; {BASE} and {HOSTPORT} are filled in when it is sent.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Body {
    /// Sent as written.
    Raw(String),
    /// Serialized JSON.
    Json(serde_json::Value),
    /// Serialized JSON after the `)]}'` line Gerrit and Gitiles send.
    Xssi(serde_json::Value),
}

impl Default for Body {
    fn default() -> Body {
        Body::Raw(String::new())
    }
}

impl Body {
    pub fn text(&self) -> String {
        match self {
            Body::Raw(text) => text.clone(),
            Body::Json(value) => value.to_string(),
            Body::Xssi(value) => format!(")]}}'\n{value}"),
        }
    }
}

/// A repository in the destination before the mirror runs.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExistingRepo {
    /// Relative to the destination; it and the config values may use {PORT}.
    pub path: String,
    #[serde(default)]
    pub from: RepoContents,
    #[serde(default)]
    pub config: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RepoContents {
    /// `git init --bare`.
    #[default]
    Empty,
    /// A bare clone of the fixture repository.
    Fixture,
}

/// Whether request order is compared; Go walks maps in random order for
/// some hosts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RequestOrder {
    #[default]
    Ordered,
    Unordered,
}

/// What must match between the two sides.
#[derive(Debug, Clone)]
pub enum Expectation {
    Identical,
    /// Only the requests are compared, for the reason given.
    RequestsOnly(String),
}

/// The replies a route gives, in turn.
#[derive(Debug, Clone)]
pub struct Route {
    replies: Vec<Reply>,
    served: usize,
}

impl Route {
    /// The reply to the next request; the last one repeats.
    pub fn next_reply(&mut self) -> &Reply {
        let index = self.served.min(self.replies.len().saturating_sub(1));
        self.served += 1;
        &self.replies[index]
    }
}

#[derive(Debug, Clone)]
pub struct Scenario {
    pub name: String,
    pub mirror: Mirror,
    pub go_args: Vec<String>,
    pub rust_args: Vec<String>,
    pub existing: Vec<ExistingRepo>,
    pub routes: BTreeMap<String, Route>,
    pub order: RequestOrder,
    pub expectation: Expectation,
}

#[derive(Debug, Default)]
pub struct Suite {
    pub scenarios: Vec<Scenario>,
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ScenarioError {
    #[error("read {}: {source}", path.display())]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("parse {}: {source}", path.display())]
    Parse {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("{}: route {key:?} has no replies", path.display())]
    EmptyRoute { path: PathBuf, key: String },
    #[error("scenario {0:?} is defined twice")]
    Duplicate(String),
}

impl Suite {
    /// Every *.json file of the directory, in name order.
    pub fn load(dir: &Path) -> Result<Suite, ScenarioError> {
        let read_error = |source| ScenarioError::Read {
            path: dir.to_path_buf(),
            source,
        };
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
            .map_err(read_error)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<_, _>>()
            .map_err(read_error)?;
        paths.retain(|path| path.extension().is_some_and(|ext| ext == "json"));
        paths.sort();
        let mut suite = Suite::default();
        for path in paths {
            let text = std::fs::read(&path).map_err(|source| ScenarioError::Read {
                path: path.clone(),
                source,
            })?;
            let file: ScenarioFile =
                serde_json::from_slice(&text).map_err(|source| ScenarioError::Parse {
                    path: path.clone(),
                    source,
                })?;
            suite.files.extend(file.files);
            for spec in file.scenarios {
                if suite.scenarios.iter().any(|known| known.name == spec.name) {
                    return Err(ScenarioError::Duplicate(spec.name));
                }
                suite
                    .scenarios
                    .push(Scenario::new(file.mirror, spec, &path)?);
            }
        }
        Ok(suite)
    }
}

impl Scenario {
    fn new(mirror: Mirror, spec: ScenarioSpec, path: &Path) -> Result<Scenario, ScenarioError> {
        let mut routes = BTreeMap::new();
        for (key, route) in spec.routes {
            let replies = match route {
                RouteSpec::Single(reply) => vec![reply],
                RouteSpec::Sequence(replies) => replies,
            };
            if replies.is_empty() {
                return Err(ScenarioError::EmptyRoute {
                    path: path.to_path_buf(),
                    key,
                });
            }
            routes.insert(key, Route { replies, served: 0 });
        }
        Ok(Scenario {
            name: spec.name,
            mirror,
            go_args: spec.go_args.unwrap_or_else(|| spec.args.clone()),
            rust_args: spec.rust_args.unwrap_or(spec.args),
            existing: spec.existing,
            routes,
            order: spec.order,
            expectation: match spec.known_difference {
                Some(reason) => Expectation::RequestsOnly(reason),
                None => Expectation::Identical,
            },
        })
    }
}
