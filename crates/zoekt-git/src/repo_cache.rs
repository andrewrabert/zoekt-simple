use std::{collections::HashMap, ffi::OsStr, os::unix::ffi::OsStrExt, path::PathBuf, rc::Rc};

use bstr::BString;

use crate::{
    repo::{GitRepo, OpenError},
    tree_path::TreePath,
};

/// The directory holding bare clones of submodule repositories, laid out by
/// URL as "<host>/<path>.git".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoCacheDir(PathBuf);

/// The submodule repositories opened so far, keyed by their URL-derived path.
#[derive(Debug)]
pub(crate) struct RepoCache {
    dir: RepoCacheDir,
    repos: HashMap<String, Rc<GitRepo>>,
}

impl From<PathBuf> for RepoCacheDir {
    fn from(dir: PathBuf) -> RepoCacheDir {
        RepoCacheDir(dir)
    }
}

impl RepoCache {
    pub(crate) fn new(dir: RepoCacheDir) -> RepoCache {
        RepoCache {
            dir,
            repos: HashMap::new(),
        }
    }

    /// Opens the cached repository for `url` (Go `RepoCache.Open`). The key is
    /// `filepath.Join(host, path)` with a ".git" suffix; a repository is kept
    /// only once it opened successfully.
    pub(crate) fn open(&mut self, url: &zoekt_index::GoUrl) -> Result<Rc<GitRepo>, OpenError> {
        let joined = TreePath::from(BString::from(url.host()))
            .join(&TreePath::from(BString::from(url.path())));
        let mut key = joined.as_bytes().to_vec();
        if !key.ends_with(b".git") {
            key.extend_from_slice(b".git");
        }
        let key_text = String::from_utf8_lossy(&key).into_owned();
        if let Some(repo) = self.repos.get(&key_text) {
            return Ok(Rc::clone(repo));
        }

        let base = TreePath::from(BString::from(self.dir.0.as_os_str().as_bytes()));
        let dir = base.join(&TreePath::from(BString::from(key)));
        let repo = Rc::new(GitRepo::open(&PathBuf::from(OsStr::from_bytes(
            dir.as_bytes(),
        )))?);
        self.repos.insert(key_text, Rc::clone(&repo));
        Ok(repo)
    }
}
