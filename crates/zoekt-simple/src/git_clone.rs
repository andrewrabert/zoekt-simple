//! `zoekt-simple git-clone` (zoekt-simple cmd/zoekt-simple-git-clone): clones
//! one repository as a bare mirror, with `--dest-name` choosing the
//! directory name independently of the `zoekt.name` setting.

use std::path::PathBuf;

use crate::bare_repo::BareRepo;
use crate::clean_path::CleanPath;
use crate::mirror::clone::{CloneError, CloneOutcome, CloneUrl, GitSettings};
use crate::mirror::dest::DestDir;

#[derive(Debug, clap::Args)]
pub struct GitCloneArgs {
    #[arg(long, value_name = "DIR", help = "destination directory")]
    dest: DestDir,
    #[arg(
        long,
        value_name = "NAME",
        help = "name of repository (sets zoekt.name)"
    )]
    name: Option<String>,
    #[arg(
        long,
        value_name = "NAME",
        help = "directory name for the bare repo under --dest (overrides --name for filesystem path)"
    )]
    dest_name: Option<String>,
    #[arg(value_name = "URL", help = "repository URL to clone")]
    url: zoekt_index::GoUrl,
}

#[derive(Debug, thiserror::Error)]
pub enum GitCloneError {
    #[error(transparent)]
    CreateDir(std::io::Error),
    #[error("clone repository")]
    Clone(#[from] CloneError),
}

impl GitCloneArgs {
    pub async fn run(self) -> Result<(), GitCloneError> {
        // The name defaults to host/path of the URL without ".git".
        let name = match self.name.as_deref().filter(|name| !name.is_empty()) {
            Some(name) => name.to_owned(),
            None => {
                let joined: CleanPath = [self.url.host(), self.url.path()].into_iter().collect();
                let joined = joined.as_str();
                joined.strip_suffix(".git").unwrap_or(joined).to_owned()
            }
        };
        let dir_name = match self.dest_name.as_deref().filter(|dir| !dir.is_empty()) {
            Some(dir) => dir.to_owned(),
            None => name.clone(),
        };

        let dest_dir = self.dest.join(&dir_name).dir();
        std::fs::create_dir_all(PathBuf::from(dest_dir.as_str()))
            .map_err(GitCloneError::CreateDir)?;

        let mut settings = GitSettings::default();
        settings.set("zoekt.name", name);
        let dir_path: CleanPath = std::iter::once(dir_name.as_str()).collect();
        let base: CleanPath = std::iter::once(dir_path.base()).collect();
        let outcome = BareRepo::clone_from_url(
            &dest_dir,
            &base,
            &CloneUrl::from(self.url.to_string()),
            &settings,
        )
        .await?;
        if let CloneOutcome::Cloned(dest) | CloneOutcome::Reconfigured(dest) = outcome {
            println!("{}", dest.dir());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser as _;

    #[derive(Debug, clap::Parser)]
    struct Cli {
        #[command(flatten)]
        args: GitCloneArgs,
    }

    #[test]
    fn parses_destination_names_and_url() {
        let cli = Cli::try_parse_from([
            "git-clone",
            "--dest",
            "/data/repos/",
            "--name",
            "example.com/org/repo",
            "--dest-name",
            "example.com/org/repo-mirror",
            "https://example.com/org/repo.git",
        ])
        .unwrap();
        assert_eq!(cli.args.dest, "/data/repos".parse::<DestDir>().unwrap());
        assert_eq!(cli.args.name.as_deref(), Some("example.com/org/repo"));
        assert_eq!(
            cli.args.dest_name.as_deref(),
            Some("example.com/org/repo-mirror")
        );
        assert_eq!(cli.args.url.to_string(), "https://example.com/org/repo.git");
    }

    #[test]
    fn names_are_optional() {
        let cli = Cli::try_parse_from(["git-clone", "--dest", "d", "https://h/o/r"]).unwrap();
        assert_eq!(cli.args.name, None);
        assert_eq!(cli.args.dest_name, None);
    }

    #[test]
    fn requires_a_non_empty_destination() {
        let missing = Cli::try_parse_from(["git-clone", "https://h/o/r"]).unwrap_err();
        assert_eq!(
            missing.kind(),
            clap::error::ErrorKind::MissingRequiredArgument
        );
        let empty = Cli::try_parse_from(["git-clone", "--dest", "", "https://h/o/r"]).unwrap_err();
        assert_eq!(empty.kind(), clap::error::ErrorKind::ValueValidation);
    }
}
