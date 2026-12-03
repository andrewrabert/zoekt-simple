//! Runs every scenario on both sides and compares what each left behind.

use std::ffi::OsStr;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::mock::MockHost;
use crate::scenario::{ExistingRepo, Expectation, RepoContents, RequestOrder, Scenario, Suite};
use crate::snapshot;

/// A mirror run that takes longer is stopped.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);

/// Fixed so the fixture's object IDs are the same on every run.
const FIXTURE_DATE: &str = "2020-01-01T00:00:00Z";

pub struct Plan {
    pub go_bin_dir: PathBuf,
    pub rust: PathBuf,
    pub out: PathBuf,
    pub selection: Selection,
}

pub enum Selection {
    All,
    Matching(String),
}

impl Selection {
    fn includes(&self, name: &str) -> bool {
        match self {
            Selection::All => true,
            Selection::Matching(text) => name.contains(text.as_str()),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("{context}: {source}")]
    Io {
        context: String,
        source: std::io::Error,
    },
    #[error("git {args}: {status}")]
    Git {
        args: String,
        status: std::process::ExitStatus,
    },
    #[error("no scenario name contains {0:?}")]
    NoneSelected(String),
}

fn io_error(context: impl fmt::Display) -> impl FnOnce(std::io::Error) -> RunError {
    let context = context.to_string();
    move |source| RunError::Io { context, source }
}

#[derive(Debug, Clone, Copy)]
enum Side {
    Go,
    Rust,
}

impl Side {
    fn label(self) -> &'static str {
        match self {
            Side::Go => "go",
            Side::Rust => "rust",
        }
    }
}

/// How a mirror run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Exit {
    Code(i32),
    Signal,
    TimedOut,
}

impl From<std::process::ExitStatus> for Exit {
    fn from(status: std::process::ExitStatus) -> Exit {
        match status.code() {
            Some(code) => Exit::Code(code),
            None => Exit::Signal,
        }
    }
}

impl fmt::Display for Exit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Exit::Code(code) => write!(f, "exit {code}"),
            Exit::Signal => f.write_str("killed by a signal"),
            Exit::TimedOut => write!(f, "timed out after {}s", COMMAND_TIMEOUT.as_secs()),
        }
    }
}

/// One side's run of a scenario.
struct Capture {
    requests: Vec<String>,
    stdout: Vec<String>,
    exit: Exit,
    snapshot: Vec<String>,
}

pub enum Verdict {
    Identical,
    Different,
}

enum Outcome {
    Identical,
    KnownDifference(String),
    Different(Vec<String>),
}

pub struct Summary {
    results: Vec<(String, Outcome)>,
}

impl Summary {
    pub fn verdict(&self) -> Verdict {
        match self
            .results
            .iter()
            .any(|(_, outcome)| matches!(outcome, Outcome::Different(_)))
        {
            true => Verdict::Different,
            false => Verdict::Identical,
        }
    }
}

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (mut identical, mut known, mut different) = (0, 0, 0);
        for (name, outcome) in &self.results {
            match outcome {
                Outcome::Identical => identical += 1,
                Outcome::KnownDifference(reason) => {
                    known += 1;
                    writeln!(f, "known difference: {name}: {reason}")?;
                }
                Outcome::Different(differences) => {
                    different += 1;
                    writeln!(f, "DIFFERENT: {name}")?;
                    for difference in differences {
                        writeln!(f, "  {difference}")?;
                    }
                }
            }
        }
        write!(
            f,
            "{} scenarios: {identical} identical, {known} known differences, {different} different",
            self.results.len()
        )
    }
}

impl Plan {
    pub fn execute(&self, suite: &Suite) -> Result<Summary, RunError> {
        let absolute = |path: &Path| std::path::absolute(path).map_err(io_error(path.display()));
        let out = absolute(&self.out)?;
        let go_bin_dir = absolute(&self.go_bin_dir)?;
        let rust = absolute(&self.rust)?;
        let selected: Vec<&Scenario> = suite
            .scenarios
            .iter()
            .filter(|scenario| self.selection.includes(&scenario.name))
            .collect();
        if let (Selection::Matching(text), []) = (&self.selection, selected.as_slice()) {
            return Err(RunError::NoneSelected(text.clone()));
        }

        recreate(&out)?;
        let fixture = create_fixture(&out)?;
        let files = out.join("files");
        std::fs::create_dir_all(&files).map_err(io_error(files.display()))?;
        for (name, content) in &suite.files {
            let path = files.join(name);
            std::fs::write(&path, content).map_err(io_error(path.display()))?;
        }
        let host = MockHost::start(fixture.clone()).map_err(io_error("start the mock host"))?;
        let context = RunContext {
            go_bin_dir,
            rust,
            fixture,
            files,
            host,
        };

        let mut results = Vec::new();
        for scenario in selected {
            let dir = out.join(&scenario.name);
            let go = context.capture(scenario, Side::Go, &dir)?;
            let rust = context.capture(scenario, Side::Rust, &dir)?;
            let outcome = compare(scenario, &go, &rust);
            let label = match outcome {
                Outcome::Identical => "identical",
                Outcome::KnownDifference(_) => "known",
                Outcome::Different(_) => "DIFFERENT",
            };
            eprintln!("{label:<10} {}", scenario.name);
            results.push((scenario.name.clone(), outcome));
        }
        Ok(Summary { results })
    }
}

