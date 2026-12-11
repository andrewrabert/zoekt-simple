use std::path::Path;

use bstr::{BString, ByteSlice};
use gix::ObjectId;
use zoekt_index::{BranchName, Timestamp};

use crate::{
    ignore::{IGNORE_FILE, IgnoreMatcher, IgnoreParseError},
    submodule::{GitModules, GitModulesError, GitModulesFile},
    tree_path::TreePath,
};

/// One git repository, read through gix.
#[derive(Debug)]
pub(crate) struct GitRepo(gix::Repository);

/// A commit a branch resolved to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ResolvedCommit {
    pub(crate) id: ObjectId,
    pub(crate) tree: ObjectId,
    pub(crate) committed: Timestamp,
}

/// What a tree entry is, after go-git's mode canonicalization: regular,
/// executable and symlink entries are files, directories are `Other`, and
/// every other mode counts as a submodule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryKind {
    File,
    Submodule,
    UnreadableTree,
    Other,
}

/// An entry of a recursive tree walk. Entries whose name go-git rejects
/// (`ValidTreePath`) come with an empty path, as go-git's walker returns them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TreeEntry {
    pub(crate) path: TreePath,
    pub(crate) kind: EntryKind,
    pub(crate) id: ObjectId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BlobSize {
    Known(u64),
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BlobContent {
    Found(Vec<u8>),
    NotFound,
}

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("repository does not exist")]
    NotExists,
    #[error(transparent)]
    Gix(Box<gix::Error>),
}

#[derive(Debug, thiserror::Error)]
pub enum ObjectError {
    #[error("object not found")]
    NotFound,
    #[error(transparent)]
    Find(gix::Error),
    #[error(transparent)]
    Decode(gix::Error),
    #[error(transparent)]
    Malformed(#[from] MalformedTree),
    #[error("unsupported object type")]
    Unsupported,
}

/// Why go-git cannot decode a tree object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MalformedTree {
    #[error("malformed tree: missing mode terminator")]
    MissingModeTerminator,
    #[error("malformed tree: malformed mode")]
    MalformedMode,
    #[error("malformed tree: missing filename terminator")]
    MissingFilenameTerminator,
    #[error("malformed tree: empty filename")]
    EmptyFilename,
    #[error("malformed tree: truncated object id")]
    TruncatedObjectId,
}

#[derive(Debug, thiserror::Error)]
pub enum ResolveError {
    #[error("reference not found")]
    NotFound,
    #[error("invalid revision: {0}")]
    InvalidRevision(&'static str),
    #[error(transparent)]
    Object(#[from] ObjectError),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WalkError {
    #[error("maximum tree depth exceeded")]
    MaxDepth,
}

#[derive(Debug, thiserror::Error)]
pub enum IgnoreLoadError {
    #[error(transparent)]
    Read(gix::Error),
    #[error(transparent)]
    Parse(#[from] IgnoreParseError),
}

/// A decoded tree object, entries in stored order.
#[derive(Debug, Clone, Default)]
struct RawTree(Vec<RawEntry>);

#[derive(Debug, Clone)]
struct RawEntry {
    kind: EntryKind,
    name: BString,
    id: ObjectId,
}

/// Deeper trees fail the walk (go-git's maxTreeDepth).
const MAX_TREE_DEPTH: usize = 1024;

/// The prefix tried for branch names that do not resolve as given.
const BRANCH_PREFIX: &str = "refs/heads/";

/// go-git's RefRevParseRules, as (prefix, suffix) around the name.
const REF_REV_PARSE_RULES: [(&str, &str); 6] = [
    ("", ""),
    ("refs/", ""),
    ("refs/tags/", ""),
    ("refs/heads/", ""),
    ("refs/remotes/", ""),
    ("refs/remotes/", "/HEAD"),
];

/// Code points HFS+ ignores when comparing names.
const HFS_IGNORED: [char; 16] = [
    '\u{200c}', '\u{200d}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}',
    '\u{202e}', '\u{206a}', '\u{206b}', '\u{206c}', '\u{206d}', '\u{206e}', '\u{206f}', '\u{feff}',
];

impl GitRepo {
    /// Opens the repository at `dir`: a bare repository, a ".git" directory
    /// or a working tree.
    pub(crate) fn open(dir: &Path) -> Result<GitRepo, OpenError> {
        match std::fs::metadata(dir) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(OpenError::NotExists);
            }
            Err(error) => return Err(OpenError::Gix(Box::new(gix::Error::from_error(error)))),
        }
        gix::open_opts(dir, gix::open::Options::isolated())
            .map(GitRepo)
            .map_err(|error| OpenError::Gix(Box::new(error)))
    }

    /// The directory holding the repository's config and objects (the
    /// common directory of a linked worktree).
    pub(crate) fn git_dir(&self) -> &Path {
        self.0.common_dir()
    }

    /// Resolves a branch name like go-git's `ResolveRevision`, retrying with
    /// "refs/heads/" joined in front when that fails (Go `getCommit`).
    pub(crate) fn resolve(&self, branch: &BranchName) -> Result<ResolvedCommit, ResolveError> {
        match self.resolve_revision(&branch.0) {
            Ok(commit) => Ok(commit),
            Err(_) => {
                let prefixed = TreePath::from(BString::from(BRANCH_PREFIX))
                    .join(&TreePath::from(BString::from(branch.0.as_str())));
                self.resolve_revision(&prefixed.to_string())
            }
        }
    }

    /// The commit `id`; an object of another kind counts as not found.
    pub(crate) fn commit(&self, id: ObjectId) -> Result<ResolvedCommit, ObjectError> {
        let object = self.0.try_find_object(id).map_err(ObjectError::Find)?;
        let commit = match object {
            Some(object) if object.kind == gix::object::Kind::Commit => object.into_commit(),
            _ => return Err(ObjectError::NotFound),
        };
        let tree = commit.tree_id().map_err(ObjectError::Decode)?.detach();
        let time = commit.time().map_err(ObjectError::Decode)?;
        let offset = chrono::FixedOffset::east_opt(time.offset)
            .unwrap_or(chrono::FixedOffset::east_opt(0).expect("a zero offset is valid"));
        let committed = chrono::DateTime::from_timestamp(time.seconds, 0)
            .unwrap_or_default()
            .with_timezone(&offset);
        Ok(ResolvedCommit {
            id,
            tree,
            committed: Timestamp::from(committed),
        })
    }

    /// The root tree of `commit`, checked to decode as go-git decodes trees.
    pub(crate) fn tree(&self, commit: &ResolvedCommit) -> Result<gix::Tree<'_>, ObjectError> {
        let object = self
            .0
            .try_find_object(commit.tree)
            .map_err(ObjectError::Find)?;
        let tree = match object {
            Some(object) if object.kind == gix::object::Kind::Tree => object.into_tree(),
            _ => return Err(ObjectError::NotFound),
        };
        RawTree::parse(&tree.data, self.0.object_hash().len_in_bytes())?;
        Ok(tree)
    }

