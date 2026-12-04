//! Runs each zoekt-mirror-* Go binary and the matching `zoekt-simple mirror`
//! subcommand against the same mock code host, then compares the requests
//! they made, what they printed, how they exited and the repositories they
//! left behind.

mod mock;
mod run;
mod scenario;
mod snapshot;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

#[derive(Debug, Parser)]
#[command(about = "Diff the Go and Rust mirror commands against a mock code host")]
struct Args {
    /// Directory holding the Go zoekt-mirror-* binaries.
    #[arg(long, default_value = "build")]
    go_bin_dir: PathBuf,
    /// The zoekt-simple binary under test.
    #[arg(long, default_value = "target/release/zoekt-simple")]
    rust: PathBuf,
    /// Directory of scenario files (*.json).
    #[arg(long, default_value = "parity/mirrors")]
    scenarios: PathBuf,
    /// Directory for fixtures and captures (recreated on each run).
    #[arg(long, default_value = "parity-out/mirrors")]
    out: PathBuf,
    /// Run only the scenarios whose name contains this text.
    #[arg(long)]
    only: Option<String>,
}

fn main() -> ExitCode {
    let args = Args::parse();
    let suite = match scenario::Suite::load(&args.scenarios) {
        Ok(suite) => suite,
        Err(error) => {
            eprintln!("mirror-parity: {error}");
            return ExitCode::FAILURE;
        }
    };
    let plan = run::Plan {
        go_bin_dir: args.go_bin_dir,
        rust: args.rust,
        out: args.out,
        selection: match args.only {
            Some(text) => run::Selection::Matching(text),
            None => run::Selection::All,
        },
    };
    match plan.execute(&suite) {
        Ok(summary) => {
            println!("{summary}");
            match summary.verdict() {
                run::Verdict::Identical => ExitCode::SUCCESS,
                run::Verdict::Different => ExitCode::FAILURE,
            }
        }
        Err(error) => {
            eprintln!("mirror-parity: {error}");
            ExitCode::FAILURE
        }
    }
}