struct RunContext {
    go_bin_dir: PathBuf,
    rust: PathBuf,
    fixture: PathBuf,
    files: PathBuf,
    host: MockHost,
}

impl RunContext {
    fn capture(&self, scenario: &Scenario, side: Side, dir: &Path) -> Result<Capture, RunError> {
        let side_dir = dir.join(side.label());
        recreate(&side_dir)?;
        let dest = side_dir.join("dest");
        let home = side_dir.join("home");
        for path in [&dest, &home] {
            std::fs::create_dir_all(path).map_err(io_error(path.display()))?;
        }
        let base = self.host.base();
        let fill = |text: &str| {
            text.replace("{DEST}", &dest.display().to_string())
                .replace("{FILES}", &self.files.display().to_string())
                .replace("{BASE}", &base)
                .replace("{PORT}", &self.host.port().to_string())
        };
        for repo in &scenario.existing {
            create_existing(&dest.join(fill(&repo.path)), repo, &self.fixture, &fill)?;
        }

        let (mut command, args) = match side {
            Side::Go => (
                Command::new(self.go_bin_dir.join(scenario.mirror.go_binary())),
                &scenario.go_args,
            ),
            Side::Rust => {
                let mut command = Command::new(&self.rust);
                command.args(["mirror", scenario.mirror.subcommand()]);
                (command, &scenario.rust_args)
            }
        };
        command
            .args(args.iter().map(|arg| fill(arg)))
            .current_dir(&side_dir)
            .env("HOME", &home)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1");

        self.host.begin(scenario.routes.clone());
        let ran = run_command(command, &side_dir.join("stderr.txt"));
        let mut requests = self.host.finish();
        let (exit, stdout) = ran?;
        if scenario.order == RequestOrder::Unordered {
            requests.sort();
        }
        let dest_text = dest.display().to_string();
        let mut stdout: Vec<String> = String::from_utf8_lossy(&stdout)
            .lines()
            .map(|line| line.replace(&dest_text, "<DEST>"))
            .collect();
        stdout.sort();
        let snapshot: Vec<String> = snapshot::take(&dest)
            .map_err(io_error(dest.display()))?
            .lines()
            .map(str::to_owned)
            .collect();

        for (name, lines) in [
            ("requests.txt", &requests),
            ("stdout.txt", &stdout),
            ("snapshot.txt", &snapshot),
        ] {
            let path = side_dir.join(name);
            std::fs::write(&path, lines.join("\n") + "\n").map_err(io_error(path.display()))?;
        }
        let path = side_dir.join("exit.txt");
        std::fs::write(&path, format!("{exit}\n")).map_err(io_error(path.display()))?;

        Ok(Capture {
            requests,
            stdout,
            exit,
            snapshot,
        })
    }
}

fn compare(scenario: &Scenario, go: &Capture, rust: &Capture) -> Outcome {
    let mut differences = Vec::new();
    first_difference("requests", &go.requests, &rust.requests, &mut differences);
    if let Expectation::RequestsOnly(reason) = &scenario.expectation {
        return match differences.as_slice() {
            [] => Outcome::KnownDifference(reason.clone()),
            _ => Outcome::Different(differences),
        };
    }
    first_difference("stdout", &go.stdout, &rust.stdout, &mut differences);
    first_difference(
        "destination",
        &go.snapshot,
        &rust.snapshot,
        &mut differences,
    );
    if go.exit != rust.exit {
        differences.push(format!("go {}, rust {}", go.exit, rust.exit));
    }
    match differences.as_slice() {
        [] => Outcome::Identical,
        _ => Outcome::Different(differences),
    }
}

