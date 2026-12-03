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
