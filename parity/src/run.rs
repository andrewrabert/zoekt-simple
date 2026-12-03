//! Runs both sides on the same fixtures and compares what they produced.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::fixtures::{FixtureSet, RealRepo};
use crate::git::GitError;
use crate::normalize;
use crate::probes::{self, Request};
use crate::server::{Exchange, RunningServer, ServerError};
use crate::shard::{self, ShardError};

const CONFIG: &str = r#"fetch_interval: 24h
mirror_interval: 24h
indexes:
  default:
    include:
      - repo: "branches$"
        refs: "^(main|dev|v1\\.0)$"
      - repo: ".*"
"#;

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("prepare {}", .0.display())]
    Prepare(PathBuf, #[source] std::io::Error),
    #[error("build fixtures")]
    Fixtures(#[from] GitError),
    #[error("zoekt-merge-index exited with {0}")]
    Merge(std::process::ExitStatus),
    #[error("after-merge command exited with {0}")]
    AfterMerge(std::process::ExitStatus),
    #[error("{side} server")]
    Server {
        side: &'static str,
        source: ServerError,
    },
    #[error("{side} shard")]
    Shard {
        side: &'static str,
        source: ShardError,
    },
}

/// One server build under comparison.
#[derive(Debug)]
pub struct Side {
    label: &'static str,
    command: Vec<String>,
}

impl Side {
    pub fn new(label: &'static str, command: &str) -> Side {
        Side {
            label,
            command: command.split_whitespace().map(str::to_owned).collect(),
        }
    }
}

#[derive(Debug)]
pub struct Plan {
    pub left: Side,
    pub right: Side,
    pub out: PathBuf,
    pub real: Vec<RealRepo>,
    pub index_timeout: std::time::Duration,
    pub layout: ShardLayout,
    /// How many times the reference (left) server answers the probes: it
    /// indexes once, then restarts on that index for each further run. Probes
    /// whose responses differ between these runs are unstable in the
    /// reference itself; their left/right differences are reported apart
    /// from the failures.
    pub reference_runs: usize,
}

/// How the indexed shards are laid out when probed.
#[derive(Debug, Clone)]
pub enum ShardLayout {
    /// One shard per repository, as the server writes them.
    Simple,
    /// The example.com shards merged into a compound shard by this
    /// zoekt-merge-index binary.
    Compound { tool: PathBuf, after: AfterMerge },
}

/// What runs on the index directory after a merge.
#[derive(Debug, Clone)]
pub enum AfterMerge {
    Nothing,
    Run(PathBuf),
}

/// The repositories whose shards a compound layout merges.
const COMPOUND_PREFIX: &str = "example.com%2F";

/// How long a server gets to reload its shards after a merge.
const RELOAD_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

pub enum Outcome {
    Identical(Report),
    Different(Report),
}

/// What one side produced: shard parts by file name, and normalized responses by probe name.
struct Capture {
    shards: BTreeMap<String, Vec<shard::Part>>,
    responses: BTreeMap<String, Exchange>,
}

impl Plan {
    pub fn execute(&self) -> Result<Outcome, RunError> {
        recreate(&self.out)?;
        eprintln!("parity: building fixtures");
        let fixtures = FixtureSet::create(&self.out.join("fixtures"), &self.real)?;
        let left = self
            .left
            .capture(&fixtures, &self.out, &self.layout, self.index_timeout)?;
        let mut unstable = BTreeSet::new();
        for run in 2..=self.reference_runs {
            let again = self
                .left
                .reprobe(&fixtures, &self.out, self.index_timeout, run)?;
            unstable.extend(
                left.responses
                    .iter()
                    .filter(|(name, exchange)| again.get(*name) != Some(*exchange))
                    .map(|(name, _)| name.clone()),
            );
        }
        let right = self
            .right
            .capture(&fixtures, &self.out, &self.layout, self.index_timeout)?;
        let diff_dir = self.out.join("diff");
        recreate(&diff_dir)?;
        eprintln!("parity: comparing");
        let report = Report::compare(&left, &right, &diff_dir, &unstable)?;
        Ok(match report.mismatches.is_empty() {
            true => Outcome::Identical(report),
            false => Outcome::Different(report),
        })
    }
}

impl Side {
    fn capture(
        &self,
        fixtures: &FixtureSet,
        out: &Path,
        layout: &ShardLayout,
        index_timeout: std::time::Duration,
    ) -> Result<Capture, RunError> {
        let root = out.join(self.label);
        let absolute_root = std::path::absolute(&root).unwrap_or_else(|_| root.clone());
        let data = root.join("data");
        recreate(&data)?;
        copy_tree(fixtures.repos(), &data.join("repos"))?;
        let config = root.join("config.yaml");
        let text = format!("data_dir: {}\n{CONFIG}", data.display());
        std::fs::write(&config, text).map_err(|e| RunError::Prepare(config.clone(), e))?;

        let server_error = |source| RunError::Server {
            side: self.label,
            source,
        };
        eprintln!(
            "parity: {}: starting {}",
            self.label,
            self.command.join(" ")
        );
        let mut server = RunningServer::start(
            &self.command,
            &config,
            fixtures.git_config(),
            &root.join("server.log"),
        )
        .map_err(server_error)?;
        let index_dir = data.join("index").join("default");
        server
            .wait_indexed(&index_dir, fixtures.names(), index_timeout)
            .map_err(server_error)?;

        eprintln!(
            "parity: {}: indexed {} repos, sending probes",
            self.label,
            fixtures.names().len()
        );
        if let ShardLayout::Compound { tool, after } = layout {
            merge_shards(tool, &index_dir)?;
            if let AfterMerge::Run(command) = after {
                let status = Command::new(command)
                    .arg(&index_dir)
                    .status()
                    .map_err(|e| RunError::Prepare(command.clone(), e))?;
                if !status.success() {
                    return Err(RunError::AfterMerge(status));
                }
            }
            std::thread::sleep(RELOAD_WAIT);
        }
        let responses = self.send_probes(&server, &root.join("responses"), &absolute_root)?;
        drop(server);

        let mut shards = BTreeMap::new();
        let entries =
            std::fs::read_dir(&index_dir).map_err(|e| RunError::Prepare(index_dir.clone(), e))?;
        for entry in entries {
            let entry = entry.map_err(|e| RunError::Prepare(index_dir.clone(), e))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            // A compound shard records when and by which process it was
            // merged; the same merge tool wrote it on both sides.
            let parts = match name.ends_with(".zoekt") && !name.starts_with("compound-") {
                true => shard::parts(&entry.path(), &absolute_root).map_err(|source| {
                    RunError::Shard {
                        side: self.label,
                        source,
                    }
                })?,
                false => Vec::new(),
            };
            shards.insert(name, parts);
        }
        Ok(Capture { shards, responses })
    }

    /// Restarts this side's server on the index its capture left behind and
    /// answers the probes again, into `responses-<run>`.
    fn reprobe(
        &self,
        fixtures: &FixtureSet,
        out: &Path,
        index_timeout: std::time::Duration,
        run: usize,
    ) -> Result<BTreeMap<String, Exchange>, RunError> {
        let root = out.join(self.label);
        let absolute_root = std::path::absolute(&root).unwrap_or_else(|_| root.clone());
        let server_error = |source| RunError::Server {
            side: self.label,
            source,
        };
        eprintln!("parity: {}: run {run}: restarting", self.label);
        let mut server = RunningServer::start(
            &self.command,
            &root.join("config.yaml"),
            fixtures.git_config(),
            &root.join(format!("server-{run}.log")),
        )
        .map_err(server_error)?;
        server
            .wait_indexed(
                &root.join("data").join("index").join("default"),
                fixtures.names(),
                index_timeout,
            )
            .map_err(server_error)?;
        self.send_probes(
            &server,
            &root.join(format!("responses-{run}")),
            &absolute_root,
        )
    }

    /// Sends every probe, writing each normalized response to `dir`.
    fn send_probes(
        &self,
        server: &RunningServer,
        dir: &Path,
        absolute_root: &Path,
    ) -> Result<BTreeMap<String, Exchange>, RunError> {
        let server_error = |source| RunError::Server {
            side: self.label,
            source,
        };
        recreate(dir)?;
        let mut responses = BTreeMap::new();
        for probe in probes::all() {
            let exchange = match &probe.request {
                Request::Get(path) => server.get(path),
                Request::PostJson { path, body } => {
                    server.post(path, "application/json", "application/json", body)
                }
                Request::Mcp { path, body } => server.post(
                    path,
                    "application/json",
                    "application/json, text/event-stream",
                    body,
                ),
            }
            .map_err(server_error)?;
            let exchange = Exchange {
                body: normalize::probe_body(
                    &probe.name,
                    exchange.status,
                    &exchange.body,
                    absolute_root,
                ),
                ..exchange
            };
            let file = dir.join(&probe.name);
            std::fs::write(&file, render(&exchange)).map_err(|e| RunError::Prepare(file, e))?;
            responses.insert(probe.name, exchange);
        }
        Ok(responses)
    }
}

/// Merges the shards of the COMPOUND_PREFIX repositories into one compound
/// shard, in name order; the tool removes the simple shards.
fn merge_shards(tool: &Path, index_dir: &Path) -> Result<(), RunError> {
    let prepare = |e| RunError::Prepare(index_dir.to_path_buf(), e);
    let mut shards: Vec<PathBuf> = std::fs::read_dir(index_dir)
        .map_err(prepare)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(COMPOUND_PREFIX) && name.ends_with(".zoekt"))
        })
        .collect();
    shards.sort();
    let status = Command::new(tool)
        .arg("merge")
        .args(&shards)
        .status()
        .map_err(prepare)?;
    if !status.success() {
        return Err(RunError::Merge(status));
    }
    Ok(())
}

