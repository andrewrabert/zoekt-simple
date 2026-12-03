use std::io::Write as _;
use std::os::fd::AsFd as _;
use std::os::unix::fs::FileTypeExt as _;

use crate::client::{MissingServerUrl, ServerClient, ServerUrl};
use crate::mirror::bitbucket_server::TlsVerification;
use crate::query_shape::QueryShape;

pub(crate) mod output;

use output::{
    Encoding, GapMarkers, LineFormat, Listing, NoColor, OutputChoices, Position, SearchOutput,
    Stdout,
};

#[derive(Debug, clap::Args)]
#[command(
    after_help = "Query syntax:\n  Multiple terms are AND'd: \"class needle\" finds files with both\n  r: or repo: - filter by repo (e.g. r:myrepo)\n  f: or file: - filter by path (e.g. f:README.md)\n  lang: - filter by language (e.g. lang:python)\n  sym: - search symbol definitions (e.g. sym:MyClass)\n  case:yes - case-sensitive search"
)]
pub struct SearchArgs {
    #[arg(
        short = 'C',
        long = "context",
        value_name = "N",
        default_value_t = 0,
        help = "Context lines around matches"
    )]
    context: i64,
    #[arg(short = 'N', help = "Suppress line numbers")]
    no_line_number: bool,
    #[arg(
        long,
        value_name = "WHEN",
        default_value = "auto",
        help = "Color output: auto, always, never"
    )]
    color: When,
    #[arg(long, help = "Show column numbers")]
    column: bool,
    #[arg(
        short = 'l',
        long = "files-with-matches",
        help = "Only print file paths with matches"
    )]
    files_with_matches: bool,
    #[arg(
        long,
        value_name = "WHEN",
        default_value = "auto",
        help = "Heading mode: auto, always, never"
    )]
    heading: When,
    #[arg(long, help = "Output results as JSON")]
    json: bool,
    #[arg(
        short = 'n',
        long = "max-results",
        value_name = "N",
        default_value_t = 50,
        help = "Maximum number of file matches"
    )]
    max_results: i64,
    #[arg(
        long = "output-mode",
        value_name = "MODE",
        default_value = "lines",
        help = "Output format: lines, files, repos"
    )]
    output_mode: CliOutputMode,
    #[arg(long, help = "file:line:column:content format")]
    vimgrep: bool,
    #[arg(
        long = "zoekt-url",
        env = "ZOEKT_URL",
        hide_env = true,
        value_name = "URL",
        help = "Zoekt server URL (required, or set ZOEKT_URL)"
    )]
    zoekt_url: Option<ServerUrl>,
    #[arg(
        value_name = "QUERY",
        required = true,
        trailing_var_arg = true,
        allow_hyphen_values = true,
        help = "Query; multiple terms are AND'd"
    )]
    query: Vec<String>,
}

/// The --output-mode value; anything unknown behaves as Go's string
/// comparisons treat it (lines formatting).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CliOutputMode {
    Lines,
    Files,
    Repos,
    Unrecognized,
}