    /// Walks `tree` recursively like go-git's TreeWalker: depth first, each
    /// directory entry before its contents. A subtree that cannot be read is
    /// reported as `UnreadableTree` and skipped.
    pub(crate) fn walk(&self, tree: &gix::Tree<'_>) -> Result<Vec<TreeEntry>, WalkError> {
        let hash_len = self.0.object_hash().len_in_bytes();
        // `tree` was checked when it was read.
        let root = RawTree::parse(&tree.data, hash_len).unwrap_or_default();
        let mut stack: Vec<(RawTree, usize)> = vec![(root, 0)];
        let mut base: Vec<u8> = Vec::new();
        let mut entries = Vec::new();

        while let Some(top) = stack.len().checked_sub(1) {
            if top > MAX_TREE_DEPTH {
                return Err(WalkError::MaxDepth);
            }
            let (frame, position) = &mut stack[top];
            let Some(entry) = frame.0.get(*position).cloned() else {
                stack.pop();
                base.truncate(base.rfind_byte(b'/').unwrap_or(0));
                continue;
            };
            *position += 1;

            if !entry.has_valid_name() {
                entries.push(TreeEntry {
                    path: TreePath::default(),
                    kind: entry.kind,
                    id: entry.id,
                });
                continue;
            }

            let mut path = base.clone();
            if !path.is_empty() {
                path.push(b'/');
            }
            path.extend_from_slice(&entry.name);

            if entry.kind != EntryKind::Other {
                entries.push(TreeEntry {
                    path: TreePath::from(BString::from(path)),
                    kind: entry.kind,
                    id: entry.id,
                });
                continue;
            }
            match self.subtree(entry.id) {
                Ok(subtree) => {
                    entries.push(TreeEntry {
                        path: TreePath::from(BString::from(path.clone())),
                        kind: EntryKind::Other,
                        id: entry.id,
                    });
                    stack.push((subtree, 0));
                    base = path;
                }
                Err(_) => entries.push(TreeEntry {
                    path: TreePath::from(BString::from(path)),
                    kind: EntryKind::UnreadableTree,
                    id: entry.id,
                }),
            }
        }
        Ok(entries)
    }

    /// The ignore rules of `tree` (Go `newIgnoreMatcher`); no ignore file
    /// means no rules.
    pub(crate) fn ignore_matcher(
        &self,
        tree: &gix::Tree<'_>,
    ) -> Result<IgnoreMatcher, IgnoreLoadError> {
        match self
            .file(tree, IGNORE_FILE)
            .map_err(IgnoreLoadError::Read)?
        {
            BlobContent::Found(content) => Ok(IgnoreMatcher::parse(&content)?),
            BlobContent::NotFound => Ok(IgnoreMatcher::default()),
        }
    }

    /// The .gitmodules file of `tree`; a file that cannot be read counts as
    /// absent, as go-git's lookup error is ignored.
    pub(crate) fn git_modules(
        &self,
        tree: &gix::Tree<'_>,
    ) -> Result<GitModulesFile, GitModulesError> {
        match self.file(tree, ".gitmodules") {
            Ok(BlobContent::Found(content)) => {
                Ok(GitModulesFile::Present(GitModules::parse(&content)?))
            }
            Ok(BlobContent::NotFound) | Err(_) => Ok(GitModulesFile::Absent),
        }
    }

    /// The size of blob `id` without reading it; an object of another kind
    /// counts as not found.
    pub(crate) fn blob_size(&self, id: ObjectId) -> Result<BlobSize, gix::Error> {
        Ok(match self.0.try_find_header(id)? {
            Some(header) if header.kind() == gix::object::Kind::Blob => {
                BlobSize::Known(header.size())
            }
            _ => BlobSize::NotFound,
        })
    }

    /// The content of blob `id`; an object of another kind counts as not found.
    pub(crate) fn blob(&self, id: ObjectId) -> Result<BlobContent, gix::Error> {
        Ok(match self.0.try_find_object(id)? {
            Some(object) if object.kind == gix::object::Kind::Blob => {
                BlobContent::Found(object.detach().data)
            }
            _ => BlobContent::NotFound,
        })
    }

