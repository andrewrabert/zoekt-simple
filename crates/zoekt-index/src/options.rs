//! Search and list options (Go `zoekt.SearchOptions` / `zoekt.ListOptions`).

use crate::duration::NanoDuration;

/// A match count limit; 0 means unset, as in Go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct MatchLimit(pub i64);

/// A document count limit; 0 means unset, as in Go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct DocLimit(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct ContextLines(pub i64);

/// Whether results carry line matches or chunk matches (Go `ChunkMatches`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MatchLayout {
    #[default]
    Lines,
    Chunks,
}

/// The scoring formula (Go `UseBM25Scoring`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scoring {
    #[default]
    Default,
    Bm25,
}

#[derive(Debug, Clone, Default)]
pub struct SearchOptions {
    pub estimate_doc_count: ResultKind,
    pub whole: WholeFile,
    pub shard_max_match_count: MatchLimit,
    pub total_max_match_count: MatchLimit,
    pub shard_repo_max_match_count: MatchLimit,
    pub max_wall_time: NanoDuration,
    pub flush_wall_time: NanoDuration,
    pub scheduling_class: SchedulingClass,
    pub max_doc_display_count: DocLimit,
    pub max_match_display_count: MatchLimit,
    pub num_context_lines: ContextLines,
    pub match_layout: MatchLayout,
    pub scoring: Scoring,
    pub bm25_average_file_length: Bm25FileLength,
    pub debug_score: DebugScore,
}

/// Which scheduler queue admits a search (Go `SchedulingClass`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SchedulingClass {
    #[default]
    Interactive,
    Batch,
}

/// The average file length BM25 uses (Go `BM25AverageFileLength`, > 0 overrides).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Bm25FileLength {
    #[default]
    ShardAverage,
    Average(f64),
}

/// Go `EstimateDocCount`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResultKind {
    #[default]
    Matches,
    DocCountEstimate,
}

/// Go `Whole`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WholeFile {
    #[default]
    Omit,
    Include,
}

/// Go `DebugScore`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DebugScore {
    #[default]
    Skip,
    Record,
}

impl SearchOptions {
    /// Go `SetDefaults`: caps the shard match count at 100000 and the total at
    /// ten times that, when unset.
    pub fn set_defaults(&mut self) {
        if self.shard_max_match_count.0 == 0 {
            // Cap the total number of matches, so overly broad searches don't
            // crash the machine.
            self.shard_max_match_count = MatchLimit(100_000);
        }
        if self.total_max_match_count.0 == 0 {
            self.total_max_match_count = MatchLimit(self.shard_max_match_count.0.wrapping_mul(10));
        }
    }
}

impl From<i8> for SchedulingClass {
    /// Go only tests `== SchedulingClassBatch` (1); everything else is interactive.
    fn from(value: i8) -> SchedulingClass {
        match value {
            1 => SchedulingClass::Batch,
            _ => SchedulingClass::Interactive,
        }
    }
}

impl From<SchedulingClass> for i8 {
    fn from(class: SchedulingClass) -> i8 {
        match class {
            SchedulingClass::Interactive => 0,
            SchedulingClass::Batch => 1,
        }
    }
}

impl From<f64> for Bm25FileLength {
    /// Only a positive length overrides the shard average.
    fn from(value: f64) -> Bm25FileLength {
        if value > 0.0 {
            Bm25FileLength::Average(value)
        } else {
            Bm25FileLength::ShardAverage
        }
    }
}

impl From<Bm25FileLength> for f64 {
    fn from(length: Bm25FileLength) -> f64 {
        match length {
            Bm25FileLength::ShardAverage => 0.0,
            Bm25FileLength::Average(value) => value,
        }
    }
}

/// Which field of `RepoList` a list request fills (Go `RepoListField`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoListField {
    Repos,
    ReposMap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ListFieldError {
    #[error("minimal repository list field (1) is no longer supported")]
    MinimalNoLongerSupported,
    #[error("unknown repository list field {0}")]
    Unknown(i64),
}