/// The --color and --heading values; anything unknown is never.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum When {
    Auto,
    Always,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CliPlan {
    ListRepos,
    Search(CliOutputMode),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchOutcome {
    Matched,
    NoMatches,
    Truncated,
}

#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    #[error(transparent)]
    MissingUrl(#[from] MissingServerUrl),
    #[error(transparent)]
    Client(#[from] crate::client::ClientError),
}

impl SearchArgs {
    /// Go zoekt-search main: list repositories for repo-only queries,
    /// otherwise search and print the results.
    pub async fn run(self) -> Result<SearchOutcome, SearchError> {
        let url = self.zoekt_url.clone().ok_or(MissingServerUrl)?;
        let query = self.query.join(" ");
        let shape = match query.parse::<zoekt_query::Q>() {
            Ok(q) => QueryShape::from(&q),
            Err(_) => QueryShape::General,
        };
        let client = ServerClient::new(url, TlsVerification::Skip);
        let choices = OutputChoices::from(&self);

        // Go isTerminal: stdout is a character device.
        let stdout_kind = match std::io::stdout().as_fd().try_clone_to_owned() {
            Ok(fd) => match std::fs::File::from(fd).metadata() {
                Ok(meta) if meta.file_type().is_char_device() => Stdout::Terminal,
                _ => Stdout::Redirected,
            },
            Err(_) => Stdout::Redirected,
        };
        let no_color = match std::env::var_os("NO_COLOR") {
            Some(value) if !value.is_empty() => NoColor::Set,
            _ => NoColor::Unset,
        };

        match self.output_mode.plan(shape) {
            CliPlan::ListRepos => {
                let mut repos = client.list(&query).await?;
                repos.sort();
                if repos.is_empty() {
                    return Ok(SearchOutcome::NoMatches);
                }
                let output =
                    SearchOutput::new(choices, CliOutputMode::Repos, stdout_kind, no_color);
                let mut text = output.render_repo_list(&repos);
                text.push(b'\n');
                // Go's fmt.Println ignores write errors.
                let mut stdout = std::io::stdout().lock();
                let _ = stdout.write_all(&text);
                let _ = stdout.flush();
                Ok(SearchOutcome::Matched)
            }
            CliPlan::Search(mode) => {
                let result = client
                    .search(&query, self.max_results, self.context)
                    .await?;
                let files = result.files.len();
                if files == 0 {
                    return Ok(SearchOutcome::NoMatches);
                }
                let total = match result.stats.file_count {
                    0 => files,
                    count => count,
                };
                let output = SearchOutput::new(choices, mode, stdout_kind, no_color);
                let mut text = output.render(&result);
                text.push(b'\n');
                let mut stdout = std::io::stdout().lock();
                let _ = stdout.write_all(&text);
                let _ = stdout.flush();
                if total > files {
                    eprintln!("warning: results truncated ({files}/{total} files)");
                    return Ok(SearchOutcome::Truncated);
                }
                Ok(SearchOutcome::Matched)
            }
        }
    }
}

impl CliOutputMode {
    /// Repo-only queries in lines or repos mode list repositories, as the
    /// web UI does; everything else searches.
    pub(crate) fn plan(self, shape: QueryShape) -> CliPlan {
        match (self, shape) {
            (CliOutputMode::Lines | CliOutputMode::Repos, QueryShape::RepoOnly) => {
                CliPlan::ListRepos
            }
            (mode, _) => CliPlan::Search(mode),
        }
    }
}

impl std::str::FromStr for CliOutputMode {
    type Err = std::convert::Infallible;

    fn from_str(mode: &str) -> Result<CliOutputMode, std::convert::Infallible> {
        Ok(match mode {
            "lines" => CliOutputMode::Lines,
            "files" => CliOutputMode::Files,
            "repos" => CliOutputMode::Repos,
            _ => CliOutputMode::Unrecognized,
        })
    }
}

impl std::str::FromStr for When {
    type Err = std::convert::Infallible;

    fn from_str(when: &str) -> Result<When, std::convert::Infallible> {
        Ok(match when {
            "auto" => When::Auto,
            "always" => When::Always,
            _ => When::Never,
        })
    }
}

impl From<&SearchArgs> for OutputChoices {
    fn from(args: &SearchArgs) -> OutputChoices {
        let show_column = args.column || args.vimgrep;
        OutputChoices {
            encoding: if args.json {
                Encoding::Json
            } else {
                Encoding::Text
            },
            line_format: if args.vimgrep {
                LineFormat::Vimgrep
            } else {
                LineFormat::Ripgrep
            },
            position: match (!args.no_line_number, show_column) {
                (true, true) => Position::LineAndColumn,
                (true, false) => Position::Line,
                (false, true) => Position::Column,
                (false, false) => Position::Hidden,
            },
            listing: if args.files_with_matches {
                Listing::FilesOnly
            } else {
                Listing::Matches
            },
            color: args.color,
            heading: args.heading,
            gaps: if args.context > 0 {
                GapMarkers::Shown
            } else {
                GapMarkers::Hidden
            },
        }
    }
}

/// Go's exit codes: 0 with matches, 1 for no matches or truncated results.
impl From<SearchOutcome> for std::process::ExitCode {
    fn from(outcome: SearchOutcome) -> std::process::ExitCode {
        match outcome {
            SearchOutcome::Matched => std::process::ExitCode::SUCCESS,
            SearchOutcome::NoMatches | SearchOutcome::Truncated => std::process::ExitCode::from(1),
        }
    }
}