/// Every difference between the two captures.
pub struct Report {
    compared: usize,
    mismatches: Vec<String>,
    /// Differences in responses that also differ between two runs of the
    /// reference.
    unstable: Vec<String>,
}

impl Report {
    fn compare(
        left: &Capture,
        right: &Capture,
        diff_dir: &Path,
        unstable: &BTreeSet<String>,
    ) -> Result<Report, RunError> {
        let mut report = Report {
            compared: 0,
            mismatches: Vec::new(),
            unstable: Vec::new(),
        };

        for name in left
            .shards
            .keys()
            .chain(right.shards.keys())
            .collect::<BTreeSet<_>>()
        {
            report.compared += 1;
            match (left.shards.get(name), right.shards.get(name)) {
                (Some(l), Some(r)) => report.compare_shard(name, l, r),
                (Some(_), None) => report
                    .mismatches
                    .push(format!("index file {name}: only left wrote it")),
                (None, _) => report
                    .mismatches
                    .push(format!("index file {name}: only right wrote it")),
            }
        }

        for (name, l) in &left.responses {
            report.compared += 1;
            let Some(r) = right.responses.get(name) else {
                continue;
            };
            if l == r {
                continue;
            }
            let mut what = Vec::new();
            if l.status != r.status {
                what.push(format!("status {} vs {}", l.status, r.status));
            }
            if l.content_type != r.content_type {
                what.push(format!(
                    "content-type {:?} vs {:?}",
                    l.content_type, r.content_type
                ));
            }
            if l.body != r.body {
                what.push(format!(
                    "body differs from byte {}",
                    first_difference(&l.body, &r.body)
                ));
            }
            let line = format!("response {name}: {}", what.join(", "));
            match unstable.contains(name) {
                true => report.unstable.push(line),
                false => report.mismatches.push(line),
            }
            for (side, exchange) in [("left", l), ("right", r)] {
                let file = diff_dir.join(format!("{name}.{side}"));
                std::fs::write(&file, render(exchange)).map_err(|e| RunError::Prepare(file, e))?;
            }
        }
        Ok(report)
    }

