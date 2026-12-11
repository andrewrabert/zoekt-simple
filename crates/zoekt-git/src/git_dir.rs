use std::{
    fmt, fs, io,
    os::unix::ffi::OsStrExt,
    path::{Component, Path, PathBuf},
};

/// A directory holding a git repository: a bare repository or the ".git"
/// directory of a working tree.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GitDir(PathBuf);

/// What the walk does after visiting a directory (Go `filepath.SkipDir` or nil).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WalkStep {
    Descend,
    SkipDir,
}

impl GitDir {
    /// Finds the git directories below `root` (Go `FindGitRepos`): both bare
    /// repositories ("*.git" directories with an "objects" directory) and the
    /// ".git" directories of working trees. The search follows
    /// `filepath.Walk`: lexical order, symlinks are not followed, unreadable
    /// entries are skipped, and the returned paths are absolute and clean.
    pub fn find_all(root: &Path) -> io::Result<Vec<GitDir>> {
        let absolute = if root.is_absolute() {
            root.to_path_buf()
        } else {
            std::env::current_dir()?.join(root)
        };
        let mut clean = PathBuf::new();
        for component in absolute.components() {
            match component {
                Component::ParentDir => {
                    clean.pop();
                }
                Component::CurDir => {}
                other => clean.push(other),
            }
        }

        let mut dirs = Vec::new();
        if let Ok(metadata) = fs::symlink_metadata(&clean) {
            Self::walk(&clean, &metadata, &mut dirs);
        }
        Ok(dirs)
    }

    pub fn as_path(&self) -> &Path {
        &self.0
    }

    /// Go's `filepath.Walk` step for one path.
    fn walk(path: &Path, metadata: &fs::Metadata, dirs: &mut Vec<GitDir>) -> WalkStep {
        if !metadata.is_dir() {
            return Self::visit(path, metadata, dirs);
        }
        let Ok(entries) = fs::read_dir(path) else {
            // The walk function sees the read error and ignores the directory.
            return WalkStep::Descend;
        };
        let mut names = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => names.push(entry.file_name()),
                // Go's readDirNames fails as a whole.
                Err(_) => return WalkStep::Descend,
            }
        }
        names.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));

        if Self::visit(path, metadata, dirs) == WalkStep::SkipDir {
            return WalkStep::SkipDir;
        }
        for name in names {
            let child = path.join(name);
            let Ok(child_metadata) = fs::symlink_metadata(&child) else {
                continue;
            };
            if Self::walk(&child, &child_metadata, dirs) == WalkStep::SkipDir
                && !child_metadata.is_dir()
            {
                // A SkipDir from a non-directory skips the rest of its parent.
                return WalkStep::SkipDir;
            }
        }
        WalkStep::Descend
    }

    /// The walk function of Go's FindGitRepos.
    fn visit(path: &Path, metadata: &fs::Metadata, dirs: &mut Vec<GitDir>) -> WalkStep {
        let dot_git = path.join(".git");
        if fs::symlink_metadata(&dot_git).is_ok_and(|m| m.is_dir()) {
            dirs.push(GitDir(dot_git));
            return WalkStep::SkipDir;
        }

        if !path.as_os_str().as_bytes().ends_with(b".git") || !metadata.is_dir() {
            return WalkStep::Descend;
        }

        if !fs::symlink_metadata(path.join("objects")).is_ok_and(|m| m.is_dir()) {
            return WalkStep::Descend;
        }

        dirs.push(GitDir(path.to_path_buf()));
        WalkStep::SkipDir
    }
}

impl From<PathBuf> for GitDir {
    fn from(path: PathBuf) -> GitDir {
        GitDir(path)
    }
}

impl fmt::Display for GitDir {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0.display(), f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bare_repo(path: &Path) {
        fs::create_dir_all(path.join("objects")).expect("create objects");
    }

    #[test]
    fn finds_working_tree_git_dirs_and_bare_repos_in_lexical_order() {
        let root = tempfile::tempdir().expect("tempdir");
        fs::create_dir_all(root.path().join("b/.git")).expect("create .git");
        bare_repo(&root.path().join("a.git"));
        fs::create_dir_all(root.path().join("c/d/.git")).expect("create .git");
        assert_eq!(
            GitDir::find_all(root.path()).expect("the walk succeeds"),
            vec![
                GitDir(root.path().join("a.git")),
                GitDir(root.path().join("b/.git")),
                GitDir(root.path().join("c/d/.git")),
            ]
        );
    }

