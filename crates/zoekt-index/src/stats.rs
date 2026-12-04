//! Search statistics (Go `zoekt.Stats`).

use crate::duration::NanoDuration;

/// Why streamed results were flushed. Only the never-set value remains:
/// streaming search is not ported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum FlushReason {
    #[default]
    None = 0,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stats {
    pub content_bytes_loaded: u64,
    pub index_bytes_loaded: u64,
    pub crashes: usize,
    pub duration: NanoDuration,
    pub file_count: usize,
    pub shard_files_considered: usize,
    pub files_considered: usize,
    pub files_loaded: usize,
    pub files_skipped: usize,
    pub files_skipped_due_to_cancellation: usize,
    pub shards_scanned: usize,
    pub shards_skipped: usize,
    pub shards_skipped_filter: usize,
    pub match_count: usize,
    pub ngram_matches: usize,
    pub ngram_lookups: usize,
    pub wait: NanoDuration,
    pub match_tree_construction: NanoDuration,
    pub match_tree_search: NanoDuration,
    pub regexps_considered: usize,
    pub flush_reason: FlushReason,
}

impl Stats {
    /// Go `Stats.Add`. `duration` is not summed, and the first non-zero
    /// flush reason sticks.
    pub fn add(&mut self, other: &Stats) {
        self.content_bytes_loaded = self
            .content_bytes_loaded
            .wrapping_add(other.content_bytes_loaded);
        self.index_bytes_loaded = self
            .index_bytes_loaded
            .wrapping_add(other.index_bytes_loaded);
        self.crashes += other.crashes;
        self.file_count += other.file_count;
        self.files_considered += other.files_considered;
        self.files_loaded += other.files_loaded;
        self.files_skipped += other.files_skipped;
        self.files_skipped_due_to_cancellation += other.files_skipped_due_to_cancellation;
        self.match_count += other.match_count;
        self.ngram_matches += other.ngram_matches;
        self.ngram_lookups += other.ngram_lookups;
        self.shard_files_considered += other.shard_files_considered;
        self.shards_scanned += other.shards_scanned;
        self.shards_skipped += other.shards_skipped;
        self.shards_skipped_filter += other.shards_skipped_filter;
        self.wait += other.wait;
        self.match_tree_construction += other.match_tree_construction;
        self.match_tree_search += other.match_tree_search;
        self.regexps_considered += other.regexps_considered;

        if self.flush_reason == FlushReason::None {
            self.flush_reason = other.flush_reason;
        }
    }
}
