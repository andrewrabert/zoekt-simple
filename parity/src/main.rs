//! Runs two zoekt-simple server builds against the same fixture repositories
//! and reports every difference in the shards they write and the HTTP
//! responses they serve.

mod fixtures;
mod git;
mod normalize;
mod probes;
mod run;
mod server;
mod shard;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

/// Diff two zoekt-simple server builds on shared fixtures.
#[derive(Debug, Parser)]
struct Args {
    /// Command that starts the reference server; `--config FILE --listen ADDR` is appended.
    #[arg(long)]
    left: String,
    /// Command that starts the server under test; `--config FILE --listen ADDR` is appended.
    #[arg(long)]
    right: String,
    /// Directory for fixtures, server data, logs and diffs (recreated on each run).
    #[arg(long, default_value = "parity-out")]
    out: PathBuf,
    /// A real-world git repository to index too, as NAME=PATH; repeatable.
    #[arg(long, value_name = "NAME=PATH")]
    real: Vec<fixtures::RealRepo>,
    /// Seconds each server gets to finish indexing.
    #[arg(long, value_name = "SECONDS", default_value_t = 600)]
    index_timeout: u64,
    /// zoekt-merge-index binary: after indexing, merge the example.com
    /// shards into one compound shard before probing.
    #[arg(long, value_name = "MERGE_TOOL")]
    compound: Option<PathBuf>,
    /// Command run with the index directory as its argument after the merge,
    /// before probing (for example to write a tombstone .meta file).
    #[arg(long, value_name = "COMMAND", requires = "compound")]
    after_merge: Option<PathBuf>,
    /// Times the reference answers the probes, restarting on its index
    /// between runs; probes whose responses differ between its own runs are
    /// reported apart from the failures.
    #[arg(long, value_name = "RUNS", default_value_t = 1)]
    reference_runs: usize,
}

fn main() -> ExitCode {
    let args = Args::parse();
    // Fixture submodules are added by path, which git requires to be absolute.
    let out = match std::path::absolute(&args.out) {
        Ok(out) => out,
        Err(err) => {
            eprintln!("parity: {}: {err}", args.out.display());
            return ExitCode::FAILURE;
        }
    };
    let plan = run::Plan {
        left: run::Side::new("left", &args.left),
        right: run::Side::new("right", &args.right),
        out,
        real: args.real,
        index_timeout: std::time::Duration::from_secs(args.index_timeout),
        reference_runs: args.reference_runs,
        layout: match args.compound {
            Some(tool) => run::ShardLayout::Compound {
                tool,
                after: match args.after_merge {
                    Some(command) => run::AfterMerge::Run(command),
                    None => run::AfterMerge::Nothing,
                },
            },
            None => run::ShardLayout::Simple,
        },
    };
    match plan.execute() {
        Ok(run::Outcome::Identical(report)) => {
            print!("{report}");
            ExitCode::SUCCESS
        }
        Ok(run::Outcome::Different(report)) => {
            print!("{report}");
            ExitCode::FAILURE
        }
        Err(err) => {
            let mut message = err.to_string();
            let mut source = std::error::Error::source(&err);
            while let Some(cause) = source {
                message.push_str(": ");
                message.push_str(&cause.to_string());
                source = cause.source();
            }
            eprintln!("parity: {message}");
            ExitCode::from(2)
        }
    }
}
