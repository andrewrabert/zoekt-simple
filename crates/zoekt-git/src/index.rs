use std::{
    collections::{BTreeMap, HashMap},
    rc::Rc,
};

use bstr::BString;
use gix::ObjectId;
use zoekt_index::{
    BranchName, BuildError, BuildOptions, Builder, CommitId, GoUrl, IndexState, Repository,
    SubRepoPath,
};

use crate::{
    catfile::{CatfileDocumentError, CatfileReader, MainRepoBlobs},
    config::{InvalidConfig, RepoConfig, ZoektConfig},
    description::RepoDescription,
    git_dir::GitDir,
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
        let mut description = RepoDescription::new(&self.repo_dir);
        let repo = Rc::new(GitRepo::open(self.repo_dir.as_path()).map_err(IndexGitError::Open)?);

        match ZoektConfig::read(&repo).map_err(IndexGitError::Config)? {
            RepoConfig::Loaded(config) => description.apply_config(*config),
            RepoConfig::Unreadable(error) => {
                tracing::warn!(path = %self.repo_dir, %error, "reading git config failed");
            }
        }

        for branch in &self.branches {
            match repo.resolve(branch) {
                Ok(commit) => description.add_branch(branch.clone(), &commit),
                Err(ResolveError::NotFound) => {}
                Err(source) => {
                    return Err(IndexGitError::Commit {
                        branch: branch.clone(),
                        source,
                    });
                }
            }
        }

        if self.build.index_state(description.repository()) == IndexState::Equal {
            return Ok(());
        }

        // Go parses the description's URL and uses nil when that fails.
        let url = match description.repository().url.0.parse::<GoUrl>() {
            Ok(url) => BaseUrl::Known(Box::new(url)),
            Err(_) => BaseUrl::Unknown,
        };
        let collected = self.collect(&repo, url)?;
        let sub_repositories = collected.sub_repositories(&description);

        let mut builder =
            Builder::new(&self.build, description.into_repository(), sub_repositories)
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
        main: &RepoDescription,
    ) -> BTreeMap<SubRepoPath, Repository> {
        let mut keys: Vec<(&FileKey, &BlobLocation)> = self.files.iter().collect();
        keys.sort_by_key(|(left, _)| *left);
        let by_path: BTreeMap<&TreePath, &BlobLocation> = keys
            .into_iter()
            .map(|(key, location)| (&key.sub_repo_path, location))
            .collect();

        let mut descriptions: Vec<(&TreePath, RepoDescription)> = by_path
            .into_iter()
            .map(|(path, location)| {
                let description = if path.as_bytes().is_empty() {
                    main.clone()
                } else {
                    RepoDescription::submodule(path, &location.source.url)
                };
                (path, description)
            })
            .collect();

        for branch in &main.repository().branches {
            for (path, description) in &mut descriptions {
                let version = self
                    .versions
                    .get(&branch.name)
                    .and_then(|versions| versions.get(*path))
                    .map_or_else(|| ZERO_VERSION.to_owned(), ObjectId::to_string);
                description.add_branch_version(branch.name.clone(), CommitId(version));
            }
        }

        descriptions
            .into_iter()
            .map(|(path, description)| (SubRepoPath::from(path), description.into_repository()))
            .collect()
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
