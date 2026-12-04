//! Document iteration state shared by the leaf trees (Go's firstDone /
//! docID pair), with math.MaxUint32 as NextDoc::End.

use crate::corpus::DocId;
use crate::match_tree::known::Decision;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum NextDoc {
    At(DocId),
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DocCursor {
    #[default]
    Start,
    At(DocId),
}

impl DocCursor {
    /// Go bruteForceMatchTree.nextDoc: every document after the current one.
    pub(crate) fn next_doc(self) -> NextDoc {
        match self {
            DocCursor::Start => NextDoc::At(DocId(0)),
            DocCursor::At(doc) => NextDoc::from(DocId(doc.0.wrapping_add(1))),
        }
    }

    /// Go docMatchTree.nextDoc: the first document after the current one
    /// that is wanted.
    pub(crate) fn scan(self, num_docs: u32, wanted: impl Fn(DocId) -> Decision) -> NextDoc {
        let start = match self {
            DocCursor::Start => 0,
            DocCursor::At(doc) => doc.0.wrapping_add(1),
        };
        (start..num_docs)
            .map(DocId)
            .find(|&doc| wanted(doc) == Decision::Found)
            .map_or(NextDoc::End, NextDoc::At)
    }

    /// The prepared document (0 before the first prepare, as Go's zero
    /// docID).
    pub(crate) fn current(self) -> DocId {
        match self {
            DocCursor::Start => DocId(0),
            DocCursor::At(doc) => doc,
        }
    }
}

impl From<DocId> for NextDoc {
    fn from(doc: DocId) -> NextDoc {
        if doc.0 == u32::MAX {
            NextDoc::End
        } else {
            NextDoc::At(doc)
        }
    }
}
