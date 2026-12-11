use std::{
    collections::{BTreeMap, HashMap, hash_map::Entry},
    rc::Rc,
};

use bstr::BString;
use gix::ObjectId;
use zoekt_index::{
    BranchName, Document, DocumentContent, FileName, GoUrl, Indexability, SkipReason, SubRepoPath,
};

use crate::{
    ignore::{IgnoreMatcher, IgnoreVerdict},
    repo::{
        BlobContent, BlobSize, EntryKind, GitRepo, IgnoreLoadError, ObjectError, OpenError,
        TreeEntry, WalkError,
    },
    repo_cache::RepoCache,
    submodule::{
        BaseUrl, GitModules, GitModulesError, GitModulesFile, SubmoduleEntry, SubmoduleUrlError,
    },
    tree_path::TreePath,
};

/// The directory of the ignore file; a tree there that cannot be read fails
/// the walk, since its rules would be lost.
const IGNORE_DIR: &[u8] = b".sourcegraph";

/// A repository files are read from, with the URL it is known by.
#[derive(Debug)]
pub(crate) struct Source {
    pub(crate) repo: Rc<GitRepo>,
    pub(crate) url: BaseUrl,
}

/// A blob at a location in the indexed tree, and the sub-repository it
/// comes from (Go `fileKey`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct FileKey {
    pub(crate) sub_repo_path: TreePath,
    pub(crate) path: TreePath,
    pub(crate) id: ObjectId,
}

/// Where a blob can be read, and the branches that contain it.
#[derive(Debug, Clone)]
pub(crate) struct BlobLocation {
    pub(crate) source: Rc<Source>,
    pub(crate) branches: Vec<BranchName>,
}

