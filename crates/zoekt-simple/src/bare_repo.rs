use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::file_content::FileContent;

/// A path inside a repository's tree, e.g. `src/main.rs`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RepoFilePath(String);

/// A bare git repository under the repos directory. Each operation opens it
/// afresh, as Go calls git.PlainOpen per operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BareRepo {
    dir: zoekt_git::GitDir,
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Debug, thiserror::Error)]
pub enum BareRepoError {
    #[error("repository {} does not exist", .0.display())]
    RepositoryMissing(PathBuf),
    #[error("open repository {}", .path.display())]
    Open { path: PathBuf, source: BoxError },
    #[error("HEAD reference not found")]
    HeadUnborn,
    #[error("resolve HEAD")]
    Head(#[source] BoxError),
    #[error("read commit")]
    Commit(#[source] BoxError),
    #[error("read tree")]
    Tree(#[source] BoxError),
    #[error("file {0} not found")]
    FileNotFound(RepoFilePath),
    #[error("look up file {path}")]
    Lookup {
        path: RepoFilePath,
        source: BoxError,
    },
    #[error(transparent)]
    Contents(BoxError),
    #[error(transparent)]
    References(BoxError),
}

const BRANCH_PREFIX: &str = "refs/heads/";
const TAG_PREFIX: &str = "refs/tags/";

impl BareRepo {
    pub(crate) fn at(dir: zoekt_git::GitDir) -> BareRepo {
        BareRepo { dir }
    }

    pub(crate) fn dir(&self) -> &zoekt_git::GitDir {
        &self.dir
    }

    /// Go readFileFromRepo: the file's blob at HEAD. Directories and
    /// submodules are "not found", as go-git's Tree.File reports them.
    pub(crate) fn head_file(&self, path: &RepoFilePath) -> Result<FileContent, BareRepoError> {
        let repo = self.open()?;
        let mut head = repo.head().map_err(|err| BareRepoError::Head(err.into()))?;
        if head.is_unborn() {
            return Err(BareRepoError::HeadUnborn);
        }
        let commit = head
            .peel_to_commit()
            .map_err(|err| BareRepoError::Commit(err.into()))?;
        let tree = commit
            .tree()
            .map_err(|err| BareRepoError::Tree(err.into()))?;
        let entry = tree
            .lookup_entry_by_path(Path::new(path.as_str()))
            .map_err(|err| BareRepoError::Lookup {
                path: path.clone(),
                source: err.into(),
            })?;
        match entry {
            Some(entry) if entry.mode().is_blob_or_symlink() => {
                let object = entry
                    .object()
                    .map_err(|err| BareRepoError::Contents(err.into()))?;
                Ok(FileContent::from(object.data.clone()))
            }
            _ => Err(BareRepoError::FileNotFound(path.clone())),
        }
    }

    /// The short names of all branches and tags, in go-git's References()
    /// order: loose refs from a sorted depth-first walk of refs/, then
    /// packed refs not already seen.
    pub(crate) fn branches_and_tags(&self) -> Result<Vec<zoekt_index::BranchName>, BareRepoError> {
        self.open()?;
        let root = self.dir.as_path();
        let mut seen: HashSet<String> = HashSet::new();
        let mut refs: Vec<String> = Vec::new();

        // Depth-first, entries of each directory in name order.
        let mut pending: Vec<(String, bool)> = vec![("refs".to_owned(), true)];
        while let Some((name, is_dir)) = pending.pop() {
            let path = root.join(&name);
            if is_dir {
                let entries = match std::fs::read_dir(&path) {
                    Ok(entries) => entries,
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(err) => return Err(BareRepoError::References(err.into())),
                };
                let mut children: Vec<(String, bool)> = Vec::new();
                for entry in entries {
                    let entry = entry.map_err(|err| BareRepoError::References(err.into()))?;
                    let file_type = entry
                        .file_type()
                        .map_err(|err| BareRepoError::References(err.into()))?;
                    let child = format!("{name}/{}", entry.file_name().to_string_lossy());
                    children.push((child, file_type.is_dir()));
                }
                children.sort();
                pending.extend(children.into_iter().rev());
                continue;
            }
            let content = match std::fs::read(&path) {
                Ok(content) => content,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(err) => return Err(BareRepoError::References(err.into())),
            };
            if content.is_empty() {
                return Err(BareRepoError::References(
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("reference file {name} is empty"),
                    )
                    .into(),
                ));
            }
            if seen.insert(name.clone()) {
                refs.push(name);
            }
        }

        match std::fs::read_to_string(root.join("packed-refs")) {
            Ok(packed) => {
                for line in packed.lines() {
                    if line.is_empty() || line.starts_with('#') || line.starts_with('^') {
                        continue;
                    }
                    let fields: Vec<&str> = line.split(' ').collect();
                    let [_, name] = fields.as_slice() else {
                        return Err(BareRepoError::References(
                            std::io::Error::new(
                                std::io::ErrorKind::InvalidData,
                                "malformed packed-refs line",
                            )
                            .into(),
                        ));
                    };
                    if seen.insert((*name).to_owned()) {
                        refs.push((*name).to_owned());
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(BareRepoError::References(err.into())),
        }

        Ok(refs
            .iter()
            .filter_map(|name| {
                name.strip_prefix(BRANCH_PREFIX)
                    .or_else(|| name.strip_prefix(TAG_PREFIX))
            })
            .map(|short| zoekt_index::BranchName(short.to_owned()))
            .collect())
    }

    /// Go git.PlainOpen: a missing directory is "repository does not exist".
    fn open(&self) -> Result<gix::Repository, BareRepoError> {
        let path = self.dir.as_path();
        if !path.exists() {
            return Err(BareRepoError::RepositoryMissing(path.to_path_buf()));
        }
        gix::open(path).map_err(|err| BareRepoError::Open {
            path: path.to_path_buf(),
            source: err.into(),
        })
    }
}

impl RepoFilePath {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for RepoFilePath {
    fn from(path: String) -> RepoFilePath {
        RepoFilePath(path)
    }
}

impl std::fmt::Display for RepoFilePath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