    /// go-git's `Tree.File`: the blob at a slash-separated `path` below
    /// `tree`. Any failure to find the entry or read a directory on the way
    /// counts as not found; only reading the blob itself can fail.
    fn file(&self, tree: &gix::Tree<'_>, path: &str) -> Result<BlobContent, gix::Error> {
        let hash_len = self.0.object_hash().len_in_bytes();
        let Ok(mut current) = RawTree::parse(&tree.data, hash_len) else {
            return Ok(BlobContent::NotFound);
        };
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            let Some(entry) = current
                .0
                .iter()
                .find(|entry| entry.name.as_slice() == part.as_bytes())
            else {
                return Ok(BlobContent::NotFound);
            };
            if parts.peek().is_none() {
                return self.blob(entry.id);
            }
            current = match self.subtree(entry.id) {
                Ok(subtree) => subtree,
                Err(_) => return Ok(BlobContent::NotFound),
            };
        }
        Ok(BlobContent::NotFound)
    }

    /// Reads and decodes tree `id` (go-git `GetTree`).
    fn subtree(&self, id: ObjectId) -> Result<RawTree, ObjectError> {
        let object = self.0.try_find_object(id).map_err(ObjectError::Find)?;
        match object {
            Some(object) if object.kind == gix::object::Kind::Tree => Ok(RawTree::parse(
                &object.data,
                self.0.object_hash().len_in_bytes(),
            )?),
            _ => Err(ObjectError::NotFound),
        }
    }

    /// go-git's `ResolveRevision` for a plain reference name: the objects
    /// the name is a hash prefix of come first, then the first reference
    /// found by the rev-parse rules; the first candidate that is a commit, or
    /// an annotated tag of a commit, wins.
    fn resolve_revision(&self, revision: &str) -> Result<ResolvedCommit, ResolveError> {
        // go-git's revision scanner reads a NUL as the end.
        let revision = revision.split('\0').next().unwrap_or_default();
        if revision.is_empty() {
            return Err(ResolveError::NotFound);
        }
        let name = if revision == "@" {
            "HEAD"
        } else {
            Self::check_ref_format(revision)?;
            revision
        };

        let mut candidates = self.hash_prefix_candidates(name);
        for (prefix, suffix) in REF_REV_PARSE_RULES {
            let full_name = format!("{prefix}{name}{suffix}");
            let Ok(Some(mut reference)) = self.0.try_find_reference(full_name.as_str()) else {
                continue;
            };
            if reference.name().as_bstr() != full_name.as_bytes().as_bstr() {
                continue;
            }
            if let Ok(id) = reference.follow_to_object() {
                candidates.push(id.detach());
                break;
            }
        }

        for id in candidates {
            let Ok(Some(object)) = self.0.try_find_object(id) else {
                continue;
            };
            match object.kind {
                gix::object::Kind::Commit => {
                    if let Ok(commit) = self.commit(id) {
                        return Ok(commit);
                    }
                }
                gix::object::Kind::Tag => {
                    let tag = object.into_tag();
                    let (Ok(target), Ok(decoded)) = (tag.target_id(), tag.decode()) else {
                        continue;
                    };
                    if decoded.target_kind != gix::object::Kind::Commit {
                        return Err(ResolveError::Object(ObjectError::Unsupported));
                    }
                    return Ok(self.commit(target.detach())?);
                }
                gix::object::Kind::Blob | gix::object::Kind::Tree => {}
            }
        }
        Err(ResolveError::NotFound)
    }

    /// go-git's revision parser for a name without revision operators,
    /// following git-check-ref-format. Names with "@", ":", "~" or "^" are
    /// revision expressions go-git rejects as a branch name.
    fn check_ref_format(name: &str) -> Result<(), ResolveError> {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Token {
            Dot,
            Slash,
            Other,
            Start,
        }
        if name.contains(['@', ':', '~', '^']) {
            return Err(ResolveError::InvalidRevision(
                "reference must be defined once at the beginning",
            ));
        }
        let mut previous = Token::Start;
        let mut buffer = String::with_capacity(name.len());
        for rune in name.chars() {
            match rune {
                '\\' | '?' | '*' | '[' => {
                    return Err(ResolveError::InvalidRevision(
                        "must not contain a forbidden character",
                    ));
                }
                _ if rune.is_whitespace() => {
                    return Err(ResolveError::InvalidRevision("must not contain a space"));
                }
                _ if rune.is_control() => {
                    return Err(ResolveError::InvalidRevision(
                        "must not contain a control character",
                    ));
                }
                _ => {}
            }
            let token = match rune {
                '.' => Token::Dot,
                '/' => Token::Slash,
                _ => Token::Other,
            };
            if token != Token::Other && buffer.is_empty() {
                return Err(ResolveError::InvalidRevision(
                    "must not start with \".\" or \"/\"",
                ));
            }
            if token == Token::Dot && previous == Token::Slash {
                return Err(ResolveError::InvalidRevision("must not contain \"/.\""));
            }
            if previous == Token::Dot && token == Token::Dot {
                return Err(ResolveError::InvalidRevision("must not contain \"..\""));
            }
            if previous == Token::Slash && token == Token::Slash {
                return Err(ResolveError::InvalidRevision(
                    "must not contain consecutive \"/\"",
                ));
            }
            if token == Token::Slash && buffer.len() > 4 && buffer.ends_with(".lock") {
                return Err(ResolveError::InvalidRevision("cannot end with \".lock\""));
            }
            buffer.push(rune);
            previous = token;
        }
        match previous {
            Token::Slash => Err(ResolveError::InvalidRevision("must not end with \"/\"")),
            Token::Dot => Err(ResolveError::InvalidRevision("must not end with \".\"")),
            _ if buffer.len() > 4 && buffer.ends_with(".lock") => {
                Err(ResolveError::InvalidRevision("cannot end with \".lock\""))
            }
            _ => Ok(()),
        }
    }

    /// go-git's `resolveHashPrefix`: a full hex id, or every object whose id
    /// starts with the given hex digits. Lookup errors give no candidates.
    fn hash_prefix_candidates(&self, text: &str) -> Vec<ObjectId> {
        let hex_len = self.0.object_hash().len_in_hex();
        if text.len() == hex_len {
            return ObjectId::from_hex(text.as_bytes())
                .map(|id| vec![id])
                .unwrap_or_default();
        }
        let even = &text.as_bytes()[..text.len() & !1];
        let mut prefix = Vec::with_capacity(even.len() / 2);
        for pair in even.chunks(2) {
            let (Some(high), Some(low)) = (
                char::from(pair[0]).to_digit(16),
                char::from(pair[1]).to_digit(16),
            ) else {
                return Vec::new();
            };
            prefix.push(u8::try_from(high * 16 + low).unwrap_or_default());
        }
        let Ok(objects) = self.0.objects.store_ref().iter() else {
            return Vec::new();
        };
        let mut candidates = Vec::new();
        for id in objects {
            let Ok(id) = id else {
                return Vec::new();
            };
            if id.as_slice().starts_with(&prefix)
                && (even.len() == text.len() || id.to_string().starts_with(text))
            {
                candidates.push(id);
            }
        }
        candidates
    }
}

