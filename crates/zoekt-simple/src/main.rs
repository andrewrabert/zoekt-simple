use std::process::ExitCode;
use std::time::Duration;

use clap::Parser;
use tracing_subscriber::EnvFilter;
use zoekt_http::ErrorChain;
use zoekt_simple::search::SearchError;

/// jemalloc returns freed memory to the OS and keeps per-thread caches
/// small; glibc's per-thread arenas held on to most of what indexing freed.
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

/// jemalloc's built-in options (its malloc_conf): a background thread
/// returns pages freed for a second, keeping indexing and search memory
/// down without slowing searches. jemalloc has no background thread on
/// Apple or Windows targets, so those keep jemalloc's defaults.
/// `_RJEM_MALLOC_CONF` still overrides them.
#[cfg(not(any(target_vendor = "apple", windows)))]
#[unsafe(export_name = "_rjem_malloc_conf")]
static MALLOC_CONF: &[u8; 60] = b"background_thread:true,dirty_decay_ms:1000,muzzy_decay_ms:0\0";

#[derive(Debug, clap::Parser)]
#[command(name = "zoekt-simple")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, clap::Subcommand)]
enum Command {
    #[command(about = "Run the zoekt-simple server")]
    Server(zoekt_simple::server::ServerArgs),
    #[command(about = "Search code on a zoekt-simple server")]
    Search(zoekt_simple::search::SearchArgs),
    #[command(about = "Print a file from a zoekt-simple server")]
    GetFile(zoekt_simple::get_file::GetFileArgs),
    #[command(about = "Clone a repository as a bare mirror for indexing")]
    GitClone(zoekt_simple::git_clone::GitCloneArgs),
    #[command(about = "Mirror repositories from a code host")]
    Mirror {
        #[command(subcommand)]
        host: zoekt_simple::mirror::MirrorHost,
    },
}

impl Command {
    /// Runs the subcommand and maps its outcome to the exit code the Go
    /// binaries used: log.Fatal (exit 1) for the server, git-clone and mirror
    /// commands, 2 for search errors, and per-error codes for get-file.
    async fn run(self) -> ExitCode {
        match self {
            Command::Server(args) => match args.run().await {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    tracing::error!("{}", ErrorChain(&err));
                    ExitCode::FAILURE
                }
            },
            Command::Search(args) => match args.run().await {
                Ok(outcome) => ExitCode::from(outcome),
                Err(err @ SearchError::MissingUrl(_)) => {
                    eprintln!("error: {err}");
                    ExitCode::from(2)
                }
                Err(err) => {
                    eprintln!("Error: {}", ErrorChain(&err));
                    ExitCode::from(2)
                }
            },
            Command::GetFile(args) => match args.run().await {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    match &err {
                        zoekt_simple::get_file::GetFileError::MissingUrl(_) => {
                            eprintln!("error: {err}")
                        }
                        zoekt_simple::get_file::GetFileError::Client(_) => {
                            eprintln!("Error: {}", ErrorChain(&err))
                        }
                    }
                    ExitCode::from(&err)
                }
            },
            Command::GitClone(args) => match args.run().await {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    tracing::error!("{}", ErrorChain(&err));
                    ExitCode::FAILURE
                }
            },
            Command::Mirror { host } => match host.run().await {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    tracing::error!("{}", ErrorChain(&err));
                    ExitCode::FAILURE
                }
            },
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            tracing::error!("start async runtime: {err}");
            return ExitCode::FAILURE;
        }
    };
    let code = runtime.block_on(cli.command.run());
    // Go's process exits without waiting for indexing goroutines that are
    // still running, so do not wait for blocking tasks either.
    runtime.shutdown_timeout(Duration::ZERO);
    code
}
