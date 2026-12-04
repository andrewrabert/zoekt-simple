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
