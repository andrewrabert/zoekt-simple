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