impl RawTree {
    /// Decodes a tree object as go-git does: "<octal mode> <name>\0<id>"
    /// entries, modes canonicalized.
    fn parse(data: &[u8], hash_len: usize) -> Result<RawTree, MalformedTree> {
        let mut entries = Vec::new();
        let mut rest = data;
        while !rest.is_empty() {
            let Some(space) = rest.find_byte(b' ') else {
                return Err(MalformedTree::MissingModeTerminator);
            };
            let mode_text = &rest[..space];
            rest = &rest[space + 1..];
            if mode_text.is_empty() || !mode_text.iter().all(|b| (b'0'..=b'7').contains(b)) {
                return Err(MalformedTree::MalformedMode);
            }
            let mode = std::str::from_utf8(mode_text)
                .ok()
                .and_then(|text| u32::from_str_radix(text, 8).ok())
                .ok_or(MalformedTree::MalformedMode)?;

            let Some(nul) = rest.find_byte(0) else {
                return Err(MalformedTree::MissingFilenameTerminator);
            };
            if nul == 0 {
                return Err(MalformedTree::EmptyFilename);
            }
            let name = BString::from(&rest[..nul]);
            rest = &rest[nul + 1..];

            if rest.len() < hash_len {
                return Err(MalformedTree::TruncatedObjectId);
            }
            let id = ObjectId::from_bytes_or_panic(&rest[..hash_len]);
            rest = &rest[hash_len..];

            let kind = match mode & 0o170000 {
                0o040000 => EntryKind::Other,
                0o100000 | 0o120000 => EntryKind::File,
                _ => EntryKind::Submodule,
            };
            entries.push(RawEntry { kind, name, id });
        }
        Ok(RawTree(entries))
    }
}

impl RawEntry {
    /// go-git's `ValidTreePath` for the entry name: no control characters,
    /// no "." or ".." component, and no component that is ".git" or an
    /// HFS+ or NTFS spelling of it.
    fn has_valid_name(&self) -> bool {
        if self.name.iter().any(|&b| b < 0x20 || b == 0x7f) {
            return false;
        }
        let mut parts = self
            .name
            .split(|&b| b == b'/' || b == b'\\')
            .filter(|part| !part.is_empty())
            .peekable();
        if parts.peek().is_none() {
            return false;
        }
        parts.all(|part| {
            part != b"."
                && part != b".."
                && !Self::is_dot_git_name(part)
                && !Self::is_hfs_dot_git(part)
                && !Self::is_ntfs_dot_git(part)
        })
    }

    fn is_dot_git_name(part: &[u8]) -> bool {
        part.eq_ignore_ascii_case(b".git") || part.eq_ignore_ascii_case(b"git~1")
    }

    /// go-git's `IsHFSDotGit`: ".git" with HFS+-ignored code points anywhere.
    fn is_hfs_dot_git(part: &[u8]) -> bool {
        let mut runes = part.chars().filter(|rune| !HFS_IGNORED.contains(rune));
        if runes.next() != Some('.') {
            return false;
        }
        for expected in ['g', 'i', 't'] {
            match runes.next() {
                Some(rune) if rune.is_ascii() && rune.to_ascii_lowercase() == expected => {}
                _ => return false,
            }
        }
        runes.next().is_none()
    }

