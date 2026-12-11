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

#[cfg(test)]
mod tests {
    use super::*;

    /// A bare repository whose HEAD commit holds README.md, src/main.rs and
    /// a link symlink to README.md.
    fn committed_repo(dir: &Path) -> BareRepo {
        let repo = gix::init_bare(dir).unwrap();
        let blob = |bytes: &[u8]| repo.write_blob(bytes).unwrap().detach();
        let entry = |mode: gix::objs::tree::EntryKind, name: &str, oid| gix::objs::tree::Entry {
            mode: mode.into(),
            filename: name.into(),
            oid,
        };
        let src = repo
            .write_object(gix::objs::Tree {
                entries: vec![entry(
                    gix::objs::tree::EntryKind::Blob,
                    "main.rs",
                    blob(b"fn main() {}\n"),
                )],
            })
            .unwrap()
            .detach();
        let root = repo
            .write_object(gix::objs::Tree {
                entries: vec![
                    entry(
                        gix::objs::tree::EntryKind::Blob,
                        "README.md",
                        blob(b"# hi\nthere\n"),
                    ),
                    entry(gix::objs::tree::EntryKind::Link, "link", blob(b"README.md")),
                    entry(gix::objs::tree::EntryKind::Tree, "src", src),
                ],
            })
            .unwrap()
            .detach();
        let signature = gix::actor::SignatureRef {
            name: "tester".into(),
            email: "tester@example.com".into(),
            time: "1700000000 +0000",
        };
        repo.commit_as(
            signature,
            signature,
            "HEAD",
            "initial",
            root,
            Vec::<gix::ObjectId>::new(),
        )
        .unwrap();
        BareRepo::at(zoekt_git::GitDir::from(dir.to_path_buf()))
    }

