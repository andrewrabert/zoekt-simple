//! `zoekt-simple mirror <host>`: Zoekt's zoekt-mirror-* commands.

pub mod bitbucket_server;
pub mod clone;
pub mod delete;
pub mod dest;
pub mod filter;
pub mod gerrit;
pub mod gitea;
pub mod github;
pub mod gitiles;
pub mod gitlab;
pub(crate) mod page;
pub(crate) mod selection;

use self::bitbucket_server::{BitbucketServerArgs, BitbucketServerError};
use self::gerrit::{GerritArgs, GerritError};
use self::gitea::{GiteaArgs, GiteaError};
use self::github::{GitHubArgs, GitHubError};
use self::gitiles::{GitilesArgs, GitilesError};
use self::gitlab::{GitLabArgs, GitLabError};

#[derive(Debug, clap::Subcommand)]
pub enum MirrorHost {
    #[command(about = "Mirror repositories from GitHub")]
    Github(GitHubArgs),
    #[command(about = "Mirror repositories from GitLab")]
    Gitlab(GitLabArgs),
    #[command(about = "Mirror repositories from Gitea")]
    Gitea(GiteaArgs),
    #[command(about = "Mirror repositories from Gerrit")]
    Gerrit(GerritArgs),
    #[command(about = "Mirror repositories from Bitbucket Server")]
    BitbucketServer(BitbucketServerArgs),
    #[command(about = "Mirror repositories from Gitiles or CGit")]
    Gitiles(GitilesArgs),
}

#[derive(Debug, thiserror::Error)]
pub enum MirrorError {
    #[error(transparent)]
    GitHub(#[from] GitHubError),
    #[error(transparent)]
    GitLab(#[from] GitLabError),
    #[error(transparent)]
    Gitea(#[from] GiteaError),
    #[error(transparent)]
    Gerrit(#[from] GerritError),
    #[error(transparent)]
    BitbucketServer(#[from] BitbucketServerError),
    #[error(transparent)]
    Gitiles(#[from] GitilesError),
}

impl MirrorHost {
    pub async fn run(self) -> Result<(), MirrorError> {
        match self {
            MirrorHost::Github(args) => args.run().await?,
            MirrorHost::Gitlab(args) => args.run().await?,
            MirrorHost::Gitea(args) => args.run().await?,
            MirrorHost::Gerrit(args) => args.run().await?,
            MirrorHost::BitbucketServer(args) => args.run().await?,
            MirrorHost::Gitiles(args) => args.run().await?,
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, clap::Parser)]
    struct Cli {
        #[command(subcommand)]
        host: MirrorHost,
    }

    fn parse(argv: &[&str]) -> Result<MirrorHost, clap::Error> {
        <Cli as clap::Parser>::try_parse_from(std::iter::once("mirror").chain(argv.iter().copied()))
            .map(|cli| cli.host)
    }

    #[test]
    fn parses_each_host_subcommand() {
        assert!(matches!(
            parse(&["github", "--dest", "/d", "--org", "acme"]),
            Ok(MirrorHost::Github(_))
        ));
        assert!(matches!(
            parse(&["gitlab", "--dest", "/d"]),
            Ok(MirrorHost::Gitlab(_))
        ));
        assert!(matches!(
            parse(&["gitea", "--dest", "/d"]),
            Ok(MirrorHost::Gitea(_))
        ));
        assert!(matches!(
            parse(&["gerrit", "--dest", "/d", "https://review.example.com"]),
            Ok(MirrorHost::Gerrit(_))
        ));
        assert!(matches!(
            parse(&["bitbucket-server", "--dest", "/d", "--url", "https://bb"]),
            Ok(MirrorHost::BitbucketServer(_))
        ));
        assert!(matches!(
            parse(&["gitiles", "--dest", "/d", "--type", "cgit", "https://c"]),
            Ok(MirrorHost::Gitiles(_))
        ));
    }

    #[test]
    fn destination_is_required_and_non_empty() {
        let missing = parse(&["github", "--org", "acme"]).expect_err("no dest");
        assert_eq!(
            missing.kind(),
            clap::error::ErrorKind::MissingRequiredArgument
        );
        let empty = parse(&["github", "--dest", "", "--org", "acme"]).expect_err("empty dest");
        assert_eq!(empty.kind(), clap::error::ErrorKind::ValueValidation);
        assert!(empty.to_string().contains("must set --dest"), "{empty}");
    }

    #[test]
    fn rejects_unknown_choice_values() {
        for argv in [
            &[
                "gerrit",
                "--dest",
                "/d",
                "--repo-name-format",
                "short",
                "https://r",
            ][..],
            &["bitbucket-server", "--dest", "/d", "--type", "normal"],
            &["gitiles", "--dest", "/d", "--type", "gitweb", "https://g"],
            &[
                "gitlab",
                "--dest",
                "/d",
                "--last-activity-after",
                "01/02/2006",
            ],
        ] {
            let error = parse(argv).expect_err("invalid value");
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::ValueValidation,
                "{argv:?}"
            );
        }
    }

    #[test]
    fn url_arguments_must_parse() {
        let error = parse(&["gerrit", "--dest", "/d", "://bad"]).expect_err("bad url");
        assert_eq!(error.kind(), clap::error::ErrorKind::ValueValidation);
    }
}