    /// go-git's `IsNTFSDotGit`: ".git" or "git~1" followed only by spaces and
    /// periods, or by an alternate data stream.
    fn is_ntfs_dot_git(part: &[u8]) -> bool {
        let start = if part.len() >= 4 && part[0] == b'.' && part[1..4].eq_ignore_ascii_case(b"git")
        {
            4
        } else if part.len() >= 5 && part[..3].eq_ignore_ascii_case(b"git") && &part[3..5] == b"~1"
        {
            5
        } else {
            return false;
        };
        for &b in &part[start..] {
            if b == b':' {
                return true;
            }
            if b != b'.' && b != b' ' {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
pub(crate) mod tests {
    pub(crate) use gix::objs::tree::EntryKind as Mode;

    use super::*;

    /// A bare repository built in-process with gix.
    pub(crate) struct Fixture {
        git: gix::Repository,
    }

    impl Fixture {
        pub(crate) fn init(dir: &Path) -> Fixture {
            Fixture {
                git: gix::init_bare(dir).expect("init bare repository"),
            }
        }

        pub(crate) fn repo(&self) -> GitRepo {
            GitRepo::open(self.git.git_dir()).expect("open repository")
        }

        pub(crate) fn blob(&self, content: &[u8]) -> ObjectId {
            self.git.write_blob(content).expect("write blob").detach()
        }

        pub(crate) fn tree(&self, entries: &[(Mode, &str, ObjectId)]) -> ObjectId {
            let tree = gix::objs::Tree {
                entries: entries
                    .iter()
                    .map(|(mode, name, oid)| gix::objs::tree::Entry {
                        mode: (*mode).into(),
                        filename: (*name).into(),
                        oid: *oid,
                    })
                    .collect(),
            };
            self.git.write_object(&tree).expect("write tree").detach()
        }

        pub(crate) fn raw_tree(&self, data: &[u8]) -> ObjectId {
            use gix::objs::Write as _;
            self.git
                .objects
                .write_buf(gix::objs::Kind::Tree, data)
                .expect("write raw tree")
        }

        pub(crate) fn commit(&self, tree: ObjectId, seconds: i64, offset: i32) -> ObjectId {
            let signature = gix::actor::Signature {
                name: "Tester".into(),
                email: "tester@example.com".into(),
                time: gix::date::Time { seconds, offset },
            };
            let commit = gix::objs::Commit {
                tree,
                parents: Default::default(),
                author: signature.clone(),
                committer: signature,
                encoding: None,
                message: "message\n".into(),
                extra_headers: Vec::new(),
            };
            self.git
                .write_object(&commit)
                .expect("write commit")
                .detach()
        }

        fn tag(&self, target: ObjectId, target_kind: gix::objs::Kind) -> ObjectId {
            let tag = gix::objs::Tag {
                target,
                target_kind,
                name: "annotated".into(),
                tagger: None,
                message: "tag\n".into(),
                signature: None,
            };
            self.git.write_object(&tag).expect("write tag").detach()
        }

        pub(crate) fn set_ref(&self, name: &str, id: ObjectId) {
            let path = self.git.git_dir().join(name);
            std::fs::create_dir_all(path.parent().expect("refs have a parent"))
                .expect("create ref dir");
            std::fs::write(path, format!("{id}\n")).expect("write ref");
        }
    }

    fn raw_entry(mode: &str, name: &[u8], id: ObjectId) -> Vec<u8> {
        let mut bytes = mode.as_bytes().to_vec();
        bytes.push(b' ');
        bytes.extend_from_slice(name);
        bytes.push(0);
        bytes.extend_from_slice(id.as_slice());
        bytes
    }

    fn entry(name: &[u8]) -> RawEntry {
        RawEntry {
            kind: EntryKind::File,
            name: BString::from(name),
            id: ObjectId::null(gix::hash::Kind::Sha1),
        }
    }

    fn rejection(name: &str) -> Option<&'static str> {
        match GitRepo::check_ref_format(name) {
            Ok(()) => None,
            Err(ResolveError::InvalidRevision(reason)) => Some(reason),
            Err(other) => panic!("unexpected error {other:?}"),
        }
    }

    fn branch(name: &str) -> BranchName {
        BranchName(name.to_owned())
    }

    fn walked_paths(repo: &GitRepo, root: ObjectId) -> Vec<(String, EntryKind)> {
        let tree = repo.tree(&root_tree(root)).expect("read tree");
        repo.walk(&tree)
            .expect("walk tree")
            .into_iter()
            .map(|entry| (entry.path.to_string(), entry.kind))
            .collect()
    }

    pub(crate) fn root_tree(root: ObjectId) -> ResolvedCommit {
        ResolvedCommit {
            id: root,
            tree: root,
            committed: Timestamp::default(),
        }
    }

    const ID: [u8; 20] = [0xab; 20];

    #[test]
    fn decodes_tree_entries_and_canonicalizes_modes() {
        let id = ObjectId::from_bytes_or_panic(&ID);
        let data: Vec<u8> = [
            raw_entry("100644", b"a", id),
            raw_entry("100755", b"b", id),
            raw_entry("120000", b"c", id),
            raw_entry("40000", b"d", id),
            raw_entry("160000", b"e", id),
            raw_entry("644", b"f", id),
        ]
        .concat();
        let tree = RawTree::parse(&data, 20).expect("the tree decodes");
        assert_eq!(
            tree.0
                .iter()
                .map(|entry| (entry.name.to_string(), entry.kind, entry.id))
                .collect::<Vec<_>>(),
            vec![
                ("a".to_owned(), EntryKind::File, id),
                ("b".to_owned(), EntryKind::File, id),
                ("c".to_owned(), EntryKind::File, id),
                ("d".to_owned(), EntryKind::Other, id),
                ("e".to_owned(), EntryKind::Submodule, id),
                ("f".to_owned(), EntryKind::Submodule, id),
            ]
        );
    }

    #[test]
    fn empty_tree_data_decodes_to_no_entries() {
        assert!(RawTree::parse(b"", 20).expect("decodes").0.is_empty());
    }

    #[test]
    fn tree_entry_without_space_is_missing_its_mode_terminator() {
        assert_eq!(
            RawTree::parse(b"100644", 20).map(|_| ()),
            Err(MalformedTree::MissingModeTerminator)
        );
    }

    #[test]
    fn non_octal_or_empty_mode_is_malformed() {
        for data in [
            &b"100648 a\0"[..],
            b" a\0",
            b"10x644 a\0",
            b"77777777777777 a\0",
        ] {
            assert_eq!(
                RawTree::parse(data, 20).map(|_| ()),
                Err(MalformedTree::MalformedMode),
                "{data:?}"
            );
        }
    }

    #[test]
    fn tree_entry_without_nul_is_missing_its_filename_terminator() {
        assert_eq!(
            RawTree::parse(b"100644 name", 20).map(|_| ()),
            Err(MalformedTree::MissingFilenameTerminator)
        );
    }

    #[test]
    fn tree_entry_with_empty_name_is_malformed() {
        assert_eq!(
            RawTree::parse(
                &raw_entry("100644", b"", ObjectId::from_bytes_or_panic(&ID)),
                20
            )
            .map(|_| ()),
            Err(MalformedTree::EmptyFilename)
        );
    }

    #[test]
    fn tree_entry_with_short_id_is_truncated() {
        let mut data = b"100644 a\0".to_vec();
        data.extend_from_slice(&ID[..19]);
        assert_eq!(
            RawTree::parse(&data, 20).map(|_| ()),
            Err(MalformedTree::TruncatedObjectId)
        );
    }

    #[test]
    fn ordinary_names_are_valid() {
        for name in [
            &b"a"[..],
            b".gitignore",
            b".github",
            b"git~10",
            b"a/b",
            b"\xff",
        ] {
            assert!(entry(name).has_valid_name(), "{name:?}");
        }
    }

    #[test]
    fn control_characters_make_a_name_invalid() {
        for name in [&b"a\x01"[..], b"\x7f", b"a\tb"] {
            assert!(!entry(name).has_valid_name(), "{name:?}");
        }
    }

    #[test]
    fn dot_and_dot_dot_components_are_invalid() {
        for name in [&b"."[..], b"..", b"a/..", b"./a"] {
            assert!(!entry(name).has_valid_name(), "{name:?}");
        }
    }

    #[test]
    fn names_without_components_are_invalid() {
        for name in [&b"/"[..], b"\\", b"//"] {
            assert!(!entry(name).has_valid_name(), "{name:?}");
        }
    }

    #[test]
    fn dot_git_spellings_are_invalid() {
        for name in [
            &b".git"[..],
            b".GIT",
            b"GIT~1",
            b"a/.git",
            b"a\\.Git",
            ".g\u{200c}it".as_bytes(),
            "\u{feff}.git".as_bytes(),
            b".git.",
            b".git ",
            b".git::$INDEX_ALLOCATION",
            b"git~1. .",
        ] {
            assert!(!entry(name).has_valid_name(), "{:?}", BString::from(name));
        }
    }

    #[test]
    fn plain_branch_names_pass_ref_format() {
        for name in ["main", "feature/x", "v1.0", "a.b/c-d_e"] {
            assert_eq!(rejection(name), None, "{name}");
        }
    }

    #[test]
    fn revision_operators_are_rejected() {
        for name in ["a@b", "a:b", "a~1", "a^"] {
            assert_eq!(
                rejection(name),
                Some("reference must be defined once at the beginning"),
                "{name}"
            );
        }
    }

    #[test]
    fn forbidden_characters_are_rejected() {
        for name in ["a\\b", "a?", "a*", "a[b"] {
            assert_eq!(
                rejection(name),
                Some("must not contain a forbidden character"),
                "{name}"
            );
        }
    }

    #[test]
    fn whitespace_and_control_characters_are_rejected() {
        assert_eq!(rejection("a b"), Some("must not contain a space"));
        assert_eq!(rejection("a\tb"), Some("must not contain a space"));
        assert_eq!(rejection("a\u{3000}b"), Some("must not contain a space"));
        assert_eq!(
            rejection("a\u{1}b"),
            Some("must not contain a control character")
        );
    }

    #[test]
    fn misplaced_dots_and_slashes_are_rejected() {
        assert_eq!(rejection(".a"), Some("must not start with \".\" or \"/\""));
        assert_eq!(rejection("/a"), Some("must not start with \".\" or \"/\""));
        assert_eq!(rejection("a/.b"), Some("must not contain \"/.\""));
        assert_eq!(rejection("a..b"), Some("must not contain \"..\""));
        assert_eq!(
            rejection("a//b"),
            Some("must not contain consecutive \"/\"")
        );
        assert_eq!(rejection("a/"), Some("must not end with \"/\""));
        assert_eq!(rejection("a."), Some("must not end with \".\""));
    }

    #[test]
    fn lock_suffix_is_rejected_at_the_end_of_any_component() {
        assert_eq!(rejection("a.lock"), Some("cannot end with \".lock\""));
        assert_eq!(rejection("a.lock/b"), Some("cannot end with \".lock\""));
        assert_eq!(rejection("a.locked"), None);
    }

    #[test]
    fn opening_a_missing_directory_fails_as_not_existing() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(matches!(
            GitRepo::open(&dir.path().join("absent")),
            Err(OpenError::NotExists)
        ));
    }

    #[test]
    fn opening_a_plain_directory_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(matches!(GitRepo::open(dir.path()), Err(OpenError::Gix(_))));
    }

    #[test]
    fn git_dir_of_a_bare_repository_is_the_repository() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        assert_eq!(
            fixture.repo().git_dir().canonicalize().expect("canonical"),
            temp.path().canonicalize().expect("canonical")
        );
    }

