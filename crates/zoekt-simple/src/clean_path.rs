//! Go `path/filepath` semantics (Join, Clean, Dir, Base) for slash-separated
//! text paths. std's `Path::join` replaces on absolute components and never
//! cleans, so repository names and mirror paths go through this type instead.

use std::fmt;
use std::path::Path;

/// A path in Go's `filepath.Clean` form (or empty, for a join of nothing).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct CleanPath(String);

impl CleanPath {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// Go `filepath.Join(self, elem)`.
    pub(crate) fn join(&self, elem: &str) -> CleanPath {
        [self.as_str(), elem].into_iter().collect()
    }

    /// Go `filepath.Dir`: everything up to the last separator, cleaned.
    pub(crate) fn dir(&self) -> CleanPath {
        let dir = match self.0.rfind('/') {
            Some(i) => &self.0[..=i],
            None => "",
        };
        CleanPath(CleanPath::clean(dir))
    }

    /// Go `filepath.Base`: the last element, "." for an empty path and "/"
    /// for a path of only separators.
    pub(crate) fn base(&self) -> &str {
        if self.0.is_empty() {
            return ".";
        }
        let trimmed = self.0.trim_end_matches('/');
        if trimmed.is_empty() {
            return "/";
        }
        match trimmed.rfind('/') {
            Some(i) => &trimmed[i + 1..],
            None => trimmed,
        }
    }

    /// Go `path.Clean`: shortest equivalent path by lexical processing.
    fn clean(path: &str) -> String {
        if path.is_empty() {
            return ".".to_owned();
        }
        let bytes = path.as_bytes();
        let n = bytes.len();
        let rooted = bytes[0] == b'/';
        let mut out = String::with_capacity(n);
        let mut r = 0;
        let mut dotdot = 0;
        if rooted {
            out.push('/');
            r = 1;
            dotdot = 1;
        }
        while r < n {
            if bytes[r] == b'/' || (bytes[r] == b'.' && (r + 1 == n || bytes[r + 1] == b'/')) {
                r += 1;
            } else if bytes[r] == b'.'
                && bytes[r + 1] == b'.'
                && (r + 2 == n || bytes[r + 2] == b'/')
            {
                r += 2;
                if out.len() > dotdot {
                    let out_bytes = out.as_bytes();
                    let mut w = out.len() - 1;
                    while w > dotdot && out_bytes[w] != b'/' {
                        w -= 1;
                    }
                    out.truncate(w);
                } else if !rooted {
                    if !out.is_empty() {
                        out.push('/');
                    }
                    out.push_str("..");
                    dotdot = out.len();
                }
            } else {
                if (rooted && out.len() != 1) || (!rooted && !out.is_empty()) {
                    out.push('/');
                }
                let start = r;
                while r < n && bytes[r] != b'/' {
                    r += 1;
                }
                out.push_str(&path[start..r]);
            }
        }
        if out.is_empty() {
            out.push('.');
        }
        out
    }
}

/// Go `filepath.Join`: empty elements are ignored, the result is cleaned,
/// and joining nothing (or only empty elements) gives the empty path.
impl<'a> FromIterator<&'a str> for CleanPath {
    fn from_iter<I: IntoIterator<Item = &'a str>>(iter: I) -> CleanPath {
        let parts: Vec<&str> = iter.into_iter().filter(|part| !part.is_empty()).collect();
        if parts.is_empty() {
            return CleanPath(String::new());
        }
        CleanPath(CleanPath::clean(&parts.join("/")))
    }
}

impl AsRef<Path> for CleanPath {
    fn as_ref(&self) -> &Path {
        Path::new(&self.0)
    }
}

