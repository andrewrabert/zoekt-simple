use std::{
    collections::{BTreeMap, HashMap},
    rc::Rc,
};

use bstr::BString;
use gix::ObjectId;
use zoekt_index::{
    BranchName, BuildError, BuildOptions, Builder, CommitId, GoUrl, IndexState, RepoName,
    RepoSource, RepoUrl, Repository, RepositoryBranch, SubRepoPath,
};

use crate::{
    catfile::{CatfileDocumentError, CatfileReader, MainRepoBlobs},
    config::{InvalidConfig, MissingName, RepoConfig, ZoektConfig},
    git_dir::GitDir,
    hosting::{self, WebTemplates},
    repo::{GitRepo, ObjectError, OpenError, ResolveError},
    repo_cache::{RepoCache, RepoCacheDir},
    submodule::BaseUrl,
    tree_path::TreePath,
    walk::{BlobLocation, CollectError, FileKey, RepoWalker, Source},
};

/// The version recorded for a sub-repository a branch does not reach (Go's
/// zero `plumbing.Hash`).
const ZERO_VERSION: &str = "0000000000000000000000000000000000000000";

/// What to index: the repository, where submodule repositories are cached,
/// how to build shards and which branches to include (Go `gitindex.Options`
/// as zoekt-simple fills it: incremental, missing branches allowed,
/// submodules followed through the cache, branch prefix "refs/heads/").
#[derive(Debug, Clone)]
pub struct GitIndexOptions {
    pub repo_dir: GitDir,
    pub repo_cache_dir: RepoCacheDir,
    pub build: BuildOptions,
    pub branches: Vec<BranchName>,
}

