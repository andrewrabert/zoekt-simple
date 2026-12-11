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

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::*;
    use crate::document::{Document, DocumentContent, Indexability, ShardDocument};
    use crate::file_match::FileName;
    use crate::go_vec::GoVec;
    use crate::metadata::ShardId;
    use crate::repository::{
        BranchName, CommitId, RepoName, Repository, RepositoryBranch, SubRepoPath,
    };
    use crate::shard::file::IndexFile;
    use crate::shard::shard_builder::ShardBuilder;
    use crate::time::Timestamp;

    /// A loaded shard of repository "repo" holding the given (name, content)
    /// documents in order.
    fn shard(documents: &[(&str, &str)]) -> (tempfile::TempDir, Shard) {
        let repository = Repository {
            id: zoekt_query::RepoId::from(7),
            name: RepoName("repo".to_owned()),
            branches: GoVec(vec![RepositoryBranch {
                name: BranchName("main".to_owned()),
                version: CommitId("abc123".to_owned()),
            }]),
            ..Repository::default()
        };
        let mut builder = ShardBuilder::new(
            repository,
            Timestamp::default(),
            ShardId("shard".to_owned()),
        )
        .unwrap();
        for (name, content) in documents {
            let document = Document {
                name: FileName::from(name.as_bytes().to_vec()),
                sub_repo_path: SubRepoPath::default(),
                branches: vec![BranchName("main".to_owned())],
                content: DocumentContent::Bytes(content.as_bytes().to_vec()),
            };
            builder
                .add(ShardDocument::classify(document, Indexability::Indexable))
                .unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("repo_v16.00000.zoekt");
        builder
            .write(std::fs::File::create(&path).unwrap())
            .unwrap();
        let shard = Shard::load(IndexFile::open(&path).unwrap()).unwrap();
        (dir, shard)
    }

    #[test]
    fn content_is_loaded_once_per_document_and_counted() {
        let (_dir, shard) = shard(&[("a.txt", "hello\nworld\n")]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        assert_eq!(provider.data(MatchSite::Content), b"hello\nworld\n");
        assert_eq!(provider.data(MatchSite::Content), b"hello\nworld\n");
        let stats = provider.into_stats();
        assert_eq!(stats.files_loaded, 1);
        assert_eq!(stats.content_bytes_loaded, 12);
    }

    #[test]
    fn file_name_data_is_free() {
        let (_dir, shard) = shard(&[("dir/a.txt", "hello")]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        assert_eq!(provider.data(MatchSite::FileName), b"dir/a.txt");
        let stats = provider.into_stats();
        assert_eq!(stats.files_loaded, 0);
        assert_eq!(stats.content_bytes_loaded, 0);
    }

    #[test]
    fn switching_documents_drops_the_cached_content() {
        let (_dir, shard) = shard(&[("a.txt", "first"), ("b.txt", "second!")]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        assert_eq!(provider.data(MatchSite::Content), b"first");
        provider.set_document(DocId(1));
        assert_eq!(provider.doc(), DocId(1));
        assert_eq!(provider.data(MatchSite::Content), b"second!");
        assert_eq!(provider.data(MatchSite::FileName), b"b.txt");
        provider.set_document(DocId(1));
        assert_eq!(provider.data(MatchSite::Content), b"second!");
        let stats = provider.into_stats();
        assert_eq!(stats.files_loaded, 3);
        assert_eq!(stats.content_bytes_loaded, 5 + 7 + 7);
    }

    #[test]
    fn newlines_are_loaded_for_the_current_document_and_counted() {
        let (_dir, shard) = shard(&[("a.txt", "x"), ("b.txt", "ab\ncd\nef")]);
        let (_, encoded) = shard.newlines(DocId(1)).unwrap();
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(1));
        let newlines = provider.newlines().clone();
        assert_eq!(
            newlines,
            Newlines::new(vec![ByteOffset(2), ByteOffset(5)], ByteLen(8))
        );
        provider.newlines();
        assert_eq!(
            provider.stats_mut().content_bytes_loaded,
            u64::from(encoded.0)
        );
        assert_eq!(provider.stats_mut().files_loaded, 0);
    }

    #[test]
    fn document_without_symbols_has_no_sections() {
        let (_dir, shard) = shard(&[("a.txt", "plain text")]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        assert_eq!(provider.sections(), &DocSections::default());
    }

    #[test]
    fn stats_mut_accumulates_into_the_final_stats() {
        let (_dir, shard) = shard(&[("a.txt", "abc")]);
        let mut provider = ContentProvider::new(&shard);
        provider.stats_mut().match_count += 4;
        assert_eq!(provider.into_stats().match_count, 4);
    }

    #[test]
    fn find_offset_in_ascii_shard_is_the_rune_offset() {
        let (_dir, shard) = shard(&[("a.txt", "abc"), ("b.txt", "defgh")]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(1));
        assert_eq!(
            provider.find_offset(MatchSite::Content, RuneOffset(3)),
            ByteOffset(3)
        );
        assert_eq!(
            provider.find_offset(MatchSite::FileName, RuneOffset(2)),
            ByteOffset(2)
        );
    }

    #[test]
    fn find_offset_skips_multibyte_runes() {
        let (_dir, shard) = shard(&[("a.txt", "zz"), ("dé/€.txt", "é€x\nü")]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(1));
        assert_eq!(
            provider.find_offset(MatchSite::Content, RuneOffset(2)),
            ByteOffset(5)
        );
        assert_eq!(
            provider.find_offset(MatchSite::Content, RuneOffset(4)),
            ByteOffset(7)
        );
        assert_eq!(
            provider.find_offset(MatchSite::FileName, RuneOffset(3)),
            ByteOffset(4)
        );
    }

    #[test]
    fn rune_offset_past_the_file_panics_with_a_corrupt_shard() {
        let (_dir, shard) = shard(&[("a.txt", "abc")]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(0));
        let payload = catch_unwind(AssertUnwindSafe(|| {
            provider.find_offset(MatchSite::Content, RuneOffset(9))
        }))
        .unwrap_err();
        let corrupt = payload.downcast::<CorruptShard>().unwrap();
        let message = corrupt.to_string();
        assert!(message.starts_with("corrupt shard "), "{message}");
        assert!(
            message
                .ends_with("repo_v16.00000.zoekt while searching repository \"repo\", document 0"),
            "{message}"
        );
        assert_eq!(
            std::error::Error::source(&*corrupt).unwrap().to_string(),
            "content rune offset 9 is after file size 3"
        );
    }

    #[test]
    fn corrupt_names_the_current_document() {
        let (_dir, shard) = shard(&[("a.txt", "abc"), ("b.txt", "def")]);
        let mut provider = ContentProvider::new(&shard);
        provider.set_document(DocId(1));
        let payload = catch_unwind(AssertUnwindSafe(|| {
            provider.corrupt(CorruptIndex::RuneOverflow {
                corpus: MatchSite::FileName,
                rune: RuneOffset(1),
            })
        }))
        .unwrap_err();
        let corrupt = payload.downcast::<CorruptShard>().unwrap();
        assert!(corrupt.to_string().ends_with("document 1"), "{corrupt}");
    }
}
