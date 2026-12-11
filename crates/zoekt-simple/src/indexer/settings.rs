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

#[cfg(test)]
mod tests {
    use super::*;

    fn config(yaml: &str) -> Config {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.yaml");
        std::fs::write(&path, yaml).unwrap();
        Config::load(&path).unwrap()
    }

    fn cpus(n: usize) -> NonZeroUsize {
        NonZeroUsize::new(n).unwrap()
    }

    #[test]
    fn zero_values_take_go_defaults() {
        let settings = IndexerSettings::resolve(&config(""), cpus(8)).unwrap();
        assert_eq!(
            settings,
            IndexerSettings {
                parallelism: zoekt_index::Parallelism::from(cpus(2)),
                fetch_interval: NanoDuration(5 * 60 * 1_000_000_000),
                mirror_interval: NanoDuration(24 * 60 * 60 * 1_000_000_000),
                index_timeout: NanoDuration(60 * 60 * 1_000_000_000),
                max_log_age: NanoDuration(3 * 24 * 60 * 60 * 1_000_000_000),
            }
        );
    }

    #[test]
    fn configured_durations_are_kept() {
        let settings = IndexerSettings::resolve(
            &config(
                "fetch_interval: 30s\nmirror_interval: 2h\nindex_timeout: 90m\nmax_log_age: 1h\n",
            ),
            cpus(4),
        )
        .unwrap();
        assert_eq!(settings.fetch_interval, NanoDuration(30_000_000_000));
        assert_eq!(settings.mirror_interval, NanoDuration(7_200_000_000_000));
        assert_eq!(settings.index_timeout, NanoDuration(5_400_000_000_000));
        assert_eq!(settings.max_log_age, NanoDuration(3_600_000_000_000));
    }

    #[test]
    fn negative_durations_are_kept_as_configured() {
        let settings = IndexerSettings::resolve(&config("fetch_interval: -1s\n"), cpus(4)).unwrap();
        assert_eq!(settings.fetch_interval, NanoDuration(-1_000_000_000));
    }

    #[test]
    fn parallelism_is_the_rounded_share_of_cpus() {
        let cases = [
            ("cpu_fraction: 0.5\n", 3, 2),
            ("cpu_fraction: 0.5\n", 5, 3),
            ("cpu_fraction: 1\n", 6, 6),
            ("cpu_fraction: 0.1\n", 4, 1),
            ("", 1, 1),
            ("", 16, 4),
        ];
        for (yaml, available, expected) in cases {
            let settings = IndexerSettings::resolve(&config(yaml), cpus(available)).unwrap();
            assert_eq!(
                settings.parallelism,
                zoekt_index::Parallelism::from(cpus(expected)),
                "{yaml:?} with {available} cpus"
            );
        }
    }

    #[test]
    fn a_tiny_fraction_still_indexes_with_one_thread() {
        let settings = IndexerSettings::resolve(&config("cpu_fraction: 0.01\n"), cpus(2)).unwrap();
        assert_eq!(
            settings.parallelism,
            zoekt_index::Parallelism::from(cpus(1))
        );
    }

    #[test]
    fn a_fraction_outside_zero_to_one_is_invalid() {
        for (yaml, fraction) in [
            ("cpu_fraction: 1.5\n", 1.5),
            ("cpu_fraction: -0.25\n", -0.25),
        ] {
            let err = IndexerSettings::resolve(&config(yaml), cpus(4)).unwrap_err();
            assert!(
                matches!(err, SettingsError::CpuFraction(f) if f == fraction),
                "{err:?}"
            );
            assert_eq!(err.to_string(), format!("invalid cpu_fraction {fraction}"));
        }
    }
}
