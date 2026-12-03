//! Documents to index (Go `index.Document`) and their classification.

use zoekt_lang::{CodeOrigin, Detection, PathTraits};

use crate::category::FileCategory;
use crate::doc_section::ByteSection;
use crate::file_match::{FileName, Symbol};
use crate::go_utf8::GoRunes;
use crate::repository::{BranchName, SubRepoPath};

/// Go's `Options.SizeMax` default: 2 MiB.
const SIZE_MAX: u64 = 2 << 20;

/// Why a document's content is not indexed (Go `SkipReason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SkipReason {
    TooLarge,
    TooSmall,
    Binary,
    TooManyTrigrams,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Indexability {
    Indexable,
    Skipped(SkipReason),
}

/// A document's content, or why it was dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentContent {
    Bytes(Vec<u8>),
    Skipped(SkipReason),
}

/// A file to index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub name: FileName,
    pub sub_repo_path: SubRepoPath,
    pub branches: Vec<BranchName>,
    pub content: DocumentContent,
}

/// A symbol and the bytes it spans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DocumentSymbol {
    pub(crate) section: ByteSection,
    pub(crate) symbol: Symbol,
}

/// A document once its language, category and symbols are known.
#[derive(Debug, Clone)]
pub(crate) struct ShardDocument {
    pub(crate) document: Document,
    pub(crate) language: zoekt_lang::PrimaryLanguage,
    pub(crate) traits: zoekt_lang::PathTraits,
    pub(crate) origin: zoekt_lang::CodeOrigin,
    pub(crate) category: FileCategory,
    pub(crate) symbols: Vec<DocumentSymbol>,
}

impl SkipReason {
    /// The size rule of Go's Builder.Add and gitindex: larger than 2 MiB is
    /// too large (IgnoreSizeMax never applies to zoekt-simple).
    pub fn for_size(size: u64) -> Indexability {
        if size > SIZE_MAX {
            Indexability::Skipped(SkipReason::TooLarge)
        } else {
            Indexability::Indexable
        }
    }

    /// The text after "NOT-INDEXED: " that replaces skipped content.
    pub(crate) fn explanation(self) -> &'static str {
        match self {
            SkipReason::TooLarge => "exceeds the maximum size limit",
            SkipReason::TooSmall => "contains too few trigrams",
            SkipReason::Binary => "contains binary content",
            SkipReason::TooManyTrigrams => "contains too many trigrams",
        }
    }
}

impl DocumentContent {
    /// The content bytes; empty for skipped content (Go's nil).
    pub(crate) fn bytes(&self) -> &[u8] {
        match self {
            DocumentContent::Bytes(bytes) => bytes,
            DocumentContent::Skipped(_) => &[],
        }
    }
}

impl Document {
    /// Go `DetermineLanguageIfUnknown`: the first language enry finds from
    /// the name and the content. Skipped documents are judged by name only.
    pub(crate) fn language(&self) -> zoekt_lang::PrimaryLanguage {
        Detection::of(&self.lossy_name(), self.content.bytes()).into_primary()
    }

    /// The name as Go string APIs see it: each invalid UTF-8 byte is U+FFFD.
    fn lossy_name(&self) -> String {
        GoRunes::from(self.name.as_bytes()).collect()
    }
}

impl ShardDocument {
    /// Go Builder.Add's classification (DetermineFileCategory, then
    /// DetermineLanguageIfUnknown), run before skipped content is dropped.
    ///
    /// The effective skip reason is `indexability`'s, or else the reason the
    /// document already carries (gitindex marks large blobs before reading
    /// them). Origin and category look at the content unless the document is
    /// too large or binary; the language looks at it only when nothing is
    /// skipped. Skipped content is dropped, as Go's Builder.Add does.
    pub(crate) fn classify(document: Document, indexability: Indexability) -> ShardDocument {
        let effective = match indexability {
            Indexability::Skipped(reason) => Indexability::Skipped(reason),
            Indexability::Indexable => match document.content {
                DocumentContent::Skipped(reason) => Indexability::Skipped(reason),
                DocumentContent::Bytes(_) => Indexability::Indexable,
            },
        };
        let name = document.lossy_name();

        let category_content: &[u8] = match effective {
            Indexability::Skipped(SkipReason::TooLarge | SkipReason::Binary) => &[],
            Indexability::Skipped(_) | Indexability::Indexable => document.content.bytes(),
        };
        let traits = PathTraits::of(&name);
        let origin = CodeOrigin::of(&name, category_content);

        let mut document = document;
        let category = match effective {
            Indexability::Skipped(reason) => {
                document.content = DocumentContent::Skipped(reason);
                FileCategory::of(&document.content, traits, origin)
            }
            Indexability::Indexable => FileCategory::of(&document.content, traits, origin),
        };
        let language = document.language();

        ShardDocument {
            document,
            language,
            traits,
            origin,
            category,
            symbols: Vec::new(),
        }
    }
}
