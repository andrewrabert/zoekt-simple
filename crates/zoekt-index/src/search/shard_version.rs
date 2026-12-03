//! Go versionFromPath: the repository prefix and index format version of a
//! shard file name.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::FormatVersion;

/// A shard path split at its last `_`: the part before it, and the format
/// version between the `_v` and the next `.`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ShardVersion {
    pub(crate) name: OsString,
    pub(crate) version: FormatVersion,
}

impl From<&Path> for ShardVersion {
    fn from(path: &Path) -> ShardVersion {
        let bytes = path.as_os_str().as_bytes();
        let unversioned = || ShardVersion {
            name: path.as_os_str().to_owned(),
            version: FormatVersion(0),
        };

        let Some(underscore) = bytes.iter().rposition(|&b| b == b'_') else {
            return unversioned();
        };
        let Some(dot) = bytes[underscore..].iter().position(|&b| b == b'.') else {
            return unversioned();
        };
        let dot = dot + underscore;

        // Go slices path[und+2:dot], skipping the byte after the underscore
        // (the "v"). When the dot directly follows the underscore that slice
        // is out of range and Go panics; the name is treated as unversioned.
        let Some(digits) = bytes.get(underscore + 2..dot) else {
            return unversioned();
        };
        let Some(version) = std::str::from_utf8(digits)
            .ok()
            .and_then(|digits| digits.parse::<i64>().ok())
        else {
            return unversioned();
        };

        ShardVersion {
            name: OsStr::from_bytes(&bytes[..underscore]).to_owned(),
            version: FormatVersion(version),
        }
    }
}
