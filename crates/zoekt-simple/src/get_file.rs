use std::io::Write as _;

use crate::client::{ClientError, MissingServerUrl, ServerClient, ServerUrl};
use crate::file_content::LineWindow;
use crate::mirror::bitbucket_server::TlsVerification;

#[derive(Debug, clap::Args)]
pub struct GetFileArgs {
    #[arg(
        long,
        value_name = "N",
        default_value_t = 0,
        help = "Return only N lines (0 = all)"
    )]
    limit: i64,
    #[arg(
        long,
        value_name = "N",
        default_value_t = 0,
        help = "Skip first N lines"
    )]
    offset: i64,
    #[arg(
        long = "zoekt-url",
        env = "ZOEKT_URL",
        hide_env = true,
        value_name = "URL",
        help = "Zoekt server URL (required, or set ZOEKT_URL)"
    )]
    zoekt_url: Option<ServerUrl>,
    #[arg(
        value_name = "REPO",
        help = "full repository name (e.g. github.com/org/repo)"
    )]
    repo: String,
    #[arg(value_name = "PATH", help = "file path within the repository")]
    path: String,
}

#[derive(Debug, thiserror::Error)]
pub enum GetFileError {
    #[error(transparent)]
    MissingUrl(#[from] MissingServerUrl),
    #[error(transparent)]
    Client(#[from] ClientError),
}

impl GetFileArgs {
    /// Go zoekt-get-file main: fetch the file, keep the requested line
    /// window, and print it unchanged.
    pub async fn run(self) -> Result<(), GetFileError> {
        let url = self.zoekt_url.clone().ok_or(MissingServerUrl)?;
        let client = ServerClient::new(url, TlsVerification::Verify);
        let content = client.get_file(&self.repo, &self.path).await?;
        let content = content.window(LineWindow::new(self.offset, self.limit));
        let mut stdout = std::io::stdout().lock();
        // Go's fmt.Print ignores write errors.
        let _ = stdout.write_all(content.as_bytes());
        let _ = stdout.flush();
        Ok(())
    }
}

/// Go's exit codes: 2 for a missing URL, 1 for a failed request.
impl From<&GetFileError> for std::process::ExitCode {
    fn from(err: &GetFileError) -> std::process::ExitCode {
        match err {
            GetFileError::MissingUrl(_) => std::process::ExitCode::from(2),
            GetFileError::Client(_) => std::process::ExitCode::from(1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser as _;

    #[derive(Debug, clap::Parser)]
    struct Cli {
        #[command(flatten)]
        args: GetFileArgs,
    }

    #[test]
    fn parses_repo_path_and_line_window() {
        let cli = Cli::try_parse_from([
            "get-file",
            "--zoekt-url",
            "http://zoekt:8000",
            "--offset",
            "10",
            "--limit",
            "5",
            "github.com/org/repo",
            "src/main.rs",
        ])
        .unwrap();
        assert_eq!(cli.args.repo, "github.com/org/repo");
        assert_eq!(cli.args.path, "src/main.rs");
        assert_eq!(cli.args.offset, 10);
        assert_eq!(cli.args.limit, 5);
        assert_eq!(
            cli.args.zoekt_url,
            Some("http://zoekt:8000".parse::<ServerUrl>().unwrap())
        );
    }

    #[test]
    fn window_defaults_to_the_whole_file() {
        let cli = Cli::try_parse_from(["get-file", "--zoekt-url", "http://z", "r", "p"]).unwrap();
        assert_eq!((cli.args.offset, cli.args.limit), (0, 0));
    }

    #[test]
    fn requires_repo_and_path() {
        let err =
            Cli::try_parse_from(["get-file", "--zoekt-url", "http://z", "only-repo"]).unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
    }

    #[test]
    fn rejects_an_empty_zoekt_url() {
        let err = Cli::try_parse_from(["get-file", "--zoekt-url", "", "r", "p"]).unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::ValueValidation);
    }

    #[test]
    fn missing_url_exits_with_two() {
        let err = GetFileError::from(MissingServerUrl);
        assert_eq!(
            std::process::ExitCode::from(&err),
            std::process::ExitCode::from(2)
        );
        assert_eq!(
            err.to_string(),
            "zoekt URL is required (set -zoekt-url or ZOEKT_URL)"
        );
    }

    #[test]
    fn failed_request_exits_with_one() {
        let err = GetFileError::from(ClientError::Status {
            status: 500,
            body: "boom".to_owned(),
        });
        assert_eq!(
            std::process::ExitCode::from(&err),
            std::process::ExitCode::from(1)
        );
        assert_eq!(err.to_string(), "server returned HTTP 500: boom");
    }

    #[tokio::test]
    async fn running_without_a_url_fails_before_any_request() {
        let args = GetFileArgs {
            limit: 0,
            offset: 0,
            zoekt_url: None,
            repo: "r".to_owned(),
            path: "p".to_owned(),
        };
        assert!(matches!(
            args.run().await,
            Err(GetFileError::MissingUrl(MissingServerUrl))
        ));
    }
}
