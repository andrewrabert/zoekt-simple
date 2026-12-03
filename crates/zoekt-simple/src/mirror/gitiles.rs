//! `zoekt-simple mirror gitiles` (Zoekt cmd/zoekt-mirror-gitiles), which
//! also crawls CGit index pages.

use std::collections::HashMap;
use std::str::FromStr;
use std::sync::LazyLock;

use super::clone::{CloneError, CloneOutcome, CloneUrl, GitSettings};
use super::dest::DestDir;
use super::filter::{Admission, Filter, FilterError};
use crate::bare_repo::BareRepo;
use crate::clean_path::CleanPath;

/// Go's default User-Agent (plain http.Get).
const USER_AGENT: &str = "Go-http-client/1.1";

/// Gitiles' XSSI guard before its JSON.
const XSS_TAG: &[u8] = b")]}'\n";

/// Repository entries on a CGit index page.
static CGIT_REPO_ENTRY: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r#"class='sublevel-repo'><a title='([^'"]*)' href='([^']*)'>"#)
        .expect("the CGit repo entry pattern is a valid regex")
});

/// The first clone URL on a CGit repository page.
static CGIT_CLONE_URL: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r#"rel=["']vcs-git["'] *href=["']([^"']*)["']"#)
        .expect("the CGit clone URL pattern is a valid regex")
});