impl fmt::Display for CleanPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_paths_like_go_path_clean() {
        // Go's path.Clean test table.
        let cases = [
            ("", "."),
            ("abc", "abc"),
            ("abc/def", "abc/def"),
            ("a/b/c", "a/b/c"),
            (".", "."),
            ("..", ".."),
            ("../..", "../.."),
            ("../../abc", "../../abc"),
            ("/abc", "/abc"),
            ("/", "/"),
            ("abc/", "abc"),
            ("abc/def/", "abc/def"),
            ("a/b/c/", "a/b/c"),
            ("./", "."),
            ("../", ".."),
            ("../../", "../.."),
            ("/abc/", "/abc"),
            ("abc//def//ghi", "abc/def/ghi"),
            ("//abc", "/abc"),
            ("///abc", "/abc"),
            ("//abc//", "/abc"),
            ("abc//", "abc"),
            ("abc/./def", "abc/def"),
            ("/./abc/def", "/abc/def"),
            ("abc/.", "abc"),
            ("abc/def/ghi/../jkl", "abc/def/jkl"),
            ("abc/def/../ghi/../jkl", "abc/jkl"),
            ("abc/def/..", "abc"),
            ("abc/def/../..", "."),
            ("/abc/def/../..", "/"),
            ("abc/def/../../..", ".."),
            ("/abc/def/../../..", "/"),
            ("abc/def/../../../ghi/jkl/../../../mno", "../../mno"),
            ("/../abc", "/abc"),
            ("abc/./../def", "def"),
            ("abc//./../def", "def"),
            ("abc/../../././../def", "../../def"),
            (".hidden/..x/x..", ".hidden/..x/x.."),
        ];
        for (input, cleaned) in cases {
            assert_eq!(CleanPath::clean(input), cleaned, "clean({input:?})");
        }
    }

    #[test]
    fn joins_elements_like_go_filepath_join() {
        let cases: [(&[&str], &str); 10] = [
            (&[], ""),
            (&[""], ""),
            (&["", ""], ""),
            (&["a"], "a"),
            (&["a", "b"], "a/b"),
            (&["a", ""], "a"),
            (&["", "b"], "b"),
            (&["/", "a"], "/a"),
            (&["a/", "/b/"], "a/b"),
            (&["/data", "../etc", "passwd"], "/etc/passwd"),
        ];
        for (parts, joined) in cases {
            let path: CleanPath = parts.iter().copied().collect();
            assert_eq!(path.as_str(), joined, "join({parts:?})");
        }
    }

    #[test]
    fn join_appends_absolute_elements_instead_of_replacing() {
        let base: CleanPath = std::iter::once("/data/repos").collect();
        assert_eq!(
            base.join("/github.com/o/r.git").as_str(),
            "/data/repos/github.com/o/r.git"
        );
        assert_eq!(base.join("../escape").as_str(), "/data/escape");
        assert_eq!(base.join("").as_str(), "/data/repos");
    }

    #[test]
    fn join_onto_the_empty_path_is_the_cleaned_element() {
        let empty: CleanPath = std::iter::empty().collect();
        assert_eq!(empty.as_str(), "");
        assert_eq!(empty.join("a//b/").as_str(), "a/b");
    }

    #[test]
    fn dir_drops_the_last_element() {
        let cases = [
            ("a/b/c", "a/b"),
            ("a", "."),
            ("/a", "/"),
            ("/", "/"),
            ("", "."),
            ("../x", ".."),
        ];
        for (input, dir) in cases {
            let path: CleanPath = std::iter::once(input).collect();
            assert_eq!(path.dir().as_str(), dir, "dir({input:?})");
        }
    }

    #[test]
    fn base_is_the_last_element() {
        let cases = [
            ("a/b/c", "c"),
            ("a", "a"),
            ("/", "/"),
            ("", "."),
            ("..", ".."),
        ];
        for (input, base) in cases {
            let path: CleanPath = std::iter::once(input).collect();
            assert_eq!(path.base(), base, "base({input:?})");
        }
    }

    #[test]
    fn base_of_unclean_text_ignores_trailing_separators() {
        assert_eq!(CleanPath("a/b//".to_owned()).base(), "b");
        assert_eq!(CleanPath("///".to_owned()).base(), "/");
    }

    #[test]
    fn displays_and_converts_to_a_filesystem_path() {
        let path: CleanPath = ["/x", "y"].into_iter().collect();
        assert_eq!(path.to_string(), "/x/y");
        assert_eq!(path.as_ref(), Path::new("/x/y"));
    }
}