fn first_difference(aspect: &str, go: &[String], rust: &[String], out: &mut Vec<String>) {
    let lines = go.len().max(rust.len());
    let missing = String::from("<none>");
    if let Some(line) = (0..lines).find(|&line| go.get(line) != rust.get(line)) {
        out.push(format!(
            "{aspect} line {}: go {:?}, rust {:?}",
            line + 1,
            go.get(line).unwrap_or(&missing),
            rust.get(line).unwrap_or(&missing)
        ));
    }
}

/// Runs a mirror command to its end (or the timeout): how it ended and its
/// stdout; stderr goes to a file.
fn run_command(mut command: Command, stderr: &Path) -> Result<(Exit, Vec<u8>), RunError> {
    let program = command.get_program().to_string_lossy().into_owned();
    let stderr_file = std::fs::File::create(stderr).map_err(io_error(stderr.display()))?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(stderr_file)
        .spawn()
        .map_err(io_error(&program))?;
    let mut stdout = child.stdout.take().ok_or_else(|| RunError::Io {
        context: program.clone(),
        source: std::io::Error::other("stdout is not piped"),
    })?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).map(|_| bytes)
    });
    let deadline = Instant::now() + COMMAND_TIMEOUT;
    let exit = loop {
        if let Some(status) = child.try_wait().map_err(io_error(&program))? {
            break Exit::from(status);
        }
        if Instant::now() >= deadline {
            child.kill().map_err(io_error(&program))?;
            child.wait().map_err(io_error(&program))?;
            break Exit::TimedOut;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let stdout = reader
        .join()
        .map_err(|_| RunError::Io {
            context: program.clone(),
            source: std::io::Error::other("stdout reader panicked"),
        })?
        .map_err(io_error(&program))?;
    Ok((exit, stdout))
}

/// A two-branch repository served to every mirror as each project's
/// contents, prepared for git's dumb HTTP protocol.
fn create_fixture(out: &Path) -> Result<PathBuf, RunError> {
    let work = out.join("fixture-work");
    let bare = out.join("fixture.git");
    git([
        OsStr::new("init"),
        "-q".as_ref(),
        "-b".as_ref(),
        "main".as_ref(),
        work.as_os_str(),
    ])?;
    let file = work.join("a.txt");
    std::fs::write(&file, "hi\n").map_err(io_error(file.display()))?;
    git([
        OsStr::new("-C"),
        work.as_os_str(),
        "add".as_ref(),
        "a.txt".as_ref(),
    ])?;
    git([
        OsStr::new("-C"),
        work.as_os_str(),
        "commit".as_ref(),
        "-qm".as_ref(),
        "init".as_ref(),
    ])?;
    git([
        OsStr::new("-C"),
        work.as_os_str(),
        "branch".as_ref(),
        "dev".as_ref(),
    ])?;
    git([
        OsStr::new("clone"),
        "-q".as_ref(),
        "--bare".as_ref(),
        work.as_os_str(),
        bare.as_os_str(),
    ])?;
    git([
        OsStr::new("-C"),
        bare.as_os_str(),
        "update-server-info".as_ref(),
    ])?;
    Ok(bare)
}

fn create_existing(
    path: &Path,
    repo: &ExistingRepo,
    fixture: &Path,
    fill: &dyn Fn(&str) -> String,
) -> Result<(), RunError> {
    match repo.from {
        RepoContents::Empty => {
            git([
                OsStr::new("init"),
                "-q".as_ref(),
                "--bare".as_ref(),
                path.as_os_str(),
            ])?;
        }
        RepoContents::Fixture => git([
            OsStr::new("clone"),
            "-q".as_ref(),
            "--bare".as_ref(),
            fixture.as_os_str(),
            path.as_os_str(),
        ])?,
    }
    for (key, value) in &repo.config {
        let value = fill(value);
        git([
            OsStr::new("-C"),
            path.as_os_str(),
            "config".as_ref(),
            key.as_ref(),
            value.as_ref(),
        ])?;
    }
    Ok(())
}

fn git<'a>(args: impl IntoIterator<Item = &'a OsStr>) -> Result<(), RunError> {
    let args: Vec<&OsStr> = args.into_iter().collect();
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=parity",
            "-c",
            "user.email=parity@example.com",
        ])
        .args(&args)
        .env("GIT_AUTHOR_DATE", FIXTURE_DATE)
        .env("GIT_COMMITTER_DATE", FIXTURE_DATE)
        .status()
        .map_err(io_error("git"))?;
    if !status.success() {
        let args: Vec<String> = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        return Err(RunError::Git {
            args: args.join(" "),
            status,
        });
    }
    Ok(())
}

fn recreate(dir: &Path) -> Result<(), RunError> {
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(io_error(dir.display()))?;
    }
    std::fs::create_dir_all(dir).map_err(io_error(dir.display()))
}
