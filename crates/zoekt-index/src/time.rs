//! Go's `time.Time` as stored in shard metadata: an instant with the UTC
//! offset it was recorded in.

use chrono::{DateTime, Datelike, FixedOffset};

/// An instant plus the UTC offset it was recorded in (Go `time.Time`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(chrono::DateTime<chrono::FixedOffset>);

impl Timestamp {
    /// The current time in the local offset (Go `time.Now()`).
    pub fn now() -> Timestamp {
        Timestamp(chrono::Local::now().fixed_offset())
    }

    /// Seconds since the Unix epoch (Go `Time.Unix`).
    pub fn unix_seconds(&self) -> i64 {
        self.0.timestamp()
    }

    pub fn as_datetime(&self) -> &chrono::DateTime<chrono::FixedOffset> {
        &self.0
    }

    /// Go `monthsSince1970`: months since January 1970 in the timestamp's own
    /// offset, 0 for instants before the epoch, capped at `u16::MAX`.
    ///
    /// Like Go, an instant just after the epoch in a negative offset is still
    /// in December 1969 locally; the resulting -1 wraps to `u16::MAX` as
    /// Go's `uint16(-1)` does.
    pub(crate) fn months_since_1970(&self) -> u16 {
        if self.0.timestamp() < 0 {
            return 0;
        }
        let months = (i64::from(self.0.year()) - 1970) * 12 + i64::from(self.0.month0());
        // Go: uint16(min(months, math.MaxUint16)) truncates to the low 16 bits.
        months.min(i64::from(u16::MAX)) as u16
    }
}

impl Default for Timestamp {
    /// Go's zero `time.Time`: January 1, year 1, 00:00:00 UTC.
    fn default() -> Timestamp {
        let zero = DateTime::from_timestamp(GO_ZERO_TIME_UNIX, 0)
            .expect("January 1 of year 1 is within chrono's range");
        Timestamp(zero.with_timezone(&FixedOffset::east_opt(0).expect("zero offset is valid")))
    }
}

/// Unix seconds of Go's zero time, 0001-01-01T00:00:00Z.
const GO_ZERO_TIME_UNIX: i64 = -62_135_596_800;

impl From<chrono::DateTime<chrono::FixedOffset>> for Timestamp {
    fn from(datetime: chrono::DateTime<chrono::FixedOffset>) -> Timestamp {
        Timestamp(datetime)
    }
}
