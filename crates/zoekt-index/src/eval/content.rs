//! Go contentProvider (index/contentprovider.go): the lazily loaded data of
//! the document being evaluated, and its stats accounting.

use std::cell::OnceCell;

use crate::corpus::{DocId, RuneOffset};
use crate::eval::error::{CorruptIndex, CorruptShard};
use crate::eval::newlines::Newlines;
use crate::eval::sections::DocSections;
use crate::file_match::MatchSite;
use crate::position::{ByteLen, ByteOffset};
use crate::shard::data::Shard;
use crate::stats::Stats;

#[derive(Debug)]
pub(crate) struct ContentProvider<'s> {
    shard: &'s Shard,
    stats: Stats,
    doc: DocId,
    file_size: ByteLen,
    data: OnceCell<&'s [u8]>,
    newlines: OnceCell<Newlines>,
    sections: OnceCell<DocSections>,
}

impl<'s> ContentProvider<'s> {
    pub(crate) fn new(shard: &'s Shard) -> ContentProvider<'s> {
        ContentProvider {
            shard,
            stats: Stats::default(),
            doc: DocId::default(),
            file_size: ByteLen::default(),
            data: OnceCell::new(),
            newlines: OnceCell::new(),
            sections: OnceCell::new(),
        }
    }

    /// Go setDocument: switch to doc and drop the cached data.
    pub(crate) fn set_document(&mut self, doc: DocId) {
        self.doc = doc;
        self.file_size = ByteLen(self.shard.content_len(doc));
        self.data = OnceCell::new();
        self.newlines = OnceCell::new();
        self.sections = OnceCell::new();
    }

    pub(crate) fn shard(&self) -> &'s Shard {
        self.shard
    }

    pub(crate) fn doc(&self) -> DocId {
        self.doc
    }

    pub(crate) fn stats_mut(&mut self) -> &mut Stats {
        &mut self.stats
    }

    pub(crate) fn into_stats(self) -> Stats {
        self.stats
    }

    /// The document's file name or content. Content is loaded once per
    /// document and counted in the stats.
    pub(crate) fn data(&mut self, corpus: MatchSite) -> &'s [u8] {
        if corpus == MatchSite::FileName {
            return self.shard.file_name(self.doc);
        }
        if let Some(&data) = self.data.get() {
            return data;
        }
        let data = match self.shard.content(self.doc) {
            Ok(data) => data,
            Err(err) => self.corrupt(CorruptIndex::Content(err)),
        };
        self.stats.files_loaded += 1;
        self.stats.content_bytes_loaded += data.len() as u64;
        self.data = OnceCell::from(data);
        data
    }

    pub(crate) fn newlines(&mut self) -> &Newlines {
        if self.newlines.get().is_none() {
            let (locs, size) = match self.shard.newlines(self.doc) {
                Ok(loaded) => loaded,
                Err(err) => self.corrupt(CorruptIndex::Newlines(err)),
            };
            self.stats.content_bytes_loaded += u64::from(size.0);
            self.newlines = OnceCell::from(Newlines::new(locs, self.file_size));
        }
        self.newlines
            .get_or_init(|| unreachable!("newline offsets are loaded above"))
    }

    pub(crate) fn sections(&mut self) -> &DocSections {
        if self.sections.get().is_none() {
            let (sections, size) = match self.shard.doc_sections(self.doc) {
                Ok(loaded) => loaded,
                Err(err) => self.corrupt(CorruptIndex::DocSections(err)),
            };
            self.stats.content_bytes_loaded += u64::from(size.0);
            self.sections = OnceCell::from(DocSections::from(sections));
        }
        self.sections
            .get_or_init(|| unreachable!("document sections are loaded above"))
    }

    /// Go findOffset: the document-relative byte offset of a
    /// document-relative rune offset.
    pub(crate) fn find_offset(&self, corpus: MatchSite, rune: RuneOffset) -> ByteOffset {
        match self.shard.byte_offset(corpus, self.doc, rune) {
            Ok(offset) => offset,
            Err(kind) => self.corrupt(kind),
        }
    }

    /// Go panicCorrupt: stop the search of this shard. RankedShard recovers
    /// the CorruptShard payload and counts a crashed shard.
    pub(crate) fn corrupt(&self, kind: CorruptIndex) -> ! {
        std::panic::panic_any(CorruptShard::new(
            self.shard.name().to_path_buf(),
            self.shard.doc_repo_name(self.doc),
            self.doc,
            kind,
        ))
    }
}
