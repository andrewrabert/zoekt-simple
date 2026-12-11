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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unstarted_cursor_peeks_the_first_document() {
        assert_eq!(DocCursor::Start.next_doc(), NextDoc::At(DocId(0)));
        assert_eq!(DocCursor::default(), DocCursor::Start);
    }

    #[test]
    fn positioned_cursor_peeks_the_following_document() {
        assert_eq!(DocCursor::At(DocId(4)).next_doc(), NextDoc::At(DocId(5)));
    }

    #[test]
    fn document_before_max_u32_is_the_last() {
        assert_eq!(DocCursor::At(DocId(u32::MAX - 1)).next_doc(), NextDoc::End);
        assert_eq!(NextDoc::from(DocId(u32::MAX)), NextDoc::End);
        assert_eq!(NextDoc::from(DocId(7)), NextDoc::At(DocId(7)));
    }

    #[test]
    fn scan_finds_the_first_wanted_document_after_the_current_one() {
        let even = |doc: DocId| {
            if doc.0.is_multiple_of(2) {
                Decision::Found
            } else {
                Decision::NotFound
            }
        };
        assert_eq!(DocCursor::Start.scan(5, even), NextDoc::At(DocId(0)));
        assert_eq!(DocCursor::At(DocId(0)).scan(5, even), NextDoc::At(DocId(2)));
        assert_eq!(DocCursor::At(DocId(1)).scan(5, even), NextDoc::At(DocId(2)));
    }

    #[test]
    fn scan_ends_when_no_later_document_is_wanted() {
        let even = |doc: DocId| {
            if doc.0.is_multiple_of(2) {
                Decision::Found
            } else {
                Decision::NotFound
            }
        };
        assert_eq!(DocCursor::At(DocId(4)).scan(5, even), NextDoc::End);
        assert_eq!(DocCursor::Start.scan(0, even), NextDoc::End);
        assert_eq!(
            DocCursor::Start.scan(3, |_| Decision::NotFound),
            NextDoc::End
        );
    }

    #[test]
    fn current_document_is_zero_before_the_first_prepare() {
        assert_eq!(DocCursor::Start.current(), DocId(0));
        assert_eq!(DocCursor::At(DocId(3)).current(), DocId(3));
    }

    #[test]
    fn end_sorts_after_every_document() {
        assert!(NextDoc::At(DocId(u32::MAX - 1)) < NextDoc::End);
        assert_eq!(
            NextDoc::At(DocId(2)).min(NextDoc::At(DocId(1))),
            NextDoc::At(DocId(1))
        );
        assert_eq!(NextDoc::At(DocId(2)).max(NextDoc::End), NextDoc::End);
    }
}