    fn write_ref(dir: &Path, name: &str) {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "0123456789012345678901234567890123456789\n").unwrap();
    }

    #[test]
    fn repo_file_path_displays_as_given() {
        let path = RepoFilePath::from("src/main.rs".to_owned());
        assert_eq!(path.as_str(), "src/main.rs");
        assert_eq!(path.to_string(), "src/main.rs");
    }

    #[test]
    fn reads_a_file_from_the_head_commit() {
        let temp = tempfile::tempdir().unwrap();
        let repo = committed_repo(&temp.path().join("r.git"));
        let content = repo
            .head_file(&RepoFilePath::from("README.md".to_owned()))
            .unwrap();
        assert_eq!(content.as_bytes(), b"# hi\nthere\n");
        let nested = repo
            .head_file(&RepoFilePath::from("src/main.rs".to_owned()))
            .unwrap();
        assert_eq!(nested.as_bytes(), b"fn main() {}\n");
    }

    #[test]
    fn a_symlink_reads_as_its_target_text() {
        let temp = tempfile::tempdir().unwrap();
        let repo = committed_repo(&temp.path().join("r.git"));
        let content = repo
            .head_file(&RepoFilePath::from("link".to_owned()))
            .unwrap();
        assert_eq!(content.as_bytes(), b"README.md");
    }

    #[test]
    fn directories_and_missing_files_are_not_found() {
        let temp = tempfile::tempdir().unwrap();
        let repo = committed_repo(&temp.path().join("r.git"));
        for path in ["src", "missing.txt", "src/missing.rs"] {
            let err = repo
                .head_file(&RepoFilePath::from(path.to_owned()))
                .unwrap_err();
            assert!(
                matches!(&err, BareRepoError::FileNotFound(p) if p.as_str() == path),
                "{path}: {err:?}"
            );
            assert_eq!(err.to_string(), format!("file {path} not found"));
        }
    }

    #[test]
    fn missing_repository_directory_does_not_exist() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("absent.git");
        let repo = BareRepo::at(zoekt_git::GitDir::from(dir.clone()));
        let err = repo
            .head_file(&RepoFilePath::from("README.md".to_owned()))
            .unwrap_err();
        assert!(
            matches!(&err, BareRepoError::RepositoryMissing(p) if *p == dir),
            "{err:?}"
        );
        assert_eq!(
            err.to_string(),
            format!("repository {} does not exist", dir.display())
        );
        assert!(matches!(
            repo.branches_and_tags(),
            Err(BareRepoError::RepositoryMissing(_))
        ));
    }

    #[test]
    fn a_directory_that_is_not_a_repository_fails_to_open() {
        let temp = tempfile::tempdir().unwrap();
        let repo = BareRepo::at(zoekt_git::GitDir::from(temp.path().to_path_buf()));
        let err = repo
            .head_file(&RepoFilePath::from("README.md".to_owned()))
            .unwrap_err();
        assert!(matches!(err, BareRepoError::Open { .. }), "{err:?}");
    }

    #[test]
    fn unborn_head_has_no_files() {
        let temp = tempfile::tempdir().unwrap();
        gix::init_bare(temp.path()).unwrap();
        let repo = BareRepo::at(zoekt_git::GitDir::from(temp.path().to_path_buf()));
        let err = repo
            .head_file(&RepoFilePath::from("README.md".to_owned()))
            .unwrap_err();
        assert!(matches!(err, BareRepoError::HeadUnborn), "{err:?}");
        assert_eq!(err.to_string(), "HEAD reference not found");
    }

    #[test]
    fn exposes_the_directory_it_was_opened_at() {
        let dir = zoekt_git::GitDir::from(PathBuf::from("/data/repos/h/o/r.git"));
        assert_eq!(BareRepo::at(dir.clone()).dir(), &dir);
    }

    #[test]
    fn a_fresh_repository_has_no_branches_or_tags() {
        let temp = tempfile::tempdir().unwrap();
        gix::init_bare(temp.path()).unwrap();
        let repo = BareRepo::at(zoekt_git::GitDir::from(temp.path().to_path_buf()));
        assert_eq!(repo.branches_and_tags().unwrap(), Vec::new());
    }

    #[test]
    fn lists_loose_branches_then_tags_in_sorted_depth_first_order() {
        let temp = tempfile::tempdir().unwrap();
        gix::init_bare(temp.path()).unwrap();
        for name in [
            "refs/tags/v1",
            "refs/heads/main",
            "refs/heads/feature-x",
            "refs/heads/feature/one",
            "refs/remotes/origin/main",
            "refs/notes/commits",
        ] {
            write_ref(temp.path(), name);
        }
        let repo = BareRepo::at(zoekt_git::GitDir::from(temp.path().to_path_buf()));
        let names: Vec<String> = repo
            .branches_and_tags()
            .unwrap()
            .into_iter()
            .map(|name| name.0)
            .collect();
        // Directory "feature" sorts before file "feature-x", as Go's ReadDir.
        assert_eq!(names, ["feature/one", "feature-x", "main", "v1"]);
    }

    #[test]
    fn packed_refs_follow_loose_refs_without_duplicates() {
        let temp = tempfile::tempdir().unwrap();
        gix::init_bare(temp.path()).unwrap();
        write_ref(temp.path(), "refs/heads/main");
        std::fs::write(
            temp.path().join("packed-refs"),
            "# pack-refs with: peeled fully-peeled sorted\n\
             1111111111111111111111111111111111111111 refs/heads/main\n\
             2222222222222222222222222222222222222222 refs/heads/old\n\
             3333333333333333333333333333333333333333 refs/tags/v0.1\n\
             ^4444444444444444444444444444444444444444\n\
             5555555555555555555555555555555555555555 refs/remotes/origin/x\n\
             \n",
        )
        .unwrap();
        let repo = BareRepo::at(zoekt_git::GitDir::from(temp.path().to_path_buf()));
        let names: Vec<String> = repo
            .branches_and_tags()
            .unwrap()
            .into_iter()
            .map(|name| name.0)
            .collect();
        assert_eq!(names, ["main", "old", "v0.1"]);
    }

    #[test]
    fn an_empty_loose_ref_file_is_an_error() {
        let temp = tempfile::tempdir().unwrap();
        gix::init_bare(temp.path()).unwrap();
        std::fs::write(temp.path().join("refs/heads/broken"), "").unwrap();
        let repo = BareRepo::at(zoekt_git::GitDir::from(temp.path().to_path_buf()));
        let err = repo.branches_and_tags().unwrap_err();
        assert!(matches!(err, BareRepoError::References(_)), "{err:?}");
        assert_eq!(err.to_string(), "reference file refs/heads/broken is empty");
    }

    #[test]
    fn a_malformed_packed_refs_line_is_an_error() {
        let temp = tempfile::tempdir().unwrap();
        gix::init_bare(temp.path()).unwrap();
        std::fs::write(
            temp.path().join("packed-refs"),
            "1111111111111111111111111111111111111111 refs/heads/a extra\n",
        )
        .unwrap();
        let repo = BareRepo::at(zoekt_git::GitDir::from(temp.path().to_path_buf()));
        let err = repo.branches_and_tags().unwrap_err();
        assert_eq!(err.to_string(), "malformed packed-refs line");
    }
}
