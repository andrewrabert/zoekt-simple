//! Benchmarks the Go and Rust servers on real repositories: each indexes
//! them from scratch (wall time, CPU time, peak memory), then each is
//! restarted on its finished index for search latency, throughput and
//! memory. One server runs at a time.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use clap::Parser;

/// Queries timed against the finished index: literal, regex, phrase,
/// filtered and empty searches.
const QUERIES: [&str; 11] = [
    "func",
    "mutex_lock",
    "spin_lock_irq.*flags",
    "lang:rust struct",
    "file:Makefile obj-y",
    "sym:schedule",
    "case:yes EXPORT_SYMBOL_GPL",
    "r:zoekt NewSearcher",
    "static inline -file:\\.h$",
    "\"struct device\"",
    "zzzzqqq_nomatch",
];

/// The query the concurrent clients send.
const THROUGHPUT_QUERY: &str = "mutex_lock";
const CLIENTS: usize = 16;
const REQUESTS_PER_CLIENT: usize = 10;
const WARMUP_RUNS: usize = 3;
/// How long a restarted server gets to settle before it is measured.
const SETTLE: Duration = Duration::from_secs(15);
/// Linux reports CPU times in clock ticks of 1/100 s (USER_HZ).
const TICKS_PER_SECOND: f64 = 100.0;

#[derive(Debug, Parser)]
#[command(about = "Benchmark the Go and Rust servers on real repositories")]
struct Args {
    /// Command that starts the Go server.
    #[arg(long, default_value = "build/zoekt-server")]
    go: String,
    /// Command that starts the Rust server.
    #[arg(long, default_value = "target/release/zoekt-simple server")]
    rust: String,
    /// A git repository to index, as NAME=PATH; repeatable.
    #[arg(long, value_name = "NAME=PATH", required = true)]
    real: Vec<RealRepo>,
    /// Directory for repositories, indexes and logs (recreated).
    #[arg(long, default_value = "parity-out/bench")]
    out: PathBuf,
    /// Times each server indexes from scratch.
    #[arg(long, default_value_t = 2)]
    rounds: usize,
    /// Timed runs of each query.
    #[arg(long, default_value_t = 15)]
    runs: usize,
    /// Seconds a server gets to finish indexing.
    #[arg(long, value_name = "SECONDS", default_value_t = 3600)]
    index_timeout: u64,
}

#[derive(Debug, Clone)]
struct RealRepo {
    name: String,
    source: PathBuf,
}

impl std::str::FromStr for RealRepo {
    type Err = String;