#[derive(Debug, thiserror::Error)]
pub enum IndexGitError {
    #[error("open repository")]
    Open(#[source] OpenError),
    #[error("resolve branch {:?}", .branch.0)]
    Commit {
        branch: BranchName,
        source: ResolveError,
    },
    #[error("prepare build")]
    Prepare(#[from] PrepareError),
    #[error("apply repository config")]
    Config(#[source] InvalidConfig),
    #[error(transparent)]
    MissingName(MissingName),
    #[error("create index builder")]
    NewBuilder(#[source] BuildError),
    #[error("start git cat-file")]
    StartCatfile(#[source] std::io::Error),
    #[error(transparent)]
    Catfile(#[from] CatfileDocumentError),
    #[error(transparent)]
    Blob(gix::Error),
    #[error("add document {name:?}")]
    Add { name: BString, source: BuildError },
    #[error(transparent)]
    Finish(BuildError),
}

#[derive(Debug, thiserror::Error)]
pub enum PrepareError {
    #[error("resolve commit")]
    Commit(#[source] ResolveError),
    #[error("read commit tree")]
    Tree(#[source] ObjectError),
    #[error("collect files")]
    Collect(#[source] CollectError),
}

/// The files of every branch, and the submodule commits each branch reaches.
#[derive(Debug)]
pub(crate) struct CollectedFiles {
    files: HashMap<FileKey, BlobLocation>,
    versions: HashMap<BranchName, BTreeMap<TreePath, ObjectId>>,
}

/// The files in the order they are added to the builder: the main
/// repository's blobs read through git cat-file first, then the rest.
#[derive(Debug)]
pub(crate) struct OrderedFiles<'a> {
    pub(crate) cat_file: Vec<(&'a FileKey, &'a BlobLocation)>,
    pub(crate) gix: Vec<(&'a FileKey, &'a BlobLocation)>,
}

impl GitIndexOptions {
    /// Indexes the repository (Go `IndexGitRepo`). Nothing is written when
    /// the existing shards already match; on any error the build is dropped
    /// and nothing is published.
    pub fn index(&self) -> Result<(), IndexGitError> {
        let repo = Rc::new(GitRepo::open(self.repo_dir.as_path()).map_err(IndexGitError::Open)?);

        // Without a readable config nothing names the repository.
        let config = match ZoektConfig::read(&repo).map_err(IndexGitError::Config)? {
            RepoConfig::Loaded(config) => *config,
            RepoConfig::Unreadable(error) => {
                tracing::warn!(path = %self.repo_dir, %error, "reading git config failed");
                return Err(IndexGitError::MissingName(MissingName));
            }
        };
        let mut repository = config
            .into_repository(RepoSource(self.repo_dir.to_string()))
            .map_err(IndexGitError::MissingName)?;

        for branch in &self.branches {
            match repo.resolve(branch) {
                Ok(commit) => {
                    repository.branches.push(RepositoryBranch {
                        name: branch.clone(),
                        version: CommitId(commit.id.to_string()),
                    });
                    if commit.committed > repository.latest_commit_date {
                        repository.latest_commit_date = commit.committed;
                    }
                }
                Err(ResolveError::NotFound) => {}
                Err(source) => {
                    return Err(IndexGitError::Commit {
                        branch: branch.clone(),
                        source,
                    });
                }
            }
        }

        if self.build.index_state(&repository) == IndexState::Equal {
            return Ok(());
        }

        // Go parses the description's URL and uses nil when that fails.
        let url = match repository.url.0.parse::<GoUrl>() {
            Ok(url) => BaseUrl::Known(Box::new(url)),
            Err(_) => BaseUrl::Unknown,
        };
        let collected = self.collect(&repo, url)?;
        let sub_repositories = collected
            .sub_repositories(&repository)
            .map_err(IndexGitError::MissingName)?;

        let mut builder = Builder::new(&self.build, repository, sub_repositories)
            .map_err(IndexGitError::NewBuilder)?;

        let ordered = collected.ordered(MainRepoBlobs::select(&self.repo_dir));
        tracing::info!(
            count = collected.files.len(),
            catfile_count = ordered.cat_file.len(),
            gix_count = ordered.gix.len(),
            "attempting to index files"
        );

        if !ordered.cat_file.is_empty() {
            let ids = ordered.cat_file.iter().map(|(key, _)| key.id).collect();
            let mut reader =
                CatfileReader::new(&self.repo_dir, ids).map_err(IndexGitError::StartCatfile)?;
            for (key, location) in &ordered.cat_file {
                let document = reader.document(key, location)?;
                builder.add(document).map_err(|source| IndexGitError::Add {
                    name: BString::from(key.full_path().as_bytes()),
                    source,
                })?;
            }
            if reader.missing() > 0 {
                tracing::info!(
                    count = reader.missing(),
                    path = %self.repo_dir,
                    "skipped files with missing git objects"
                );
            }
        }

        for (key, location) in &ordered.gix {
            let document = location.document(key).map_err(IndexGitError::Blob)?;
            builder.add(document).map_err(|source| IndexGitError::Add {
                name: BString::from(key.full_path().as_bytes()),
                source,
            })?;
        }

        builder.finish().map_err(IndexGitError::Finish)
    }

    /// Collects the files of every branch (Go `prepareNormalBuild`).
    /// Branches that do not resolve are skipped.
    fn collect(&self, repo: &Rc<GitRepo>, url: BaseUrl) -> Result<CollectedFiles, PrepareError> {
        let mut cache = RepoCache::new(self.repo_cache_dir.clone());
        let source = Rc::new(Source {
            repo: Rc::clone(repo),
            url,
        });
        let mut walker = RepoWalker::new(source, &mut cache);
        let mut versions = HashMap::new();
        for branch in &self.branches {
            let commit = match repo.resolve(branch) {
                Ok(commit) => commit,
                Err(ResolveError::NotFound) => continue,
                Err(error) => return Err(PrepareError::Commit(error)),
            };
            let tree = repo.tree(&commit).map_err(PrepareError::Tree)?;
            let branch_versions = walker
                .collect_files(&tree, branch)
                .map_err(PrepareError::Collect)?;
            versions.insert(branch.clone(), branch_versions);
        }
        Ok(CollectedFiles {
            files: walker.into_files(),
            versions,
        })
    }
}

impl CollectedFiles {
    /// The description of every sub-repository files came from, "" being
    /// the main repository, each with a version per indexed branch. Where Go
    /// picks one of several locations for a path in map order, the last in
    /// key order wins.
    pub(crate) fn sub_repositories(
        &self,
        main: &Repository,
    ) -> Result<BTreeMap<SubRepoPath, Repository>, MissingName> {
        let mut keys: Vec<(&FileKey, &BlobLocation)> = self.files.iter().collect();
        keys.sort_by_key(|(left, _)| *left);
        let by_path: BTreeMap<&TreePath, &BlobLocation> = keys
            .into_iter()
            .map(|(key, location)| (&key.sub_repo_path, location))
            .collect();

        let mut repositories: Vec<(&TreePath, Repository)> = by_path
            .into_iter()
            .map(|(path, location)| {
                if path.as_bytes().is_empty() {
                    return Ok((path, main.clone()));
                }
                // A sub-repository: the templates of its origin URL when they
                // can be derived, and its path as name when nothing else
                // names it.
                let url = &location.source.url;
                let mut templates = WebTemplates {
                    url: RepoUrl(match url {
                        BaseUrl::Known(url) => url.to_string(),
                        BaseUrl::Unknown => String::new(),
                    }),
                    ..WebTemplates::default()
                };
                let mut name = None;
                if let BaseUrl::Known(url) = url
                    && !templates.url.0.is_empty()
                {
                    let (origin_name, origin_templates) = hosting::origin(url);
                    name = origin_name;
                    match origin_templates {
                        Ok(origin_templates) => templates = origin_templates,
                        Err(error) => tracing::warn!(
                            path = %path,
                            url = %templates.url.0,
                            %error,
                            "setting templates from origin failed"
                        ),
                    }
                }
                let name = match name {
                    Some(name) => name,
                    None => RepoName::try_from(path.to_string()).map_err(|_| MissingName)?,
                };
                let mut repository = Repository::new(name);
                repository.url = templates.url;
                repository.commit_url_template = templates.commit;
                repository.file_url_template = templates.file;
                repository.line_fragment_template = templates.line;
                Ok((path, repository))
            })
            .collect::<Result<_, MissingName>>()?;

        for branch in &main.branches {
            for (path, repository) in &mut repositories {
                let version = self
                    .versions
                    .get(&branch.name)
                    .and_then(|versions| versions.get(*path))
                    .map_or_else(|| ZERO_VERSION.to_owned(), ObjectId::to_string);
                repository.branches.push(RepositoryBranch {
                    name: branch.name.clone(),
                    version: CommitId(version),
                });
            }
        }

        Ok(repositories
            .into_iter()
            .map(|(path, repository)| (SubRepoPath::from(path), repository))
            .collect())
    }

    /// The files sorted by full path, then key; with `MainRepoBlobs::CatFile`
    /// the main repository's files are read through git cat-file.
    pub(crate) fn ordered(&self, main: MainRepoBlobs) -> OrderedFiles<'_> {
        let mut files: Vec<(TreePath, &FileKey, &BlobLocation)> = self
            .files
            .iter()
            .map(|(key, location)| (key.full_path(), key, location))
            .collect();
        files.sort_by(|(left_path, left_key, _), (right_path, right_key, _)| {
            left_path
                .cmp(right_path)
                .then_with(|| left_key.cmp(right_key))
        });

        let mut ordered = OrderedFiles {
            cat_file: Vec::new(),
            gix: Vec::new(),
        };
        for (_, key, location) in files {
            if main == MainRepoBlobs::CatFile && key.sub_repo_path.as_bytes().is_empty() {
                ordered.cat_file.push((key, location));
            } else {
                ordered.gix.push((key, location));
            }
        }
        ordered
    }
}

#[cfg(test)]
mod tests {
    use std::{num::NonZeroUsize, path::Path};

    use zoekt_index::{CtagsLocation, IndexDir, Parallelism, RepoName, RepositoryBranch};

    use super::*;
    use crate::repo::tests::{Fixture, Mode};

    fn branch(name: &str) -> BranchName {
        BranchName(name.to_owned())
    }

    fn tree_path(text: &str) -> TreePath {
        TreePath::from(BString::from(text))
    }

    fn options(repo_dir: &Path, cache_dir: &Path, branches: &[&str]) -> GitIndexOptions {
        GitIndexOptions {
            repo_dir: GitDir::from(repo_dir.to_path_buf()),
            repo_cache_dir: RepoCacheDir::from(cache_dir.to_path_buf()),
            build: BuildOptions {
                index_dir: IndexDir::from(cache_dir.to_path_buf()),
                parallelism: Parallelism::from(NonZeroUsize::MIN),
                ctags: CtagsLocation::NotFound,
            },
            branches: branches.iter().map(|name| branch(name)).collect(),
        }
    }

    fn base_url(text: &str) -> BaseUrl {
        BaseUrl::Known(Box::new(text.parse().expect("the URL parses")))
    }

    /// A superproject at `repo_dir` with branch main (a.txt, b.txt and
    /// submodule lib) and branch dev (a.txt only); the lib clone lives in
    /// `cache_dir`. Returns the commits of main, dev and lib.
    fn superproject(repo_dir: &Path, cache_dir: &Path) -> (ObjectId, ObjectId, ObjectId) {
        let lib = Fixture::init(&cache_dir.join("example.com/lib.git"));
        let lib_commit = lib.commit(lib.tree(&[(Mode::Blob, "lib.txt", lib.blob(b"lib"))]), 1, 0);
        let fixture = Fixture::init(repo_dir);
        let a = fixture.blob(b"a");
        let main = fixture.commit(
            fixture.tree(&[
                (
                    Mode::Blob,
                    ".gitmodules",
                    fixture.blob(b"[submodule \"lib\"]\n\tpath = lib\n\turl = ../lib.git\n"),
                ),
                (Mode::Blob, "a.txt", a),
                (Mode::Blob, "b.txt", fixture.blob(b"b")),
                (Mode::Commit, "lib", lib_commit),
            ]),
            2,
            0,
        );
        let dev = fixture.commit(fixture.tree(&[(Mode::Blob, "a.txt", a)]), 1, 0);
        fixture.set_ref("refs/heads/main", main);
        fixture.set_ref("refs/heads/dev", dev);
        (main, dev, lib_commit)
    }

    #[test]
    fn collects_every_resolvable_branch_and_skips_missing_ones() {
        let repo_dir = tempfile::tempdir().expect("tempdir");
        let cache_dir = tempfile::tempdir().expect("tempdir");
        let (_, _, lib_commit) = superproject(repo_dir.path(), cache_dir.path());
        let options = options(repo_dir.path(), cache_dir.path(), &["main", "dev", "gone"]);
        let repo = Rc::new(GitRepo::open(repo_dir.path()).expect("open repository"));
        let collected = options
            .collect(&repo, base_url("https://example.com/super"))
            .expect("collect files");
        let mut files: Vec<(String, Vec<String>)> = collected
            .files
            .iter()
            .map(|(key, location)| {
                (
                    key.full_path().to_string(),
                    location
                        .branches
                        .iter()
                        .map(|branch| branch.0.clone())
                        .collect(),
                )
            })
            .collect();
        files.sort();
        assert_eq!(
            files,
            vec![
                (".gitmodules".to_owned(), vec!["main".to_owned()]),
                (
                    "a.txt".to_owned(),
                    vec!["main".to_owned(), "dev".to_owned()]
                ),
                ("b.txt".to_owned(), vec!["main".to_owned()]),
                ("lib/lib.txt".to_owned(), vec!["main".to_owned()]),
            ]
        );
        assert_eq!(
            collected.versions,
            HashMap::from([
                (
                    branch("main"),
                    BTreeMap::from([(tree_path("lib"), lib_commit)])
                ),
                (branch("dev"), BTreeMap::new()),
            ])
        );
    }

    #[test]
    fn malformed_branch_name_fails_collection() {
        let repo_dir = tempfile::tempdir().expect("tempdir");
        let cache_dir = tempfile::tempdir().expect("tempdir");
        superproject(repo_dir.path(), cache_dir.path());
        let options = options(repo_dir.path(), cache_dir.path(), &["bad@name"]);
        let repo = Rc::new(GitRepo::open(repo_dir.path()).expect("open repository"));
        assert!(matches!(
            options.collect(&repo, BaseUrl::Unknown),
            Err(PrepareError::Commit(ResolveError::InvalidRevision(_)))
        ));
    }

    #[test]
    fn undecodable_root_tree_fails_collection() {
        let repo_dir = tempfile::tempdir().expect("tempdir");
        let cache_dir = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(repo_dir.path());
        let broken = fixture.raw_tree(b"100644 no-nul");
        fixture.set_ref("refs/heads/main", fixture.commit(broken, 1, 0));
        let options = options(repo_dir.path(), cache_dir.path(), &["main"]);
        let repo = Rc::new(GitRepo::open(repo_dir.path()).expect("open repository"));
        assert!(matches!(
            options.collect(&repo, BaseUrl::Unknown),
            Err(PrepareError::Tree(ObjectError::Malformed(_)))
        ));
    }

    #[test]
    fn sub_repositories_carry_a_version_per_indexed_branch() {
        let repo_dir = tempfile::tempdir().expect("tempdir");
        let cache_dir = tempfile::tempdir().expect("tempdir");
        let (main, dev, lib_commit) = superproject(repo_dir.path(), cache_dir.path());
        let config_path = repo_dir.path().join("config");
        let mut config = std::fs::read_to_string(&config_path).expect("read config");
        config.push_str("[zoekt]\n\tname = example.com/super\n");
        std::fs::write(&config_path, config).expect("write config");
        let options = options(repo_dir.path(), cache_dir.path(), &["main", "dev"]);
        let repo = Rc::new(GitRepo::open(repo_dir.path()).expect("open repository"));
        let collected = options
            .collect(&repo, base_url("https://example.com/super"))
            .expect("collect files");
        let mut main_repository = match ZoektConfig::read(&repo).expect("the config is valid") {
            RepoConfig::Loaded(config) => config
                .into_repository(RepoSource(options.repo_dir.to_string()))
                .expect("named"),
            RepoConfig::Unreadable(error) => panic!("config unreadable: {error}"),
        };
        for (name, id) in [("main", main), ("dev", dev)] {
            main_repository.branches.push(RepositoryBranch {
                name: branch(name),
                version: CommitId(id.to_string()),
            });
        }

        let sub_repositories = collected
            .sub_repositories(&main_repository)
            .expect("every sub-repository is named");
        assert_eq!(
            sub_repositories.keys().cloned().collect::<Vec<_>>(),
            vec![SubRepoPath(String::new()), SubRepoPath("lib".to_owned())]
        );
        let lib = &sub_repositories[&SubRepoPath("lib".to_owned())];
        assert_eq!(
            lib.name,
            RepoName::try_from("example.com/lib".to_owned()).unwrap()
        );
        assert_eq!(lib.url.0, "https://example.com/lib.git");
        assert_eq!(
            lib.branches.iter().cloned().collect::<Vec<_>>(),
            vec![
                RepositoryBranch {
                    name: branch("main"),
                    version: CommitId(lib_commit.to_string()),
                },
                RepositoryBranch {
                    name: branch("dev"),
                    version: CommitId(ZERO_VERSION.to_owned()),
                },
            ]
        );
        let top = &sub_repositories[&SubRepoPath(String::new())];
        assert_eq!(top.source, main_repository.source);
    }

    #[test]
    fn files_are_ordered_by_full_path_and_split_by_reader() {
        let repo_dir = tempfile::tempdir().expect("tempdir");
        let cache_dir = tempfile::tempdir().expect("tempdir");
        superproject(repo_dir.path(), cache_dir.path());
        let options = options(repo_dir.path(), cache_dir.path(), &["main"]);
        let repo = Rc::new(GitRepo::open(repo_dir.path()).expect("open repository"));
        let collected = options
            .collect(&repo, base_url("https://example.com/super"))
            .expect("collect files");
        let paths = |files: &[(&FileKey, &BlobLocation)]| -> Vec<String> {
            files
                .iter()
                .map(|(key, _)| key.full_path().to_string())
                .collect()
        };

        let cat_file = collected.ordered(MainRepoBlobs::CatFile);
        assert_eq!(
            paths(&cat_file.cat_file),
            vec![".gitmodules", "a.txt", "b.txt"]
        );
        assert_eq!(paths(&cat_file.gix), vec!["lib/lib.txt"]);

        let gix = collected.ordered(MainRepoBlobs::Gix);
        assert!(gix.cat_file.is_empty());
        assert_eq!(gix.gix.len(), 4);
        assert_eq!(
            paths(&gix.gix),
            vec![".gitmodules", "a.txt", "b.txt", "lib/lib.txt"]
        );
    }
}
