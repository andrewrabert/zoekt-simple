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
