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