    fn compare_shard(&mut self, name: &str, left: &[shard::Part], right: &[shard::Part]) {
        let right: BTreeMap<&str, &shard::Part> =
            right.iter().map(|p| (p.name.as_str(), p)).collect();
        let left_names: Vec<&str> = left.iter().map(|p| p.name.as_str()).collect();
        let right_names: Vec<&str> = right.keys().copied().collect();
        let mut sorted_left = left_names.clone();
        sorted_left.sort_unstable();
        if sorted_left != right_names {
            self.mismatches.push(format!(
                "shard {name}: sections {left_names:?} vs {right_names:?}"
            ));
        }
        for part in left {
            if let Some(other) = right.get(part.name.as_str())
                && other.bytes != part.bytes
            {
                self.mismatches.push(format!(
                    "shard {name} {}: {} vs {} bytes, first difference at byte {}",
                    part.name,
                    part.bytes.len(),
                    other.bytes.len(),
                    first_difference(&part.bytes, &other.bytes),
                ));
            }
        }
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for mismatch in &self.mismatches {
            writeln!(f, "{mismatch}")?;
        }
        for difference in &self.unstable {
            writeln!(f, "unstable in the reference too: {difference}")?;
        }
        writeln!(
            f,
            "{} of {} comparisons differ, {} more only where the reference differs from itself",
            self.mismatches.len(),
            self.compared,
            self.unstable.len()
        )
    }
}

fn first_difference(left: &[u8], right: &[u8]) -> usize {
    left.iter()
        .zip(right)
        .position(|(l, r)| l != r)
        .unwrap_or(left.len().min(right.len()))
}

fn render(exchange: &Exchange) -> Vec<u8> {
    let mut out = format!(
        "status: {}\ncontent-type: {}\n\n",
        exchange.status, exchange.content_type
    )
    .into_bytes();
    out.extend_from_slice(&exchange.body);
    out
}

fn recreate(dir: &Path) -> Result<(), RunError> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(RunError::Prepare(dir.to_owned(), err)),
    }
    std::fs::create_dir_all(dir).map_err(|e| RunError::Prepare(dir.to_owned(), e))
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), RunError> {
    let status = Command::new("cp")
        .arg("-a")
        .arg(from)
        .arg(to)
        .status()
        .map_err(|e| RunError::Prepare(to.to_owned(), e))?;
    match status.success() {
        true => Ok(()),
        false => Err(RunError::Prepare(
            to.to_owned(),
            std::io::Error::other(format!("cp -a exited with {status}")),
        )),
    }
}
