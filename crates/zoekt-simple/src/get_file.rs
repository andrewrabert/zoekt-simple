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
