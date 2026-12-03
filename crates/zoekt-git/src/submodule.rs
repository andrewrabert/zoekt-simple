use std::collections::HashMap;

use bstr::{BString, ByteSlice};

use crate::tree_path::TreePath;

/// The submodules declared in a .gitmodules file, by path.
#[derive(Debug, Clone, Default)]
pub(crate) struct GitModules(HashMap<TreePath, SubmoduleUrl>);

/// Whether a tree has a readable .gitmodules file.
#[derive(Debug, Clone)]
pub(crate) enum GitModulesFile {
    Present(GitModules),
    Absent,
}

/// A submodule URL as written in .gitmodules: absolute, or relative to the
/// superproject's URL when it starts with "./" or "../".
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SubmoduleUrl(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubmoduleEntry<'a> {
    Declared(&'a SubmoduleUrl),
    Undeclared,
}

/// The URL of the repository a walk reads from; Go's nil *url.URL when it
/// did not parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BaseUrl {
    Known(Box<zoekt_index::GoUrl>),
    Unknown,
}

#[derive(Debug, thiserror::Error)]
#[error("decode .gitmodules content")]
pub struct GitModulesError {
    content: String,
    source: gix::Error,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum SubmoduleUrlError {
    #[error("no URL for base repository")]
    NoBase,
    #[error(transparent)]
    Parse(zoekt_index::GoUrlError),
}

impl GitModules {
    /// Parses a .gitmodules file (Go `ParseGitModules`). A leading UTF-8 BOM is
    /// skipped. Only `[submodule "<name>"]` sections count, and only their
    /// "path" and "url" keys, all matched case-sensitively; sections with the
    /// same name are merged and the last value wins.
    pub(crate) fn parse(content: &[u8]) -> Result<GitModules, GitModulesError> {
        let body = content
            .strip_prefix("\u{FEFF}".as_bytes())
            .unwrap_or(content);
        let file = gix::config::File::from_bytes_no_includes(
            body,
            gix::config::file::Metadata::api(),
            gix::config::file::init::Options::default(),
        )
        .map_err(|source| GitModulesError {
            content: String::from_utf8_lossy(content).into_owned(),
            source,
        })?;

        // (name, path, url) in order of first appearance.
        let mut entries: Vec<(BString, BString, BString)> = Vec::new();
        for section in file.sections() {
            let header = section.header();
            if header.name().as_bytes() != b"submodule".as_slice() {
                continue;
            }
            let Some(name) = header.subsection_name() else {
                continue;
            };
            let index = match entries
                .iter()
                .position(|(existing, _, _)| existing.as_bstr() == name)
            {
                Some(index) => index,
                None => {
                    entries.push((name.to_owned(), BString::default(), BString::default()));
                    entries.len() - 1
                }
            };
            for (key, value) in section.body() {
                match key.as_str() {
                    "path" => entries[index].1 = value,
                    "url" => entries[index].2 = value,
                    _ => {}
                }
            }
        }

        Ok(GitModules(
            entries
                .into_iter()
                .map(|(_, path, url)| {
                    (
                        TreePath::from(path),
                        SubmoduleUrl(url.to_str_lossy().into_owned()),
                    )
                })
                .collect(),
        ))
    }

    pub(crate) fn url(&self, path: &TreePath) -> SubmoduleEntry<'_> {
        match self.0.get(path) {
            Some(url) => SubmoduleEntry::Declared(url),
            None => SubmoduleEntry::Undeclared,
        }
    }
}

impl SubmoduleUrl {
    /// Resolves the URL against the superproject's URL (Go `RepoWalker.subURL`):
    /// "./" and "../" URLs are path-joined onto the base URL's path, anything
    /// else is parsed as a URL of its own.
    pub(crate) fn resolve(&self, base: &BaseUrl) -> Result<zoekt_index::GoUrl, SubmoduleUrlError> {
        let BaseUrl::Known(base) = base else {
            return Err(SubmoduleUrlError::NoBase);
        };
        if self.0.starts_with("./") || self.0.starts_with("../") {
            let joined = TreePath::from(BString::from(base.path()))
                .join(&TreePath::from(BString::from(self.0.as_str())));
            return Ok((**base).clone().with_path(joined.to_string()));
        }
        self.0
            .parse::<zoekt_index::GoUrl>()
            .map_err(SubmoduleUrlError::Parse)
    }
}
