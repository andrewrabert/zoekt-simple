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