    #[test]
    fn resolves_a_branch_to_its_commit_tree_and_time() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let tree = fixture.tree(&[(Mode::Blob, "a", fixture.blob(b"a"))]);
        let commit = fixture.commit(tree, 1_700_000_000, 3600);
        fixture.set_ref("refs/heads/main", commit);
        let resolved = fixture.repo().resolve(&branch("main")).expect("resolves");
        let offset = chrono::FixedOffset::east_opt(3600).expect("valid offset");
        assert_eq!(
            resolved,
            ResolvedCommit {
                id: commit,
                tree,
                committed: Timestamp::from(
                    chrono::DateTime::from_timestamp(1_700_000_000, 0)
                        .expect("valid time")
                        .with_timezone(&offset)
                ),
            }
        );
    }

    #[test]
    fn resolves_full_and_partial_reference_names() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let commit = fixture.commit(fixture.tree(&[]), 1, 0);
        fixture.set_ref("refs/heads/main", commit);
        let repo = fixture.repo();
        for name in ["refs/heads/main", "heads/main"] {
            assert_eq!(
                repo.resolve(&branch(name)).expect("resolves").id,
                commit,
                "{name}"
            );
        }
    }

    #[test]
    fn tag_wins_over_branch_of_the_same_name() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let tagged = fixture.commit(fixture.tree(&[]), 1, 0);
        let branched = fixture.commit(fixture.tree(&[]), 2, 0);
        fixture.set_ref("refs/tags/x", tagged);
        fixture.set_ref("refs/heads/x", branched);
        assert_eq!(
            fixture.repo().resolve(&branch("x")).expect("resolves").id,
            tagged
        );
    }

    #[test]
    fn resolves_a_remote_name_through_its_head() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let commit = fixture.commit(fixture.tree(&[]), 1, 0);
        fixture.set_ref("refs/remotes/origin/HEAD", commit);
        assert_eq!(
            fixture
                .repo()
                .resolve(&branch("origin"))
                .expect("resolves")
                .id,
            commit
        );
    }

    #[test]
    fn at_sign_alone_resolves_head() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let commit = fixture.commit(fixture.tree(&[]), 1, 0);
        fixture.set_ref("refs/heads/trunk", commit);
        std::fs::write(temp.path().join("HEAD"), "ref: refs/heads/trunk\n").expect("write HEAD");
        assert_eq!(
            fixture.repo().resolve(&branch("@")).expect("resolves").id,
            commit
        );
    }

    #[test]
    fn resolves_full_and_abbreviated_commit_ids() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let commit = fixture.commit(fixture.tree(&[]), 1, 0);
        let repo = fixture.repo();
        let hex = commit.to_string();
        for text in [hex.as_str(), &hex[..8], &hex[..7]] {
            assert_eq!(
                repo.resolve(&branch(text)).expect("resolves").id,
                commit,
                "{text}"
            );
        }
    }

    #[test]
    fn name_is_cut_at_a_nul() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let commit = fixture.commit(fixture.tree(&[]), 1, 0);
        fixture.set_ref("refs/heads/main", commit);
        assert_eq!(
            fixture
                .repo()
                .resolve(&branch("main\0junk"))
                .expect("resolves")
                .id,
            commit
        );
    }

    #[test]
    fn annotated_tag_resolves_to_its_commit() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let commit = fixture.commit(fixture.tree(&[]), 1, 0);
        fixture.set_ref("refs/tags/v1", fixture.tag(commit, gix::objs::Kind::Commit));
        assert_eq!(
            fixture.repo().resolve(&branch("v1")).expect("resolves").id,
            commit
        );
    }

    #[test]
    fn annotated_tag_of_a_tree_is_unsupported() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let tree = fixture.tree(&[]);
        fixture.set_ref("refs/tags/v1", fixture.tag(tree, gix::objs::Kind::Tree));
        let repo = fixture.repo();
        assert!(matches!(
            repo.resolve_revision("v1"),
            Err(ResolveError::Object(ObjectError::Unsupported))
        ));
        // The retry under refs/heads/ finds nothing and has the last word.
        assert!(matches!(
            repo.resolve(&branch("v1")),
            Err(ResolveError::NotFound)
        ));
    }

    #[test]
    fn reference_to_a_blob_is_not_found() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        fixture.set_ref("refs/heads/blob", fixture.blob(b"x"));
        assert!(matches!(
            fixture.repo().resolve(&branch("blob")),
            Err(ResolveError::NotFound)
        ));
    }

    #[test]
    fn unknown_and_empty_names_are_not_found() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let repo = fixture.repo();
        for name in ["missing", "", "0000000000000000000000000000000000000000"] {
            assert!(
                matches!(repo.resolve(&branch(name)), Err(ResolveError::NotFound)),
                "{name}"
            );
        }
    }

    #[test]
    fn malformed_branch_name_is_an_invalid_revision() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        assert!(matches!(
            fixture.repo().resolve(&branch("a@b")),
            Err(ResolveError::InvalidRevision(
                "reference must be defined once at the beginning"
            ))
        ));
    }

    #[test]
    fn commit_lookup_of_another_object_kind_is_not_found() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let blob = fixture.blob(b"x");
        assert!(matches!(
            fixture.repo().commit(blob),
            Err(ObjectError::NotFound)
        ));
    }

    #[test]
    fn tree_that_go_git_cannot_decode_is_malformed() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let broken = fixture.raw_tree(&raw_entry(
            "100644",
            b"",
            ObjectId::from_bytes_or_panic(&ID),
        ));
        let repo = fixture.repo();
        assert!(matches!(
            repo.tree(&root_tree(broken)),
            Err(ObjectError::Malformed(MalformedTree::EmptyFilename))
        ));
    }

    #[test]
    fn tree_lookup_of_a_missing_or_non_tree_object_is_not_found() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let blob = fixture.blob(b"x");
        let repo = fixture.repo();
        assert!(matches!(
            repo.tree(&root_tree(blob)),
            Err(ObjectError::NotFound)
        ));
        let missing = ObjectId::from_bytes_or_panic(&ID);
        assert!(matches!(
            repo.tree(&root_tree(missing)),
            Err(ObjectError::NotFound)
        ));
    }

    #[test]
    fn walks_depth_first_with_each_directory_before_its_contents() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let blob = fixture.blob(b"x");
        let inner = fixture.tree(&[(Mode::Blob, "c.txt", blob)]);
        let dir = fixture.tree(&[(Mode::Blob, "b.txt", blob), (Mode::Tree, "inner", inner)]);
        let root = fixture.tree(&[
            (Mode::Blob, "a.txt", blob),
            (Mode::Tree, "dir", dir),
            (Mode::Link, "link", blob),
            (Mode::BlobExecutable, "run.sh", blob),
            (Mode::Commit, "sub", ObjectId::from_bytes_or_panic(&ID)),
        ]);
        assert_eq!(
            walked_paths(&fixture.repo(), root),
            vec![
                ("a.txt".to_owned(), EntryKind::File),
                ("dir".to_owned(), EntryKind::Other),
                ("dir/b.txt".to_owned(), EntryKind::File),
                ("dir/inner".to_owned(), EntryKind::Other),
                ("dir/inner/c.txt".to_owned(), EntryKind::File),
                ("link".to_owned(), EntryKind::File),
                ("run.sh".to_owned(), EntryKind::File),
                ("sub".to_owned(), EntryKind::Submodule),
            ]
        );
    }

    #[test]
    fn missing_subtree_is_reported_unreadable_and_skipped() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let blob = fixture.blob(b"x");
        let root = fixture.tree(&[
            (Mode::Tree, "gone", ObjectId::from_bytes_or_panic(&ID)),
            (Mode::Blob, "z.txt", blob),
        ]);
        assert_eq!(
            walked_paths(&fixture.repo(), root),
            vec![
                ("gone".to_owned(), EntryKind::UnreadableTree),
                ("z.txt".to_owned(), EntryKind::File),
            ]
        );
    }

    #[test]
    fn undecodable_subtree_is_reported_unreadable() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let broken = fixture.raw_tree(b"100644 no-nul");
        let root = fixture.tree(&[(Mode::Tree, "broken", broken)]);
        assert_eq!(
            walked_paths(&fixture.repo(), root),
            vec![("broken".to_owned(), EntryKind::UnreadableTree)]
        );
    }

    #[test]
    fn entries_with_invalid_names_come_with_an_empty_path() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let blob = fixture.blob(b"x");
        let data = [
            raw_entry("100644", b".git", blob),
            raw_entry("100644", b"ok", blob),
        ]
        .concat();
        let root = fixture.raw_tree(&data);
        let repo = fixture.repo();
        let tree = repo.tree(&root_tree(root)).expect("read tree");
        assert_eq!(
            repo.walk(&tree).expect("walk tree"),
            vec![
                TreeEntry {
                    path: TreePath::default(),
                    kind: EntryKind::File,
                    id: blob,
                },
                TreeEntry {
                    path: TreePath::from(BString::from("ok")),
                    kind: EntryKind::File,
                    id: blob,
                },
            ]
        );
    }

    #[test]
    fn walk_accepts_the_maximum_tree_depth() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let mut root = fixture.tree(&[]);
        for _ in 0..MAX_TREE_DEPTH {
            root = fixture.tree(&[(Mode::Tree, "d", root)]);
        }
        assert_eq!(walked_paths(&fixture.repo(), root).len(), MAX_TREE_DEPTH);
    }

    #[test]
    fn walk_fails_beyond_the_maximum_tree_depth() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let mut root = fixture.tree(&[]);
        for _ in 0..=MAX_TREE_DEPTH {
            root = fixture.tree(&[(Mode::Tree, "d", root)]);
        }
        let repo = fixture.repo();
        let tree = repo.tree(&root_tree(root)).expect("read tree");
        assert_eq!(repo.walk(&tree), Err(WalkError::MaxDepth));
    }

    #[test]
    fn ignore_file_in_the_tree_provides_ignore_rules() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let ignore = fixture.tree(&[(Mode::Blob, "ignore", fixture.blob(b"vendor/\n"))]);
        let root = fixture.tree(&[(Mode::Tree, ".sourcegraph", ignore)]);
        let repo = fixture.repo();
        let tree = repo.tree(&root_tree(root)).expect("read tree");
        let matcher = repo.ignore_matcher(&tree).expect("rules load");
        assert_eq!(
            matcher.matches(&TreePath::from(BString::from("vendor/a.go"))),
            crate::ignore::IgnoreVerdict::Ignored
        );
    }

    #[test]
    fn tree_without_ignore_file_ignores_nothing() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let root = fixture.tree(&[(Mode::Blob, ".sourcegraph", fixture.blob(b"vendor/\n"))]);
        let repo = fixture.repo();
        let tree = repo.tree(&root_tree(root)).expect("read tree");
        let matcher = repo.ignore_matcher(&tree).expect("rules load");
        assert_eq!(
            matcher.matches(&TreePath::from(BString::from("vendor/a.go"))),
            crate::ignore::IgnoreVerdict::Kept
        );
    }

    #[test]
    fn invalid_ignore_file_fails_to_load() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let ignore = fixture.tree(&[(Mode::Blob, "ignore", fixture.blob(b"[\n"))]);
        let root = fixture.tree(&[(Mode::Tree, ".sourcegraph", ignore)]);
        let repo = fixture.repo();
        let tree = repo.tree(&root_tree(root)).expect("read tree");
        assert!(matches!(
            repo.ignore_matcher(&tree),
            Err(IgnoreLoadError::Parse(IgnoreParseError::Glob(_)))
        ));
    }

    #[test]
    fn gitmodules_file_is_read_from_the_tree() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let modules = fixture.blob(b"[submodule \"lib\"]\n\tpath = lib\n\turl = ../lib.git\n");
        let root = fixture.tree(&[(Mode::Blob, ".gitmodules", modules)]);
        let repo = fixture.repo();
        let tree = repo.tree(&root_tree(root)).expect("read tree");
        let Ok(GitModulesFile::Present(modules)) = repo.git_modules(&tree) else {
            panic!(".gitmodules is present");
        };
        assert!(matches!(
            modules.url(&TreePath::from(BString::from("lib"))),
            crate::submodule::SubmoduleEntry::Declared(_)
        ));
    }

    #[test]
    fn tree_without_gitmodules_has_none() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let root = fixture.tree(&[]);
        let repo = fixture.repo();
        let tree = repo.tree(&root_tree(root)).expect("read tree");
        assert!(matches!(
            repo.git_modules(&tree),
            Ok(GitModulesFile::Absent)
        ));
    }

    #[test]
    fn malformed_gitmodules_fails() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let root = fixture.tree(&[(
            Mode::Blob,
            ".gitmodules",
            fixture.blob(b"[submodule \"x\"\n"),
        )]);
        let repo = fixture.repo();
        let tree = repo.tree(&root_tree(root)).expect("read tree");
        assert!(repo.git_modules(&tree).is_err());
    }

    #[test]
    fn blob_size_and_content_are_read_without_other_kinds() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let blob = fixture.blob(b"hello");
        let tree = fixture.tree(&[]);
        let missing = ObjectId::from_bytes_or_panic(&ID);
        let repo = fixture.repo();
        assert_eq!(repo.blob_size(blob).expect("lookup"), BlobSize::Known(5));
        assert_eq!(
            repo.blob(blob).expect("lookup"),
            BlobContent::Found(b"hello".to_vec())
        );
        for id in [tree, missing] {
            assert_eq!(repo.blob_size(id).expect("lookup"), BlobSize::NotFound);
            assert_eq!(repo.blob(id).expect("lookup"), BlobContent::NotFound);
        }
    }
}
