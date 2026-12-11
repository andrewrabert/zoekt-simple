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

#[cfg(test)]
mod tests {
    use super::*;

    fn version(path: &str) -> (String, i64) {
        let ShardVersion { name, version } = ShardVersion::from(Path::new(path));
        (name.to_string_lossy().into_owned(), version.0)
    }

    #[test]
    fn splits_name_and_version_at_last_underscore() {
        assert_eq!(
            version("/idx/repo_v16.00000.zoekt"),
            ("/idx/repo".to_owned(), 16)
        );
        assert_eq!(
            version("/idx/github.com%2Fa_b_v17.00003.zoekt"),
            ("/idx/github.com%2Fa_b".to_owned(), 17)
        );
    }

    #[test]
    fn name_without_underscore_is_unversioned() {
        assert_eq!(
            version("/idx/repo.zoekt"),
            ("/idx/repo.zoekt".to_owned(), 0)
        );
    }

    #[test]
    fn underscore_without_following_dot_is_unversioned() {
        assert_eq!(
            version("/idx.d/repo_v16"),
            ("/idx.d/repo_v16".to_owned(), 0)
        );
    }

    #[test]
    fn dot_right_after_underscore_is_unversioned() {
        assert_eq!(
            version("/idx/repo_.zoekt"),
            ("/idx/repo_.zoekt".to_owned(), 0)
        );
    }

    #[test]
    fn non_numeric_version_is_unversioned() {
        assert_eq!(
            version("/idx/repo_vx.zoekt"),
            ("/idx/repo_vx.zoekt".to_owned(), 0)
        );
        assert_eq!(
            version("/idx/repo_v.zoekt"),
            ("/idx/repo_v.zoekt".to_owned(), 0)
        );
    }

    #[test]
    fn byte_after_underscore_is_skipped_whatever_it_is() {
        assert_eq!(version("/idx/repo_x16.zoekt"), ("/idx/repo".to_owned(), 16));
        assert_eq!(version("/idx/repo_v-3.zoekt"), ("/idx/repo".to_owned(), -3));
    }
}