    fn from_str(text: &str) -> Result<RealRepo, String> {
        match text.split_once('=') {
            Some((name, source)) if !name.is_empty() && !source.is_empty() => Ok(RealRepo {
                name: name.to_owned(),
                source: PathBuf::from(source),
            }),
            _ => Err(format!("expected NAME=PATH, got {text:?}")),
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum BenchError {
    #[error("{context}: {source}")]
    Io {
        context: String,
        source: std::io::Error,
    },
    #[error("{0} failed: {1}")]
    Command(String, std::process::ExitStatus),
    #[error("{side} did not finish indexing within {timeout:?}")]
    IndexTimeout { side: String, timeout: Duration },
    #[error("{side} search {query:?}: {source}")]
    Search {
        side: String,
        query: String,
        source: ureq::Error,
    },
    #[error("{0}: empty server command")]
    EmptyCommand(String),
}

fn io_error(context: impl std::fmt::Display) -> impl FnOnce(std::io::Error) -> BenchError {
    let context = context.to_string();
    move |source| BenchError::Io { context, source }
}

struct Side {
    label: &'static str,
    command: Vec<String>,
    /// The global git config the server runs with.
    git_config: PathBuf,
}

/// One server indexing from scratch.
struct IndexRun {
    label: String,
    wall: Duration,
    cpu: f64,
    peak_mb: u64,
    after_mb: u64,
}

/// One server searching its finished index.
struct SearchRun {
    label: &'static str,
    loaded: Memory,
    after: Memory,
    requests_per_second: f64,
    /// Median and 90th percentile per query, in query order.
    latencies: Vec<(Duration, Duration)>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Memory {
    rss_mb: u64,
    anon_mb: u64,
    file_mb: u64,
    peak_mb: u64,
}

fn main() -> std::process::ExitCode {
    let args = Args::parse();
    match run(&args) {
        Ok(report) => {
            println!("{report}");
            std::process::ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("bench: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run(args: &Args) -> Result<String, BenchError> {
    let out = std::path::absolute(&args.out).map_err(io_error(args.out.display()))?;
    if out.exists() {
        std::fs::remove_dir_all(&out).map_err(io_error(out.display()))?;
    }
    let repos = out.join("repos");
    let git_config = out.join("gitconfig");
    for repo in &args.real {
        prepare_repo(repo, &repos, &git_config)?;
    }
    let sides = [
        Side {
            label: "go",
            command: args.go.split_whitespace().map(str::to_owned).collect(),
            git_config: git_config.clone(),
        },
        Side {
            label: "rust",
            command: args.rust.split_whitespace().map(str::to_owned).collect(),
            git_config: git_config.clone(),
        },
    ];
    let timeout = Duration::from_secs(args.index_timeout);

    let mut index_runs = Vec::new();
    for round in 1..=args.rounds.max(1) {
        for side in &sides {
            let dir = out.join(format!("{}{round}", side.label));
            index_runs.push(index_from_scratch(
                side,
                &dir,
                &repos,
                args.real.len(),
                timeout,
                round,
            )?);
        }
    }
    let mut search_runs = Vec::new();
    for side in &sides {
        let dir = out.join(format!("{}{}", side.label, args.rounds.max(1)));
        search_runs.push(search(side, &dir, args.real.len(), args.runs)?);
    }
    Ok(render(&index_runs, &search_runs))
}

/// A bare clone whose origin URL names the repository, and a rule in the
/// servers' global git config that sends its fetches to the local source,
/// so indexing never waits on the network. (The rule is not in the clone:
/// go-git applies a clone's own insteadOf rules when naming it.)
fn prepare_repo(repo: &RealRepo, repos: &Path, git_config: &Path) -> Result<(), BenchError> {
    let bare = repos.join(format!("{}.git", repo.name));
    let url = format!("https://{}.git", repo.name);
    let source = std::path::absolute(&repo.source)
        .map_err(io_error(repo.source.display()))?
        .display()
        .to_string();
    git(&[
        "clone",
        "--quiet",
        "--bare",
        "--no-local",
        &source,
        &bare.display().to_string(),
    ])?;
    let git_dir = bare.display().to_string();
    git(&["--git-dir", &git_dir, "config", "remote.origin.url", &url])?;
    git(&[
        "config",
        "--file",
        &git_config.display().to_string(),
        &format!("url.{source}.insteadOf"),
        &url,
    ])
}

fn git(args: &[&str]) -> Result<(), BenchError> {
    let status = Command::new("git")
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .map_err(io_error("git"))?;
    match status.success() {
        true => Ok(()),
        false => Err(BenchError::Command(
            format!("git {}", args.join(" ")),
            status,
        )),
    }
}

fn index_from_scratch(
    side: &Side,
    dir: &Path,
    repos: &Path,
    expected: usize,
    timeout: Duration,
    round: usize,
) -> Result<IndexRun, BenchError> {
    let data = dir.join("data");
    std::fs::create_dir_all(&data).map_err(io_error(data.display()))?;
    let status = Command::new("cp")
        .arg("-a")
        .arg(repos)
        .arg(data.join("repos"))
        .status()
        .map_err(io_error("cp"))?;
    if !status.success() {
        return Err(BenchError::Command("cp -a".to_owned(), status));
    }
    let config = dir.join("config.yaml");
    let text = format!(
        "data_dir: {}\nfetch_interval: 24h\nmirror_interval: 24h\nindexes:\n  default:\n    include:\n      - repo: \".*\"\n",
        data.display()
    );
    std::fs::write(&config, text).map_err(io_error(config.display()))?;

    eprintln!("bench: {} round {round}: indexing", side.label);
    let start = Instant::now();
    let mut server = Server::start(side, &config, &dir.join("index.log"))?;
    let wall = server.wait_indexed(
        &data.join("index").join("default"),
        expected,
        timeout,
        start,
    )?;
    let memory = server.memory();
    let cpu = server.cpu_seconds();
    server.stop();
    eprintln!(
        "bench: {} round {round}: {:.1}s",
        side.label,
        wall.as_secs_f64()
    );
    Ok(IndexRun {
        label: format!("{} {round}", side.label),
        wall,
        cpu,
        peak_mb: memory.peak_mb,
        after_mb: memory.rss_mb,
    })
}

fn search(side: &Side, dir: &Path, expected: usize, runs: usize) -> Result<SearchRun, BenchError> {
    eprintln!("bench: {}: searching", side.label);
    let mut server = Server::start(side, &dir.join("config.yaml"), &dir.join("search.log"))?;
    server.wait_listed(expected, Duration::from_secs(300))?;
    std::thread::sleep(SETTLE);
    let loaded = server.memory();
    let mut latencies = Vec::new();
    for query in QUERIES {
        for _ in 0..WARMUP_RUNS {
            server.search(query)?;
        }
        let mut times = Vec::with_capacity(runs);
        for _ in 0..runs.max(1) {
            let start = Instant::now();
            server.search(query)?;
            times.push(start.elapsed());
        }
        times.sort();
        latencies.push((times[times.len() / 2], times[times.len() * 9 / 10]));
    }
    let start = Instant::now();
    std::thread::scope(|scope| {
        let clients: Vec<_> = (0..CLIENTS)
            .map(|_| {
                scope.spawn(|| {
                    (0..REQUESTS_PER_CLIENT).try_for_each(|_| server.search(THROUGHPUT_QUERY))
                })
            })
            .collect();
        clients
            .into_iter()
            .try_for_each(|client| client.join().unwrap_or(Ok(())))
    })?;
    let requests_per_second =
        (CLIENTS * REQUESTS_PER_CLIENT) as f64 / start.elapsed().as_secs_f64();
    let after = server.memory();
    server.stop();
    Ok(SearchRun {
        label: side.label,
        loaded,
        after,
        requests_per_second,
        latencies,
    })
}

struct Server {
    label: String,
    child: Child,
    base: String,
    agent: ureq::Agent,
}

impl Server {
    fn start(side: &Side, config: &Path, log: &Path) -> Result<Server, BenchError> {
        let (program, args) = side
            .command
            .split_first()
            .ok_or_else(|| BenchError::EmptyCommand(side.label.to_owned()))?;
        let listen = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(io_error("bind"))?;
            listener.local_addr().map_err(io_error("bind"))?.to_string()
        };
        let log_file = std::fs::File::create(log).map_err(io_error(log.display()))?;
        let err_file = log_file.try_clone().map_err(io_error(log.display()))?;
        let child = Command::new(program)
            .args(args)
            .arg("--config")
            .arg(config)
            .arg("--listen")
            .arg(&listen)
            .env_remove("ZOEKT_CONFIG")
            .env_remove("ZOEKT_LISTEN")
            .env("GIT_CONFIG_GLOBAL", &side.git_config)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .stdout(log_file)
            .stderr(err_file)
            .spawn()
            .map_err(io_error(program))?;
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(120)))
            .build()
            .into();
        Ok(Server {
            label: side.label.to_owned(),
            child,
            base: format!("http://{listen}"),
            agent,
        })
    }

    /// The number of repositories /api/list reports, 0 while the server
    /// is not answering.
    fn listed(&self) -> usize {
        #[derive(serde::Deserialize)]
        struct ListReply {
            #[serde(rename = "List")]
            list: RepoList,
        }
        #[derive(serde::Deserialize)]
        struct RepoList {
            #[serde(rename = "Repos")]
            repos: Option<Vec<serde_json::Value>>,
        }
        self.agent
            .post(format!("{}/api/list", self.base))
            .header("Content-Type", "application/json")
            .send(r#"{"Q":""}"#)
            .ok()
            .and_then(|mut response| {
                response
                    .body_mut()
                    .read_to_string()
                    .ok()
                    .and_then(|body| serde_json::from_str::<ListReply>(&body).ok())
            })
            .and_then(|reply| reply.list.repos)
            .map_or(0, |repos| repos.len())
    }

    fn wait_listed(&self, expected: usize, timeout: Duration) -> Result<(), BenchError> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.listed() == expected {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        Err(BenchError::IndexTimeout {
            side: self.label.clone(),
            timeout,
        })
    }

    /// Time from `start` until every repository is listed and the index
    /// directory has held still, with no temporary files, for five seconds.
    fn wait_indexed(
        &self,
        index_dir: &Path,
        expected: usize,
        timeout: Duration,
        start: Instant,
    ) -> Result<Duration, BenchError> {
        const QUIET: Duration = Duration::from_secs(5);
        let mut last = BTreeSet::new();
        let mut quiet_since = start;
        while start.elapsed() < timeout {
            std::thread::sleep(Duration::from_millis(500));
            let listing: BTreeSet<(String, u64)> = std::fs::read_dir(index_dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| {
                    let size = entry.metadata().map_or(0, |meta| meta.len());
                    (entry.file_name().to_string_lossy().into_owned(), size)
                })
                .collect();
            let settled = !listing.is_empty()
                && listing.iter().all(|(name, _)| !name.ends_with(".tmp"))
                && listing == last
                && self.listed() == expected;
            if !settled {
                quiet_since = Instant::now();
            } else if quiet_since.elapsed() >= QUIET {
                return Ok(quiet_since.duration_since(start));
            }
            last = listing;
        }
        Err(BenchError::IndexTimeout {
            side: self.label.clone(),
            timeout,
        })
    }

    fn search(&self, query: &str) -> Result<(), BenchError> {
        #[derive(serde::Serialize)]
        struct SearchRequest<'a> {
            #[serde(rename = "Q")]
            q: &'a str,
        }
        let body = serde_json::to_string(&SearchRequest { q: query }).unwrap_or_default();
        let search_error = |source| BenchError::Search {
            side: self.label.clone(),
            query: query.to_owned(),
            source,
        };
        let mut response = self
            .agent
            .post(format!("{}/api/search", self.base))
            .header("Content-Type", "application/json")
            .send(body)
            .map_err(search_error)?;
        response
            .body_mut()
            .with_config()
            .limit(u64::MAX)
            .read_to_vec()
            .map_err(search_error)?;
        Ok(())
    }

    /// The server process's memory from /proc (not its children's).
    fn memory(&self) -> Memory {
        let status = std::fs::read_to_string(format!("/proc/{}/status", self.child.id()))
            .unwrap_or_default();
        let field = |name: &str| {
            status
                .lines()
                .find_map(|line| line.strip_prefix(name))
                .and_then(|rest| {
                    rest.trim()
                        .trim_end_matches(" kB")
                        .trim()
                        .parse::<u64>()
                        .ok()
                })
                .map_or(0, |kb| kb / 1024)
        };
        Memory {
            rss_mb: field("VmRSS:"),
            anon_mb: field("RssAnon:"),
            file_mb: field("RssFile:"),
            peak_mb: field("VmHWM:"),
        }
    }

    /// CPU seconds of the server and the children it has waited for
    /// (ctags, git).
    fn cpu_seconds(&self) -> f64 {
        let stat =
            std::fs::read_to_string(format!("/proc/{}/stat", self.child.id())).unwrap_or_default();
        // Fields after the parenthesized command name: utime, stime,
        // cutime and cstime are the 14th to 17th of the whole line.
        let fields: Vec<&str> = stat
            .rsplit_once(')')
            .map_or("", |(_, rest)| rest)
            .split_whitespace()
            .collect();
        fields.get(11..15).map_or(0.0, |ticks| {
            ticks
                .iter()
                .filter_map(|t| t.parse::<f64>().ok())
                .sum::<f64>()
        }) / TICKS_PER_SECOND
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

fn render(index_runs: &[IndexRun], search_runs: &[SearchRun]) -> String {
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let mut out = String::from(
        "## Indexing from scratch\n\n| run | wall | CPU | peak RSS | RSS after |\n|---|---|---|---|---|\n",
    );
    for run in index_runs {
        let _ = writeln!(
            out,
            "| {} | {:.1} s | {:.0} s | {} MB | {} MB |",
            run.label,
            run.wall.as_secs_f64(),
            run.cpu,
            run.peak_mb,
            run.after_mb
        );
    }
    out.push_str("\n## Restarted on the finished index\n\n| server | RSS loaded | anon loaded | file loaded | RSS after searches | anon after | file after | req/s (16 clients) |\n|---|---|---|---|---|---|---|---|\n");
    for run in search_runs {
        let _ = writeln!(
            out,
            "| {} | {} MB | {} MB | {} MB | {} MB | {} MB | {} MB | {:.1} |",
            run.label,
            run.loaded.rss_mb,
            run.loaded.anon_mb,
            run.loaded.file_mb,
            run.after.rss_mb,
            run.after.anon_mb,
            run.after.file_mb,
            run.requests_per_second
        );
    }
    out.push_str("\n## Search latency, median / p90 (ms)\n\n| query |");
    for run in search_runs {
        let _ = write!(out, " {} |", run.label);
    }
    out.push_str("\n|---|");
    out.push_str(&"---|".repeat(search_runs.len()));
    out.push('\n');
    for (index, query) in QUERIES.iter().enumerate() {
        let _ = write!(out, "| `{query}` |");
        for run in search_runs {
            let (median, p90) = run.latencies[index];
            let _ = write!(out, " {:.1} / {:.1} |", ms(median), ms(p90));
        }
        out.push('\n');
    }
    out
}