#[derive(Debug, clap::Args)]
pub struct GitilesArgs {
    #[arg(long, value_name = "DIR", help = "destination directory")]
    dest: DestDir,
    #[arg(
        long,
        value_name = "REGEXP",
        help = "only clone repos whose name matches the regexp."
    )]
    name: Option<String>,
    #[arg(
        long,
        value_name = "REGEXP",
        help = "don't mirror repos whose names match this regexp."
    )]
    exclude: Option<String>,
    #[arg(
        long = "type",
        value_name = "TYPE",
        default_value = "gitiles",
        help = "which webserver to crawl. Choices: gitiles, cgit"
    )]
    host_type: HostType,
    #[arg(value_name = "URL", help = "root URL of the Gitiles or CGit server")]
    url: zoekt_index::GoUrl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostType {
    Gitiles,
    Cgit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CrawlTarget {
    clone_url: String,
    web_url: String,
    web_url_type: &'static str,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct GitilesProject {
    #[serde(default)]
    name: String,
    #[serde(default)]
    clone_url: String,
}

/// A fetched CGit page with newlines turned into spaces.
#[derive(Debug, Clone)]
struct CgitPage(String);

#[derive(Debug, thiserror::Error)]
pub enum GitilesError {
    #[error(transparent)]
    CreateDir(std::io::Error),
    #[error(transparent)]
    Request(reqwest::Error),
    #[error("unexpected HTTP status {0}")]
    Status(reqwest::StatusCode),
    #[error(transparent)]
    Parse(serde_json::Error),
    #[error(transparent)]
    Url(#[from] zoekt_index::GoUrlError),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error(transparent)]
    Clone(#[from] CloneError),
    /// Go indexes the missing regexp match and panics; the crawl ends here.
    #[error("{page}: no vcs-git clone link")]
    NoCloneLink { page: String },
}

/// The clone URL a CGit repository page links to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloneLink<'page> {
    Found(&'page str),
    Missing,
}

impl GitilesArgs {
    pub async fn run(self) -> Result<(), GitilesError> {
        let root = &self.url;
        std::fs::create_dir_all(self.dest.join(root.host()).join(root.path()))
            .map_err(GitilesError::CreateDir)?;
        let filter = Filter::new(
            self.name.as_deref().unwrap_or(""),
            self.exclude.as_deref().unwrap_or(""),
        )?;
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .build()
            .map_err(GitilesError::Request)?;
        let repos = self.host_type.crawl(&http, root, &filter).await?;

        for (name, target) in &repos {
            // For CGit this may put a "cgit" path component into the name,
            // but several CGit pages can live on one host, so it stays.
            let full_name: CleanPath = [root.host(), root.path(), name.as_str()]
                .into_iter()
                .collect();
            let mut settings = GitSettings::default();
            settings.set("zoekt.web-url", target.web_url.clone());
            settings.set("zoekt.web-url-type", target.web_url_type.to_owned());
            settings.set("zoekt.name", full_name.as_str().to_owned());
            let outcome = BareRepo::clone_from_url(
                self.dest.path(),
                &full_name,
                &CloneUrl::from(target.clone_url.clone()),
                &settings,
            )
            .await?;
            if let CloneOutcome::Cloned(dest) | CloneOutcome::Reconfigured(dest) = outcome {
                println!("{}", dest.dir());
            }
        }
        Ok(())
    }
}

impl HostType {
    async fn crawl(
        self,
        http: &reqwest::Client,
        root: &zoekt_index::GoUrl,
        filter: &Filter,
    ) -> Result<HashMap<String, CrawlTarget>, GitilesError> {
        match self {
            HostType::Gitiles => HostType::crawl_gitiles(http, root, filter).await,
            HostType::Cgit => HostType::crawl_cgit(http, root, filter).await,
        }
    }

    /// Go getGitilesRepos: the `?format=JSON` project listing (the HTTP
    /// status is not checked), minus All-Users and All-Projects.
    async fn crawl_gitiles(
        http: &reqwest::Client,
        root: &zoekt_index::GoUrl,
        filter: &Filter,
    ) -> Result<HashMap<String, CrawlTarget>, GitilesError> {
        let listing = root.clone().with_raw_query("format=JSON".to_owned());
        let response = http
            .get(listing.to_string())
            .send()
            .await
            .map_err(GitilesError::Request)?;
        let content = response.bytes().await.map_err(GitilesError::Request)?;
        let content = content.strip_prefix(XSS_TAG).unwrap_or(&content[..]);
        let projects: HashMap<String, GitilesProject> =
            zoekt_index::go_json::from_slice(content).map_err(GitilesError::Parse)?;

        let mut result = HashMap::new();
        for (key, project) in projects {
            if key == "All-Users" || key == "All-Projects" {
                continue;
            }
            if filter.include(&key) == Admission::Rejected {
                continue;
            }
            let web_path: CleanPath = [root.path(), project.name.as_str()].into_iter().collect();
            let web = root.clone().with_path(web_path.as_str().to_owned());
            result.insert(
                key,
                CrawlTarget {
                    clone_url: project.clone_url,
                    web_url: web.to_string(),
                    web_url_type: "gitiles",
                },
            );
        }
        Ok(result)
    }

    /// Go getCGitRepos: repository links scraped from the index page, then
    /// each repository page fetched for its clone URL (failures are logged
    /// and leave the clone URL empty).
    async fn crawl_cgit(
        http: &reqwest::Client,
        root: &zoekt_index::GoUrl,
        filter: &Filter,
    ) -> Result<HashMap<String, CrawlTarget>, GitilesError> {
        let index = CgitPage::fetch(http, root).await?;
        let mut pages = HashMap::new();
        for (title, href) in index.repo_entries() {
            let name = title
                .strip_suffix(".git")
                .unwrap_or(title.as_str())
                .to_owned();
            if filter.include(&name) == Admission::Rejected {
                continue;
            }
            let web = match root.parse_relative(&href) {
                Ok(web) => web,
                Err(error) => {
                    tracing::warn!(%error, "ignoring u.Parse({href:?})");
                    continue;
                }
            };
            pages.insert(
                name,
                CrawlTarget {
                    clone_url: String::new(),
                    web_url: web.to_string(),
                    web_url_type: "cgit",
                },
            );
        }

        for target in pages.values_mut() {
            let web = target
                .web_url
                .parse::<zoekt_index::GoUrl>()
                .unwrap_or_default();
            let page = match CgitPage::fetch(http, &web).await {
                Ok(page) => page,
                Err(error) => {
                    tracing::warn!(%error, "ignoring cgitCloneURL({})", target.web_url);
                    continue;
                }
            };
            let href = match page.clone_link() {
                CloneLink::Found(href) => href,
                CloneLink::Missing => {
                    return Err(GitilesError::NoCloneLink {
                        page: target.web_url.clone(),
                    });
                }
            };
            match href.parse::<zoekt_index::GoUrl>() {
                Ok(clone_url) => target.clone_url = clone_url.to_string(),
                Err(error) => {
                    tracing::warn!(%error, "ignoring cgitCloneURL({})", target.web_url);
                }
            }
        }
        Ok(pages)
    }
}

impl CgitPage {
    /// Go normalizedGet: GET, status 200 required, newlines replaced by
    /// spaces.
    async fn fetch(
        http: &reqwest::Client,
        url: &zoekt_index::GoUrl,
    ) -> Result<CgitPage, GitilesError> {
        let response = http
            .get(url.to_string())
            .send()
            .await
            .map_err(GitilesError::Request)?;
        let status = response.status();
        if status != reqwest::StatusCode::OK {
            return Err(GitilesError::Status(status));
        }
        let body = response.bytes().await.map_err(GitilesError::Request)?;
        Ok(CgitPage(String::from_utf8_lossy(&body).replace('\n', " ")))
    }

    /// (title, href) of every repository entry on an index page.
    fn repo_entries(&self) -> Vec<(String, String)> {
        CGIT_REPO_ENTRY
            .captures_iter(&self.0)
            .map(|captures| {
                let group = |index: usize| {
                    captures
                        .get(index)
                        .map_or_else(String::new, |m| m.as_str().to_owned())
                };
                (group(1), group(2))
            })
            .collect()
    }

    /// The first `vcs-git` link of a repository page.
    fn clone_link(&self) -> CloneLink<'_> {
        match CGIT_CLONE_URL
            .captures(&self.0)
            .and_then(|captures| captures.get(1))
        {
            Some(href) => CloneLink::Found(href.as_str()),
            None => CloneLink::Missing,
        }
    }
}

impl FromStr for HostType {
    type Err = String;

    fn from_str(host_type: &str) -> Result<HostType, String> {
        match host_type {
            "gitiles" => Ok(HostType::Gitiles),
            "cgit" => Ok(HostType::Cgit),
            _ => Err(format!("unknown host type {host_type:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cgit_clone_link_is_the_first_vcs_git_href() {
        let page = CgitPage(
            "<link rel='vcs-git' href='https://a/x.git' title='x'/> <link rel=\"vcs-git\" href=\"git://b/x\"/>".to_owned(),
        );
        assert_eq!(page.clone_link(), CloneLink::Found("https://a/x.git"));
        assert_eq!(
            CgitPage("<html>none</html>".to_owned()).clone_link(),
            CloneLink::Missing
        );
    }

    #[test]
    fn cgit_index_lists_repo_entries() {
        let page = CgitPage(
            "<td class='sublevel-repo'><a title='x.git' href='/cgit/x.git/'>x</a></td> <td class='sublevel-repo'><a title='y' href='y/'>y</a></td>".to_owned(),
        );
        assert_eq!(
            page.repo_entries(),
            [
                ("x.git".to_owned(), "/cgit/x.git/".to_owned()),
                ("y".to_owned(), "y/".to_owned())
            ]
        );
    }
}
