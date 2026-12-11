use std::fmt;

use bstr::BString;

/// A slash-separated path inside a git tree, kept as the raw bytes git stores.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(crate) struct TreePath(BString);

impl TreePath {
    /// Go `filepath.Join(self, child)`: the non-empty parts joined with "/"
    /// and cleaned lexically; empty when both parts are empty.
    pub(crate) fn join(&self, child: &TreePath) -> TreePath {
        let mut joined: Vec<u8> = Vec::with_capacity(self.0.len() + child.0.len() + 1);
        for part in [self.0.as_slice(), child.0.as_slice()] {
            if part.is_empty() {
                continue;
            }
            if !joined.is_empty() {
                joined.push(b'/');
            }
            joined.extend_from_slice(part);
        }
        if joined.is_empty() {
            return TreePath::default();
        }
        TreePath(Self::clean(&joined).into())
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Go `path.Clean` over bytes: collapses repeated slashes, drops "."
    /// elements, resolves ".." lexically and removes a trailing slash.
    fn clean(path: &[u8]) -> Vec<u8> {
        if path.is_empty() {
            return b".".to_vec();
        }
        let rooted = path[0] == b'/';
        let n = path.len();
        let mut out: Vec<u8> = Vec::with_capacity(n);
        let (mut r, mut dotdot) = (0, 0);
        if rooted {
            out.push(b'/');
            r = 1;
            dotdot = 1;
        }
        while r < n {
            if path[r] == b'/' || (path[r] == b'.' && (r + 1 == n || path[r + 1] == b'/')) {
                r += 1;
            } else if path[r] == b'.' && path[r + 1] == b'.' && (r + 2 == n || path[r + 2] == b'/')
            {
                r += 2;
                if out.len() > dotdot {
                    // Back up to the last slash after the ".." barrier.
                    let mut w = out.len() - 1;
                    while w > dotdot && out[w] != b'/' {
                        w -= 1;
                    }
                    out.truncate(w);
                } else if !rooted {
                    if !out.is_empty() {
                        out.push(b'/');
                    }
                    out.extend_from_slice(b"..");
                    dotdot = out.len();
                }
            } else {
                if (rooted && out.len() != 1) || (!rooted && !out.is_empty()) {
                    out.push(b'/');
                }
                while r < n && path[r] != b'/' {
                    out.push(path[r]);
                    r += 1;
                }
            }
        }
        if out.is_empty() {
            return b".".to_vec();
        }
        out
    }
}

impl From<BString> for TreePath {
    fn from(path: BString) -> TreePath {
        TreePath(path)
    }
}

impl From<&TreePath> for zoekt_index::SubRepoPath {
    fn from(path: &TreePath) -> zoekt_index::SubRepoPath {
        zoekt_index::SubRepoPath(String::from_utf8_lossy(&path.0).into_owned())
    }
}

impl From<&TreePath> for zoekt_index::FileName {
    fn from(path: &TreePath) -> zoekt_index::FileName {
        zoekt_index::FileName::from(path.0.to_vec())
    }
}

impl fmt::Display for TreePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree_path(text: &str) -> TreePath {
        TreePath::from(BString::from(text))
    }

    #[test]
    fn joins_parent_and_child_with_slash() {
        assert_eq!(tree_path("a").join(&tree_path("b")), tree_path("a/b"));
    }

    #[test]
    fn join_with_empty_parent_is_the_cleaned_child() {
        assert_eq!(tree_path("").join(&tree_path("b/./c")), tree_path("b/c"));
    }

    #[test]
    fn join_with_empty_child_is_the_cleaned_parent() {
        assert_eq!(tree_path("a//b/").join(&tree_path("")), tree_path("a/b"));
    }

    #[test]
    fn join_of_two_empty_paths_is_empty() {
        assert_eq!(tree_path("").join(&tree_path("")), TreePath::default());
    }

    #[test]
    fn join_of_dot_paths_is_dot() {
        assert_eq!(tree_path(".").join(&tree_path(".")), tree_path("."));
    }

    #[test]
    fn join_collapses_repeated_slashes_and_dot_elements() {
        assert_eq!(
            tree_path("a//./b/").join(&tree_path("./c//")),
            tree_path("a/b/c")
        );
    }

    #[test]
    fn join_resolves_parent_elements_lexically() {
        assert_eq!(tree_path("a/b").join(&tree_path("../c")), tree_path("a/c"));
        assert_eq!(tree_path("a/b").join(&tree_path("..")), tree_path("a"));
    }

    #[test]
    fn join_keeps_parent_elements_that_climb_above_a_relative_root() {
        assert_eq!(
            tree_path("a").join(&tree_path("../../c")),
            tree_path("../c")
        );
        assert_eq!(tree_path("..").join(&tree_path("..")), tree_path("../.."));
    }

    #[test]
    fn join_resolving_to_nothing_is_dot() {
        assert_eq!(tree_path("a").join(&tree_path("..")), tree_path("."));
    }

    #[test]
    fn join_drops_parent_elements_above_an_absolute_root() {
        assert_eq!(tree_path("/").join(&tree_path("..")), tree_path("/"));
        assert_eq!(tree_path("/a").join(&tree_path("../../b")), tree_path("/b"));
    }

    #[test]
    fn join_keeps_names_that_only_start_with_dots() {
        assert_eq!(
            tree_path(".git").join(&tree_path("..hidden/...")),
            tree_path(".git/..hidden/...")
        );
    }

    #[test]
    fn join_keeps_non_utf8_bytes() {
        let joined = TreePath::from(BString::from(b"\xffdir".as_slice()))
            .join(&TreePath::from(BString::from(b"f\xfe".as_slice())));
        assert_eq!(joined.as_bytes(), b"\xffdir/f\xfe");
    }

    #[test]
    fn displays_the_raw_path() {
        assert_eq!(tree_path("a/b.go").to_string(), "a/b.go");
    }

    #[test]
    fn converts_to_sub_repo_path_lossily() {
        let path = TreePath::from(BString::from(b"lib\xff".as_slice()));
        assert_eq!(
            zoekt_index::SubRepoPath::from(&path),
            zoekt_index::SubRepoPath("lib\u{FFFD}".to_owned())
        );
    }

    #[test]
    fn converts_to_file_name_keeping_raw_bytes() {
        let path = TreePath::from(BString::from(b"a/\xff.go".as_slice()));
        assert_eq!(zoekt_index::FileName::from(&path).as_bytes(), b"a/\xff.go");
    }
}