    #[test]
    fn does_not_descend_into_a_found_repository() {
        let root = tempfile::tempdir().expect("tempdir");
        fs::create_dir_all(root.path().join("outer/.git")).expect("create .git");
        fs::create_dir_all(root.path().join("outer/inner/.git")).expect("create .git");
        bare_repo(&root.path().join("x.git"));
        bare_repo(&root.path().join("x.git/nested.git"));
        assert_eq!(
            GitDir::find_all(root.path()).expect("the walk succeeds"),
            vec![
                GitDir(root.path().join("outer/.git")),
                GitDir(root.path().join("x.git")),
            ]
        );
    }

    #[test]
    fn git_suffixed_dir_without_objects_is_searched_not_reported() {
        let root = tempfile::tempdir().expect("tempdir");
        fs::create_dir_all(root.path().join("plain.git/child/.git")).expect("create .git");
        assert_eq!(
            GitDir::find_all(root.path()).expect("the walk succeeds"),
            vec![GitDir(root.path().join("plain.git/child/.git"))]
        );
    }

    #[test]
    fn git_suffixed_file_and_git_file_are_not_repositories() {
        let root = tempfile::tempdir().expect("tempdir");
        fs::write(root.path().join("notes.git"), "x").expect("write file");
        fs::create_dir_all(root.path().join("worktree")).expect("create dir");
        fs::write(root.path().join("worktree/.git"), "gitdir: elsewhere").expect("write gitfile");
        assert_eq!(
            GitDir::find_all(root.path()).expect("the walk succeeds"),
            vec![]
        );
    }

    #[test]
    fn bare_repo_whose_objects_is_a_file_is_not_a_repository() {
        let root = tempfile::tempdir().expect("tempdir");
        fs::create_dir_all(root.path().join("x.git")).expect("create dir");
        fs::write(root.path().join("x.git/objects"), "").expect("write file");
        assert_eq!(
            GitDir::find_all(root.path()).expect("the walk succeeds"),
            vec![]
        );
    }

    #[test]
    fn root_that_is_a_working_tree_reports_its_git_dir() {
        let root = tempfile::tempdir().expect("tempdir");
        fs::create_dir_all(root.path().join(".git")).expect("create .git");
        fs::create_dir_all(root.path().join("sub/.git")).expect("create .git");
        assert_eq!(
            GitDir::find_all(root.path()).expect("the walk succeeds"),
            vec![GitDir(root.path().join(".git"))]
        );
    }

    #[test]
    fn root_that_is_a_bare_repo_reports_itself() {
        let root = tempfile::tempdir().expect("tempdir");
        let repo = root.path().join("r.git");
        bare_repo(&repo);
        assert_eq!(
            GitDir::find_all(&repo).expect("the walk succeeds"),
            vec![GitDir(repo.clone())]
        );
    }

    #[test]
    fn symlinked_directories_are_not_followed() {
        let root = tempfile::tempdir().expect("tempdir");
        let target = tempfile::tempdir().expect("tempdir");
        fs::create_dir_all(target.path().join("r/.git")).expect("create .git");
        std::os::unix::fs::symlink(target.path(), root.path().join("link")).expect("symlink");
        assert_eq!(
            GitDir::find_all(root.path()).expect("the walk succeeds"),
            vec![]
        );
    }

    #[test]
    fn missing_root_finds_nothing() {
        let root = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            GitDir::find_all(&root.path().join("absent")).expect("the walk succeeds"),
            vec![]
        );
    }

    #[test]
    fn returned_paths_are_lexically_cleaned() {
        let root = tempfile::tempdir().expect("tempdir");
        fs::create_dir_all(root.path().join("r/.git")).expect("create .git");
        fs::create_dir_all(root.path().join("other")).expect("create dir");
        let unclean = root.path().join("other/../.");
        assert_eq!(
            GitDir::find_all(&unclean).expect("the walk succeeds"),
            vec![GitDir(root.path().join("r/.git"))]
        );
    }

    #[test]
    fn displays_and_exposes_its_path() {
        let dir = GitDir::from(PathBuf::from("/srv/repos/a.git"));
        assert_eq!(dir.to_string(), "/srv/repos/a.git");
        assert_eq!(dir.as_path(), Path::new("/srv/repos/a.git"));
    }
}
