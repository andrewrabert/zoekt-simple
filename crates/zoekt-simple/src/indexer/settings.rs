use std::num::NonZeroUsize;
use std::time::Duration;

use zoekt_index::NanoDuration;

use crate::config::Config;

/// Go indexer Options after validate: the defaults applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IndexerSettings {
    pub(crate) parallelism: zoekt_index::Parallelism,
    pub(crate) fetch_interval: NanoDuration,
    pub(crate) mirror_interval: NanoDuration,
    pub(crate) index_timeout: NanoDuration,
    pub(crate) max_log_age: NanoDuration,
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("invalid cpu_fraction {0}")]
    CpuFraction(f64),
}

const DEFAULT_CPU_FRACTION: f64 = 0.25;
const DEFAULT_FETCH_INTERVAL: Duration = Duration::from_secs(5 * 60);
const DEFAULT_MIRROR_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const DEFAULT_INDEX_TIMEOUT: Duration = Duration::from_secs(60 * 60);
const DEFAULT_MAX_LOG_AGE: Duration = Duration::from_secs(3 * 24 * 60 * 60);

impl IndexerSettings {
    /// Go Options.validate: zero values take their defaults, and
    /// cpu_fraction must lie in [0, 1]. Parallelism is
    /// max(1, round(cpus * cpu_fraction)).
    pub(crate) fn resolve(
        config: &Config,
        cpus: NonZeroUsize,
    ) -> Result<IndexerSettings, SettingsError> {
        let cpu_fraction = if config.cpu_fraction == 0.0 {
            DEFAULT_CPU_FRACTION
        } else {
            config.cpu_fraction
        };
        if cpu_fraction < 0.0 || cpu_fraction > 1.0 {
            return Err(SettingsError::CpuFraction(cpu_fraction));
        }
        // A NaN fraction rounds to NaN, which the cast turns into 0.
        let rounded = (cpus.get() as f64 * cpu_fraction).round() as usize;
        let parallelism = NonZeroUsize::new(rounded).unwrap_or(NonZeroUsize::MIN);
        let or_default = |value: NanoDuration, default: Duration| {
            if value == NanoDuration::default() {
                NanoDuration::from(default)
            } else {
                value
            }
        };
        Ok(IndexerSettings {
            parallelism: zoekt_index::Parallelism::from(parallelism),
            fetch_interval: or_default(config.fetch_interval, DEFAULT_FETCH_INTERVAL),
            mirror_interval: or_default(config.mirror_interval, DEFAULT_MIRROR_INTERVAL),
            index_timeout: or_default(config.index_timeout, DEFAULT_INDEX_TIMEOUT),
            max_log_age: or_default(config.max_log_age, DEFAULT_MAX_LOG_AGE),
        })
    }
}
