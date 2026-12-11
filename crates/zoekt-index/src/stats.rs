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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(base: usize) -> Stats {
        Stats {
            content_bytes_loaded: base as u64,
            index_bytes_loaded: base as u64 + 1,
            crashes: base + 2,
            duration: NanoDuration(base as i64 + 3),
            file_count: base + 4,
            shard_files_considered: base + 5,
            files_considered: base + 6,
            files_loaded: base + 7,
            files_skipped: base + 8,
            files_skipped_due_to_cancellation: base + 9,
            shards_scanned: base + 10,
            shards_skipped: base + 11,
            shards_skipped_filter: base + 12,
            match_count: base + 13,
            ngram_matches: base + 14,
            ngram_lookups: base + 15,
            wait: NanoDuration(base as i64 + 16),
            match_tree_construction: NanoDuration(base as i64 + 17),
            match_tree_search: NanoDuration(base as i64 + 18),
            regexps_considered: base + 19,
            flush_reason: FlushReason::None,
        }
    }

    #[test]
    fn adds_every_counter_but_not_duration() {
        let mut total = sample(100);
        total.add(&sample(1000));
        assert_eq!(
            total,
            Stats {
                content_bytes_loaded: 1100,
                index_bytes_loaded: 1102,
                crashes: 1104,
                duration: NanoDuration(103),
                file_count: 1108,
                shard_files_considered: 1110,
                files_considered: 1112,
                files_loaded: 1114,
                files_skipped: 1116,
                files_skipped_due_to_cancellation: 1118,
                shards_scanned: 1120,
                shards_skipped: 1122,
                shards_skipped_filter: 1124,
                match_count: 1126,
                ngram_matches: 1128,
                ngram_lookups: 1130,
                wait: NanoDuration(1132),
                match_tree_construction: NanoDuration(1134),
                match_tree_search: NanoDuration(1136),
                regexps_considered: 1138,
                flush_reason: FlushReason::None,
            }
        );
    }

    #[test]
    fn byte_counters_wrap_like_go() {
        let mut total = Stats {
            content_bytes_loaded: u64::MAX,
            index_bytes_loaded: u64::MAX,
            ..Stats::default()
        };
        total.add(&Stats {
            content_bytes_loaded: 2,
            index_bytes_loaded: 1,
            ..Stats::default()
        });
        assert_eq!(total.content_bytes_loaded, 1);
        assert_eq!(total.index_bytes_loaded, 0);
    }

    #[test]
    fn adding_default_stats_changes_nothing() {
        let mut total = sample(7);
        total.add(&Stats::default());
        assert_eq!(total, sample(7));
    }
}