/// Walks commit trees of one repository, collecting the files to index and
/// recursing into submodules through the repository cache.
#[derive(Debug)]
pub(crate) struct RepoWalker<'c> {
    files: HashMap<FileKey, BlobLocation>,
    source: Rc<Source>,
    submodules: GitModules,
    cache: &'c mut RepoCache,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SubmoduleError {
    #[error("no submodule entry for {}", match .base { BaseUrl::Known(u) => format!("{:?}", u.to_string()), BaseUrl::Unknown => "unknown base URL".to_owned() })]
    NoEntry { base: BaseUrl },
    #[error(transparent)]
    Url(#[from] SubmoduleUrlError),
    #[error(transparent)]
    Open(#[from] OpenError),
    #[error(transparent)]
    Object(#[from] ObjectError),
    #[error(transparent)]
    Collect(#[from] CollectError),
}

#[derive(Debug, thiserror::Error)]
pub enum CollectError {
    #[error("read submodule map")]
    Modules(#[source] GitModulesError),
    #[error("load ignore rules")]
    Ignore(#[source] IgnoreLoadError),
    #[error("cannot read tree {path} ({id})")]
    IgnoreTree { path: BString, id: ObjectId },
    #[error("walk tree")]
    Walk(#[source] WalkError),
}

impl FileKey {
    /// The path of the file in the indexed tree (Go `FullPath`).
    pub(crate) fn full_path(&self) -> TreePath {
        self.sub_repo_path.join(&self.path)
    }

    /// The key of this file as seen from the superproject that has its
    /// repository as a submodule at `submodule`.
    fn nested_in(self, submodule: &TreePath) -> FileKey {
        FileKey {
            sub_repo_path: submodule.join(&self.sub_repo_path),
            path: self.path,
            id: self.id,
        }
    }
}

impl BlobLocation {
    /// The document for the blob at `key` read through gix (Go
    /// `createDocument`). A blob that is missing (filtered out of a partial
    /// clone) or too large is a skipped document.
    pub(crate) fn document(&self, key: &FileKey) -> Result<Document, gix::Error> {
        let content = match self.source.repo.blob_size(key.id)? {
            BlobSize::NotFound => DocumentContent::Skipped(SkipReason::TooLarge),
            BlobSize::Known(size) => match SkipReason::for_size(size) {
                Indexability::Skipped(reason) => DocumentContent::Skipped(reason),
                Indexability::Indexable => match self.source.repo.blob(key.id)? {
                    BlobContent::Found(content) => DocumentContent::Bytes(content),
                    BlobContent::NotFound => DocumentContent::Skipped(SkipReason::TooLarge),
                },
            },
        };
        Ok(self.document_with(key, content))
    }

    /// The document for the blob at `key` with the given content.
    pub(crate) fn document_with(&self, key: &FileKey, content: DocumentContent) -> Document {
        Document {
            name: FileName::from(&key.full_path()),
            sub_repo_path: SubRepoPath::from(&key.sub_repo_path),
            branches: self.branches.clone(),
            content,
        }
    }
}

impl<'c> RepoWalker<'c> {
    pub(crate) fn new(source: Rc<Source>, cache: &'c mut RepoCache) -> RepoWalker<'c> {
        RepoWalker {
            files: HashMap::new(),
            source,
            submodules: GitModules::default(),
            cache,
        }
    }

    /// Collects the files of `tree` on `branch` (Go `CollectFiles`) and
    /// returns the commit of every submodule reached, by path. Files matched
    /// by the tree's ignore file are skipped; trees whose objects are missing
    /// are skipped and counted.
    pub(crate) fn collect_files(
        &mut self,
        tree: &gix::Tree<'_>,
        branch: &BranchName,
    ) -> Result<BTreeMap<TreePath, ObjectId>, CollectError> {
        self.load_submodules(tree).map_err(CollectError::Modules)?;
        let ignore = self
            .source
            .repo
            .ignore_matcher(tree)
            .map_err(CollectError::Ignore)?;
        let entries = self.source.repo.walk(tree).map_err(CollectError::Walk)?;

        let mut versions = BTreeMap::new();
        let mut skipped_trees = 0usize;
        for entry in entries {
            if entry.kind == EntryKind::UnreadableTree {
                if entry.path.as_bytes() == IGNORE_DIR {
                    return Err(CollectError::IgnoreTree {
                        path: BString::from(entry.path.as_bytes()),
                        id: entry.id,
                    });
                }
                skipped_trees += 1;
                continue;
            }
            self.handle_entry(entry, branch, &mut versions, &ignore);
        }
        if skipped_trees > 0 {
            tracing::info!(count = skipped_trees, branch = %branch.0, "skipped trees with missing git objects");
        }
        Ok(versions)
    }

    pub(crate) fn into_files(self) -> HashMap<FileKey, BlobLocation> {
        self.files
    }

    /// Reads the tree's .gitmodules (Go `parseModuleMap`). Without one, the
    /// submodules of the previous tree stay in place, as in Go.
    fn load_submodules(&mut self, tree: &gix::Tree<'_>) -> Result<(), GitModulesError> {
        if let GitModulesFile::Present(modules) = self.source.repo.git_modules(tree)? {
            self.submodules = modules;
        }
        Ok(())
    }

    /// Go `handleEntry`: submodules are followed (errors are logged and
    /// ignored), files that are not ignored are recorded for `branch`.
    fn handle_entry(
        &mut self,
        entry: TreeEntry,
        branch: &BranchName,
        versions: &mut BTreeMap<TreePath, ObjectId>,
        ignore: &IgnoreMatcher,
    ) {
        if entry.kind == EntryKind::Submodule
            && let Err(error) = self.handle_submodule(&entry.path, entry.id, branch, versions)
        {
            tracing::warn!(path = %entry.path, %error, "ignoring submodule error");
        }

        if entry.kind != EntryKind::File {
            return;
        }
        if ignore.matches(&entry.path) == IgnoreVerdict::Ignored {
            return;
        }

        let key = FileKey {
            sub_repo_path: TreePath::default(),
            path: entry.path,
            id: entry.id,
        };
        match self.files.entry(key) {
            Entry::Occupied(mut existing) => existing.get_mut().branches.push(branch.clone()),
            Entry::Vacant(vacant) => {
                vacant.insert(BlobLocation {
                    source: Rc::clone(&self.source),
                    branches: vec![branch.clone()],
                });
            }
        }
    }

    /// Go `handleSubmodule`: opens the submodule's repository from the
    /// cache, walks the commit the superproject records, and merges its files
    /// and submodule versions in below `path`.
    fn handle_submodule(
        &mut self,
        path: &TreePath,
        commit: ObjectId,
        branch: &BranchName,
        versions: &mut BTreeMap<TreePath, ObjectId>,
    ) -> Result<(), SubmoduleError> {
        let SubmoduleEntry::Declared(url) = self.submodules.url(path) else {
            return Err(SubmoduleError::NoEntry {
                base: self.source.url.clone(),
            });
        };
        let sub_url = url.resolve(&self.source.url)?;
        let repo = self.cache.open(&sub_url)?;
        let resolved = repo.commit(commit)?;
        let tree = repo.tree(&resolved)?;

        versions.insert(path.clone(), commit);

        // Go hands the sub-walker the URL as text and parses it again.
        let url = match sub_url.to_string().parse::<GoUrl>() {
            Ok(url) => BaseUrl::Known(Box::new(url)),
            Err(_) => BaseUrl::Unknown,
        };
        let source = Rc::new(Source {
            repo: Rc::clone(&repo),
            url,
        });
        let mut walker = RepoWalker::new(source, &mut *self.cache);
        let sub_versions = walker.collect_files(&tree, branch)?;
        for (key, location) in walker.into_files() {
            self.files.insert(key.nested_in(path), location);
        }
        for (sub_path, id) in sub_versions {
            versions.insert(path.join(&sub_path), id);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::{
        repo::tests::{Fixture, Mode, root_tree},
        repo_cache::RepoCacheDir,
    };

    fn tree_path(text: &str) -> TreePath {
        TreePath::from(BString::from(text))
    }

    fn branch(name: &str) -> BranchName {
        BranchName(name.to_owned())
    }

    fn source(fixture: &Fixture, url: &str) -> Rc<Source> {
        Rc::new(Source {
            repo: Rc::new(fixture.repo()),
            url: match url {
                "" => BaseUrl::Unknown,
                url => BaseUrl::Known(Box::new(url.parse().expect("the URL parses"))),
            },
        })
    }

    /// Each collected file's full path with the branches that contain it.
    type FileBranches = Vec<(String, Vec<String>)>;

    /// Collects the trees in order, each on its branch, and returns the files
    /// as (full path, branches) sorted by path, with the submodule versions
    /// of the last tree.
    fn collect(
        source: Rc<Source>,
        cache_dir: &Path,
        trees: &[(ObjectId, &str)],
    ) -> (FileBranches, BTreeMap<TreePath, ObjectId>) {
        let mut cache = RepoCache::new(RepoCacheDir::from(cache_dir.to_path_buf()));
        let repo = Rc::clone(&source.repo);
        let mut walker = RepoWalker::new(source, &mut cache);
        let mut versions = BTreeMap::new();
        for (root, name) in trees {
            let tree = repo.tree(&root_tree(*root)).expect("read tree");
            versions = walker
                .collect_files(&tree, &branch(name))
                .expect("collect files");
        }
        let mut files: FileBranches = walker
            .into_files()
            .into_iter()
            .map(|(key, location)| {
                (
                    key.full_path().to_string(),
                    location
                        .branches
                        .into_iter()
                        .map(|branch| branch.0)
                        .collect(),
                )
            })
            .collect();
        files.sort();
        (files, versions)
    }

    fn strings(files: &[(&str, &[&str])]) -> FileBranches {
        files
            .iter()
            .map(|(path, branches)| {
                (
                    (*path).to_owned(),
                    branches.iter().map(|branch| (*branch).to_owned()).collect(),
                )
            })
            .collect()
    }

    const MISSING: [u8; 20] = [0xab; 20];

    #[test]
    fn full_path_joins_the_sub_repository_and_the_path() {
        let key = FileKey {
            sub_repo_path: tree_path("lib"),
            path: tree_path("src/a.rs"),
            id: ObjectId::null(gix::hash::Kind::Sha1),
        };
        assert_eq!(key.full_path(), tree_path("lib/src/a.rs"));
    }

    #[test]
    fn full_path_of_a_main_repository_file_is_its_path() {
        let key = FileKey {
            sub_repo_path: TreePath::default(),
            path: tree_path("a.rs"),
            id: ObjectId::null(gix::hash::Kind::Sha1),
        };
        assert_eq!(key.full_path(), tree_path("a.rs"));
    }

    #[test]
    fn nesting_a_key_prefixes_its_sub_repository_path() {
        let id = ObjectId::null(gix::hash::Kind::Sha1);
        let nested = FileKey {
            sub_repo_path: tree_path("inner"),
            path: tree_path("a.rs"),
            id,
        }
        .nested_in(&tree_path("lib"));
        assert_eq!(
            nested,
            FileKey {
                sub_repo_path: tree_path("lib/inner"),
                path: tree_path("a.rs"),
                id,
            }
        );
        let top = FileKey {
            sub_repo_path: TreePath::default(),
            path: tree_path("a.rs"),
            id,
        }
        .nested_in(&tree_path("lib"));
        assert_eq!(top.sub_repo_path, tree_path("lib"));
    }

    #[test]
    fn document_reads_the_blob_content() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let id = fixture.blob(b"fn main() {}\n");
        let location = BlobLocation {
            source: source(&fixture, ""),
            branches: vec![branch("main"), branch("dev")],
        };
        let key = FileKey {
            sub_repo_path: tree_path("lib"),
            path: tree_path("main.rs"),
            id,
        };
        assert_eq!(
            location.document(&key).expect("read blob"),
            Document {
                name: FileName::from(b"lib/main.rs".to_vec()),
                sub_repo_path: SubRepoPath("lib".to_owned()),
                branches: vec![branch("main"), branch("dev")],
                content: DocumentContent::Bytes(b"fn main() {}\n".to_vec()),
            }
        );
    }

    #[test]
    fn missing_blob_is_skipped_as_too_large() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let location = BlobLocation {
            source: source(&fixture, ""),
            branches: vec![branch("main")],
        };
        let key = FileKey {
            sub_repo_path: TreePath::default(),
            path: tree_path("gone.bin"),
            id: ObjectId::from_bytes_or_panic(&MISSING),
        };
        assert_eq!(
            location.document(&key).expect("lookup").content,
            DocumentContent::Skipped(SkipReason::TooLarge)
        );
    }

    #[test]
    fn oversized_blob_is_skipped_without_reading_it() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let id = fixture.blob(&vec![b'a'; 2 * 1024 * 1024 + 1]);
        let location = BlobLocation {
            source: source(&fixture, ""),
            branches: vec![branch("main")],
        };
        let key = FileKey {
            sub_repo_path: TreePath::default(),
            path: tree_path("big.txt"),
            id,
        };
        assert_eq!(
            location.document(&key).expect("lookup").content,
            DocumentContent::Skipped(SkipReason::TooLarge)
        );
    }

    #[test]
    fn blob_at_the_size_limit_is_read() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let content = vec![b'a'; 2 * 1024 * 1024];
        let id = fixture.blob(&content);
        let location = BlobLocation {
            source: source(&fixture, ""),
            branches: vec![branch("main")],
        };
        let key = FileKey {
            sub_repo_path: TreePath::default(),
            path: tree_path("edge.txt"),
            id,
        };
        assert_eq!(
            location.document(&key).expect("lookup").content,
            DocumentContent::Bytes(content)
        );
    }

    #[test]
    fn collects_files_except_ignored_ones() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let blob = fixture.blob(b"x");
        let ignore = fixture.tree(&[(Mode::Blob, "ignore", fixture.blob(b"vendor/\n"))]);
        let vendor = fixture.tree(&[(Mode::Blob, "dep.go", blob)]);
        let dir = fixture.tree(&[(Mode::Blob, "b.go", blob)]);
        let root = fixture.tree(&[
            (Mode::Tree, ".sourcegraph", ignore),
            (Mode::Blob, "a.go", blob),
            (Mode::Tree, "dir", dir),
            (Mode::Tree, "vendor", vendor),
        ]);
        let cache = tempfile::tempdir().expect("tempdir");
        let (files, versions) = collect(source(&fixture, ""), cache.path(), &[(root, "main")]);
        assert_eq!(
            files,
            strings(&[
                (".sourcegraph/ignore", &["main"]),
                ("a.go", &["main"]),
                ("dir/b.go", &["main"]),
            ])
        );
        assert!(versions.is_empty());
    }

    #[test]
    fn same_blob_on_several_branches_records_every_branch() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let shared = fixture.blob(b"shared");
        let changed = fixture.blob(b"changed");
        let main = fixture.tree(&[(Mode::Blob, "a.go", shared), (Mode::Blob, "b.go", shared)]);
        let dev = fixture.tree(&[(Mode::Blob, "a.go", shared), (Mode::Blob, "b.go", changed)]);
        let cache = tempfile::tempdir().expect("tempdir");
        let (files, _) = collect(
            source(&fixture, ""),
            cache.path(),
            &[(main, "main"), (dev, "dev")],
        );
        assert_eq!(
            files,
            strings(&[
                ("a.go", &["main", "dev"]),
                ("b.go", &["dev"]),
                ("b.go", &["main"]),
            ])
        );
    }

    #[test]
    fn unreadable_tree_is_skipped() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let root = fixture.tree(&[
            (Mode::Blob, "a.go", fixture.blob(b"x")),
            (Mode::Tree, "gone", ObjectId::from_bytes_or_panic(&MISSING)),
        ]);
        let cache = tempfile::tempdir().expect("tempdir");
        let (files, _) = collect(source(&fixture, ""), cache.path(), &[(root, "main")]);
        assert_eq!(files, strings(&[("a.go", &["main"])]));
    }

    #[test]
    fn unreadable_ignore_directory_fails_the_walk() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let missing = ObjectId::from_bytes_or_panic(&MISSING);
        let root = fixture.tree(&[(Mode::Tree, ".sourcegraph", missing)]);
        let repo = fixture.repo();
        let tree = repo.tree(&root_tree(root)).expect("read tree");
        let cache_dir = tempfile::tempdir().expect("tempdir");
        let mut cache = RepoCache::new(RepoCacheDir::from(cache_dir.path().to_path_buf()));
        let mut walker = RepoWalker::new(source(&fixture, ""), &mut cache);
        let Err(CollectError::IgnoreTree { path, id }) =
            walker.collect_files(&tree, &branch("main"))
        else {
            panic!("an unreadable .sourcegraph tree fails");
        };
        assert_eq!(path, BString::from(".sourcegraph"));
        assert_eq!(id, missing);
    }

    #[test]
    fn invalid_ignore_file_fails_the_walk() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let ignore = fixture.tree(&[(Mode::Blob, "ignore", fixture.blob(b"[\n"))]);
        let root = fixture.tree(&[(Mode::Tree, ".sourcegraph", ignore)]);
        let repo = fixture.repo();
        let tree = repo.tree(&root_tree(root)).expect("read tree");
        let cache_dir = tempfile::tempdir().expect("tempdir");
        let mut cache = RepoCache::new(RepoCacheDir::from(cache_dir.path().to_path_buf()));
        let mut walker = RepoWalker::new(source(&fixture, ""), &mut cache);
        assert!(matches!(
            walker.collect_files(&tree, &branch("main")),
            Err(CollectError::Ignore(_))
        ));
    }

    #[test]
    fn malformed_gitmodules_fails_the_walk() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fixture = Fixture::init(temp.path());
        let root = fixture.tree(&[(
            Mode::Blob,
            ".gitmodules",
            fixture.blob(b"[submodule \"x\"\n"),
        )]);
        let repo = fixture.repo();
        let tree = repo.tree(&root_tree(root)).expect("read tree");
        let cache_dir = tempfile::tempdir().expect("tempdir");
        let mut cache = RepoCache::new(RepoCacheDir::from(cache_dir.path().to_path_buf()));
        let mut walker = RepoWalker::new(source(&fixture, ""), &mut cache);
        assert!(matches!(
            walker.collect_files(&tree, &branch("main")),
            Err(CollectError::Modules(_))
        ));
    }

    #[test]
    fn follows_declared_submodules_through_the_cache() {
        let cache = tempfile::tempdir().expect("tempdir");
        let inner = Fixture::init(&cache.path().join("example.com/inner.git"));
        let inner_commit = inner.commit(
            inner.tree(&[(Mode::Blob, "inner.txt", inner.blob(b"inner"))]),
            1,
            0,
        );
        let lib = Fixture::init(&cache.path().join("example.com/lib.git"));
        let lib_commit = lib.commit(
            lib.tree(&[
                (
                    Mode::Blob,
                    ".gitmodules",
                    lib.blob(b"[submodule \"inner\"]\n\tpath = nested\n\turl = ../inner.git\n"),
                ),
                (Mode::Blob, "lib.txt", lib.blob(b"lib")),
                (Mode::Commit, "nested", inner_commit),
            ]),
            1,
            0,
        );
        let temp = tempfile::tempdir().expect("tempdir");
        let superproject = Fixture::init(temp.path());
        let root = superproject.tree(&[
            (
                Mode::Blob,
                ".gitmodules",
                superproject.blob(b"[submodule \"lib\"]\n\tpath = deps/lib\n\turl = ../lib.git\n"),
            ),
            (Mode::Blob, "a.txt", superproject.blob(b"a")),
            (
                Mode::Tree,
                "deps",
                superproject.tree(&[(Mode::Commit, "lib", lib_commit)]),
            ),
        ]);
        let (files, versions) = collect(
            source(&superproject, "https://example.com/super"),
            cache.path(),
            &[(root, "main")],
        );
        assert_eq!(
            files,
            strings(&[
                (".gitmodules", &["main"]),
                ("a.txt", &["main"]),
                ("deps/lib/.gitmodules", &["main"]),
                ("deps/lib/lib.txt", &["main"]),
                ("deps/lib/nested/inner.txt", &["main"]),
            ])
        );
        assert_eq!(
            versions,
            BTreeMap::from([
                (tree_path("deps/lib"), lib_commit),
                (tree_path("deps/lib/nested"), inner_commit),
            ])
        );
    }

    #[test]
    fn submodule_files_keep_their_sub_repository_path() {
        let cache = tempfile::tempdir().expect("tempdir");
        let lib = Fixture::init(&cache.path().join("example.com/lib.git"));
        let lib_commit = lib.commit(lib.tree(&[(Mode::Blob, "lib.txt", lib.blob(b"lib"))]), 1, 0);
        let temp = tempfile::tempdir().expect("tempdir");
        let superproject = Fixture::init(temp.path());
        let root = superproject.tree(&[
            (
                Mode::Blob,
                ".gitmodules",
                superproject
                    .blob(b"[submodule \"lib\"]\n\tpath = lib\n\turl = https://example.com/lib\n"),
            ),
            (Mode::Commit, "lib", lib_commit),
        ]);
        let repo = superproject.repo();
        let tree = repo.tree(&root_tree(root)).expect("read tree");
        let mut repo_cache = RepoCache::new(RepoCacheDir::from(cache.path().to_path_buf()));
        let mut walker = RepoWalker::new(
            source(&superproject, "https://example.com/super"),
            &mut repo_cache,
        );
        walker
            .collect_files(&tree, &branch("main"))
            .expect("collect files");
        let mut keys: Vec<(String, String)> = walker
            .into_files()
            .into_keys()
            .map(|key| (key.sub_repo_path.to_string(), key.path.to_string()))
            .collect();
        keys.sort();
        assert_eq!(
            keys,
            vec![
                (String::new(), ".gitmodules".to_owned()),
                ("lib".to_owned(), "lib.txt".to_owned()),
            ]
        );
    }

    #[test]
    fn submodule_without_base_url_is_skipped() {
        let cache = tempfile::tempdir().expect("tempdir");
        let lib = Fixture::init(&cache.path().join("example.com/lib.git"));
        let lib_commit = lib.commit(lib.tree(&[(Mode::Blob, "lib.txt", lib.blob(b"lib"))]), 1, 0);
        let temp = tempfile::tempdir().expect("tempdir");
        let superproject = Fixture::init(temp.path());
        let root = superproject.tree(&[
            (
                Mode::Blob,
                ".gitmodules",
                superproject
                    .blob(b"[submodule \"lib\"]\n\tpath = lib\n\turl = https://example.com/lib\n"),
            ),
            (Mode::Commit, "lib", lib_commit),
        ]);
        let (files, versions) = collect(source(&superproject, ""), cache.path(), &[(root, "main")]);
        assert_eq!(files, strings(&[(".gitmodules", &["main"])]));
        assert!(versions.is_empty());
    }

    #[test]
    fn undeclared_or_uncached_submodules_are_skipped() {
        let cache = tempfile::tempdir().expect("tempdir");
        let temp = tempfile::tempdir().expect("tempdir");
        let superproject = Fixture::init(temp.path());
        let missing = ObjectId::from_bytes_or_panic(&MISSING);
        let root = superproject.tree(&[
            (
                Mode::Blob,
                ".gitmodules",
                superproject.blob(b"[submodule \"a\"]\n\tpath = uncached\n\turl = ../absent.git\n"),
            ),
            (Mode::Blob, "a.txt", superproject.blob(b"a")),
            (Mode::Commit, "uncached", missing),
            (Mode::Commit, "undeclared", missing),
        ]);
        let (files, versions) = collect(
            source(&superproject, "https://example.com/super"),
            cache.path(),
            &[(root, "main")],
        );
        assert_eq!(
            files,
            strings(&[(".gitmodules", &["main"]), ("a.txt", &["main"])])
        );
        assert!(versions.is_empty());
    }

    #[test]
    fn submodule_commit_missing_from_the_clone_is_skipped() {
        let cache = tempfile::tempdir().expect("tempdir");
        Fixture::init(&cache.path().join("example.com/lib.git"));
        let temp = tempfile::tempdir().expect("tempdir");
        let superproject = Fixture::init(temp.path());
        let root = superproject.tree(&[
            (
                Mode::Blob,
                ".gitmodules",
                superproject.blob(b"[submodule \"lib\"]\n\tpath = lib\n\turl = ../lib.git\n"),
            ),
            (Mode::Commit, "lib", ObjectId::from_bytes_or_panic(&MISSING)),
        ]);
        let (_, versions) = collect(
            source(&superproject, "https://example.com/super"),
            cache.path(),
            &[(root, "main")],
        );
        assert!(versions.is_empty());
    }

    #[test]
    fn submodule_map_carries_over_to_a_tree_without_gitmodules() {
        let cache = tempfile::tempdir().expect("tempdir");
        let lib = Fixture::init(&cache.path().join("example.com/lib.git"));
        let lib_commit = lib.commit(lib.tree(&[(Mode::Blob, "lib.txt", lib.blob(b"lib"))]), 1, 0);
        let temp = tempfile::tempdir().expect("tempdir");
        let superproject = Fixture::init(temp.path());
        let with_modules = superproject.tree(&[
            (
                Mode::Blob,
                ".gitmodules",
                superproject.blob(b"[submodule \"lib\"]\n\tpath = lib\n\turl = ../lib.git\n"),
            ),
            (Mode::Commit, "lib", lib_commit),
        ]);
        let without_modules = superproject.tree(&[(Mode::Commit, "lib", lib_commit)]);
        let (files, versions) = collect(
            source(&superproject, "https://example.com/super"),
            cache.path(),
            &[(with_modules, "main"), (without_modules, "dev")],
        );
        assert_eq!(versions, BTreeMap::from([(tree_path("lib"), lib_commit)]));
        assert_eq!(
            files.into_iter().map(|(path, _)| path).collect::<Vec<_>>(),
            vec![".gitmodules".to_owned(), "lib/lib.txt".to_owned()]
        );
    }
}
