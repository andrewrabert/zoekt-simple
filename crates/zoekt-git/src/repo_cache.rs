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

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn url(text: &str) -> zoekt_index::GoUrl {
        text.parse().expect("the URL parses")
    }

    fn canonical(path: &Path) -> PathBuf {
        path.canonicalize().expect("canonical path")
    }

    #[test]
    fn opens_the_clone_at_host_and_path_with_git_suffix() {
        let cache_dir = tempfile::tempdir().expect("tempdir");
        let clone = cache_dir.path().join("example.com/org/lib.git");
        gix::init_bare(&clone).expect("init bare repository");
        let mut cache = RepoCache::new(RepoCacheDir::from(cache_dir.path().to_path_buf()));
        let repo = cache
            .open(&url("https://example.com/org/lib"))
            .expect("the clone opens");
        assert_eq!(canonical(repo.git_dir()), canonical(&clone));
    }

    #[test]
    fn url_ending_in_dot_git_is_not_suffixed_twice() {
        let cache_dir = tempfile::tempdir().expect("tempdir");
        let clone = cache_dir.path().join("example.com/lib.git");
        gix::init_bare(&clone).expect("init bare repository");
        let mut cache = RepoCache::new(RepoCacheDir::from(cache_dir.path().to_path_buf()));
        let repo = cache
            .open(&url("ssh://git@example.com/lib.git"))
            .expect("the clone opens");
        assert_eq!(canonical(repo.git_dir()), canonical(&clone));
    }

    #[test]
    fn host_port_is_part_of_the_clone_path() {
        let cache_dir = tempfile::tempdir().expect("tempdir");
        let clone = cache_dir.path().join("example.com:8080/lib.git");
        gix::init_bare(&clone).expect("init bare repository");
        let mut cache = RepoCache::new(RepoCacheDir::from(cache_dir.path().to_path_buf()));
        let repo = cache
            .open(&url("https://example.com:8080/lib"))
            .expect("the clone opens");
        assert_eq!(canonical(repo.git_dir()), canonical(&clone));
    }

    #[test]
    fn urls_with_the_same_key_share_one_opened_repository() {
        let cache_dir = tempfile::tempdir().expect("tempdir");
        gix::init_bare(cache_dir.path().join("example.com/lib.git")).expect("init bare repository");
        let mut cache = RepoCache::new(RepoCacheDir::from(cache_dir.path().to_path_buf()));
        let first = cache
            .open(&url("https://example.com/lib"))
            .expect("the clone opens");
        let second = cache
            .open(&url("http://example.com/lib.git"))
            .expect("the clone opens");
        assert!(Rc::ptr_eq(&first, &second));
    }

    #[test]
    fn missing_clone_fails_and_is_not_remembered() {
        let cache_dir = tempfile::tempdir().expect("tempdir");
        let mut cache = RepoCache::new(RepoCacheDir::from(cache_dir.path().to_path_buf()));
        assert!(matches!(
            cache.open(&url("https://example.com/lib")),
            Err(OpenError::NotExists)
        ));
        gix::init_bare(cache_dir.path().join("example.com/lib.git")).expect("init bare repository");
        assert!(cache.open(&url("https://example.com/lib")).is_ok());
    }
}
