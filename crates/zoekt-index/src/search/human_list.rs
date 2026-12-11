//! Go humanTruncateList: a short, sorted list of shard base names for logs.

use std::fmt;
use std::os::unix::ffi::OsStrExt;

use crate::ShardPath;

/// At most `max` shard base names, comma separated, followed by
/// "... N more" when the list is longer.
#[derive(Debug, Clone, Copy)]
pub(crate) struct HumanList<'a> {
    paths: &'a [ShardPath],
    max: usize,
}

impl<'a> HumanList<'a> {
    /// Sorts `paths` in place (as Go's sort.Strings does to its caller's
    /// slice) and lists them.
    pub(crate) fn new(paths: &'a mut [ShardPath], max: usize) -> HumanList<'a> {
        paths.sort_unstable_by(|a, b| {
            a.as_path()
                .as_os_str()
                .as_bytes()
                .cmp(b.as_path().as_os_str().as_bytes())
        });
        HumanList { paths, max }
    }
}

impl fmt::Display for HumanList<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, path) in self.paths.iter().enumerate() {
            if i >= self.max {
                write!(f, "... {} more", self.paths.len() - i)?;
                break;
            }
            if i > 0 {
                f.write_str(", ")?;
            }
            // filepath.Base
            let mut bytes = path.as_path().as_os_str().as_bytes();
            if bytes.is_empty() {
                f.write_str(".")?;
                continue;
            }
            while let [rest @ .., b'/'] = bytes {
                bytes = rest;
            }
            if bytes.is_empty() {
                f.write_str("/")?;
                continue;
            }
            if let Some(slash) = bytes.iter().rposition(|&b| b == b'/') {
                bytes = &bytes[slash + 1..];
            }
            f.write_str(&String::from_utf8_lossy(bytes))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<ShardPath> {
        names
            .iter()
            .map(|name| ShardPath::from(std::path::PathBuf::from(name)))
            .collect()
    }

    #[test]
    fn lists_sorted_base_names() {
        let mut shards = paths(&["/idx/b_v16.00000.zoekt", "/idx/a_v16.00000.zoekt"]);
        assert_eq!(
            HumanList::new(&mut shards, 5).to_string(),
            "a_v16.00000.zoekt, b_v16.00000.zoekt"
        );
    }

    #[test]
    fn sorting_reorders_the_callers_paths() {
        let mut shards = paths(&["/z", "/a"]);
        let _ = HumanList::new(&mut shards, 5);
        assert_eq!(shards, paths(&["/a", "/z"]));
    }

    #[test]
    fn truncates_after_max_with_remaining_count() {
        let mut shards = paths(&["/d", "/c", "/b", "/a"]);
        assert_eq!(HumanList::new(&mut shards, 2).to_string(), "a, b... 2 more");
    }

    #[test]
    fn zero_max_lists_only_the_count() {
        let mut shards = paths(&["/a", "/b"]);
        assert_eq!(HumanList::new(&mut shards, 0).to_string(), "... 2 more");
    }

    #[test]
    fn base_name_follows_go_filepath_base() {
        let mut shards = paths(&["", "/", "dir/x/", "plain"]);
        assert_eq!(HumanList::new(&mut shards, 5).to_string(), "., /, x, plain");
    }

    #[test]
    fn empty_list_prints_nothing() {
        let mut shards = Vec::new();
        assert_eq!(HumanList::new(&mut shards, 5).to_string(), "");
    }
}