/// Go `ListOptions`. The raw field is kept and checked only by `field`, as
/// Go accepts any value at decode time and fails only inside a shard's List.
#[derive(Debug, Clone, Copy, Default)]
pub struct ListOptions {
    field: i64,
}

impl ListOptions {
    /// Go `GetField`.
    pub fn field(&self) -> Result<RepoListField, ListFieldError> {
        match self.field {
            0 => Ok(RepoListField::Repos),
            2 => Ok(RepoListField::ReposMap),
            1 => Err(ListFieldError::MinimalNoLongerSupported),
            other => Err(ListFieldError::Unknown(other)),
        }
    }
}

impl From<i64> for ListOptions {
    fn from(field: i64) -> ListOptions {
        ListOptions { field }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_cap_shard_and_total_match_counts() {
        let mut opts = SearchOptions::default();
        opts.set_defaults();
        assert_eq!(opts.shard_max_match_count, MatchLimit(100_000));
        assert_eq!(opts.total_max_match_count, MatchLimit(1_000_000));
    }

    #[test]
    fn defaults_derive_total_from_a_set_shard_count() {
        let mut opts = SearchOptions {
            shard_max_match_count: MatchLimit(7),
            ..SearchOptions::default()
        };
        opts.set_defaults();
        assert_eq!(opts.shard_max_match_count, MatchLimit(7));
        assert_eq!(opts.total_max_match_count, MatchLimit(70));
    }

    #[test]
    fn defaults_keep_set_counts() {
        let mut opts = SearchOptions {
            shard_max_match_count: MatchLimit(-1),
            total_max_match_count: MatchLimit(3),
            ..SearchOptions::default()
        };
        opts.set_defaults();
        assert_eq!(opts.shard_max_match_count, MatchLimit(-1));
        assert_eq!(opts.total_max_match_count, MatchLimit(3));
    }

    #[test]
    fn only_one_is_batch_scheduling() {
        assert_eq!(SchedulingClass::from(1), SchedulingClass::Batch);
        assert_eq!(SchedulingClass::from(0), SchedulingClass::Interactive);
        assert_eq!(SchedulingClass::from(2), SchedulingClass::Interactive);
        assert_eq!(SchedulingClass::from(-1), SchedulingClass::Interactive);
        assert_eq!(i8::from(SchedulingClass::Batch), 1);
        assert_eq!(i8::from(SchedulingClass::Interactive), 0);
    }

    #[test]
    fn only_positive_lengths_override_bm25_average() {
        assert_eq!(Bm25FileLength::from(12.5), Bm25FileLength::Average(12.5));
        assert_eq!(Bm25FileLength::from(0.0), Bm25FileLength::ShardAverage);
        assert_eq!(Bm25FileLength::from(-3.0), Bm25FileLength::ShardAverage);
        assert_eq!(Bm25FileLength::from(f64::NAN), Bm25FileLength::ShardAverage);
        assert_eq!(f64::from(Bm25FileLength::ShardAverage), 0.0);
        assert_eq!(f64::from(Bm25FileLength::Average(12.5)), 12.5);
    }

    #[test]
    fn list_field_selects_repos_or_repos_map() {
        assert_eq!(ListOptions::default().field(), Ok(RepoListField::Repos));
        assert_eq!(ListOptions::from(0).field(), Ok(RepoListField::Repos));
        assert_eq!(ListOptions::from(2).field(), Ok(RepoListField::ReposMap));
    }

    #[test]
    fn list_field_rejects_minimal_and_unknown_fields() {
        assert_eq!(
            ListOptions::from(1).field(),
            Err(ListFieldError::MinimalNoLongerSupported)
        );
        assert_eq!(
            ListOptions::from(3).field(),
            Err(ListFieldError::Unknown(3))
        );
        assert_eq!(
            ListOptions::from(-1).field(),
            Err(ListFieldError::Unknown(-1))
        );
        assert_eq!(
            ListFieldError::Unknown(3).to_string(),
            "unknown repository list field 3"
        );
        assert_eq!(
            ListFieldError::MinimalNoLongerSupported.to_string(),
            "minimal repository list field (1) is no longer supported"
        );
    }
}
