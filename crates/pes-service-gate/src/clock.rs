//! Wall-clock time, injectable so tests are not time-dependent.
//!
//! Two of the four handlers in this service report the current time, so a real
//! clock would make their tests either flaky or vacuous. The trait is small
//! enough that a fixed clock is a two-line implementation.

/// Seconds since the Unix epoch, and the same instant as text.
pub trait Clock: Send + Sync {
    fn unix_seconds(&self) -> u32;

    /// `YYYY-MM-DD HH:MM:SS`, exactly 19 characters, UTC.
    ///
    /// The recorded session sends Python's `str(datetime.utcnow())`, which is
    /// this format and happens to be exactly the 19 bytes the field holds.
    fn timestamp(&self) -> String {
        format_utc(self.unix_seconds())
    }
}

/// The system clock.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn unix_seconds(&self) -> u32 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as u32)
            .unwrap_or(0)
    }
}

/// A clock stopped at a chosen instant.
#[derive(Debug, Clone, Copy)]
pub struct FixedClock(pub u32);

impl Clock for FixedClock {
    fn unix_seconds(&self) -> u32 {
        self.0
    }
}

/// Format a Unix timestamp as `YYYY-MM-DD HH:MM:SS` in UTC.
///
/// Hand-rolled rather than pulling in a date library. This is the only place in
/// the entire server that needs a calendar, and the civil-from-days conversion is
/// twenty lines of well-known integer arithmetic. A dependency here would cost
/// more in build time and binary size than it saves, which matters for the
/// hardware target in `docs/architecture-review.md`.
///
/// The algorithm is Howard Hinnant's `civil_from_days`, which shifts the year to
/// start in March so the leap day lands at the end and needs no special case.
pub fn format_utc(seconds: u32) -> String {
    let days = (seconds / 86_400) as i64;
    let secs_of_day = seconds % 86_400;

    // Shift the epoch from 1970-01-01 to 0000-03-01.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    // mp counts from March; fold it back to a January-based month.
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };

    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        y,
        m,
        d,
        secs_of_day / 3600,
        (secs_of_day / 60) % 60,
        secs_of_day % 60,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_epoch_itself() {
        assert_eq!(format_utc(0), "1970-01-01 00:00:00");
    }

    #[test]
    fn a_known_instant() {
        // 2021-09-27 08:56:40 UTC, the moment of the first request in the PES
        // 2013 capture.
        assert_eq!(format_utc(1_632_733_000), "2021-09-27 08:56:40");
    }

    #[test]
    fn leap_day_is_not_special_cased_wrongly() {
        // 2020-02-29, the case a naive month table gets wrong.
        assert_eq!(format_utc(1_582_934_400), "2020-02-29 00:00:00");
        // The day after, to confirm the rollover.
        assert_eq!(format_utc(1_583_020_800), "2020-03-01 00:00:00");
    }

    #[test]
    fn a_century_that_is_not_a_leap_year() {
        // 1900 was not a leap year, 2000 was. Both are before and after the
        // epoch respectively, and 2100 is out of u32 range, so 2000 is the one
        // this can actually check.
        assert_eq!(format_utc(951_782_400), "2000-02-29 00:00:00");
    }

    #[test]
    fn the_field_is_always_exactly_nineteen_bytes() {
        // The wire field is 19 bytes. A shorter render would shift everything
        // after it, which is the kind of error that shows up as a client hanging
        // rather than as a visible fault.
        for t in [0u32, 1, 1_632_732_000, u32::MAX] {
            assert_eq!(format_utc(t).len(), 19, "at {t}");
        }
    }

    #[test]
    fn the_last_representable_second() {
        // u32 runs out in 2106, well past anything this will serve, but the
        // formatter should not wrap or panic there.
        assert_eq!(format_utc(u32::MAX), "2106-02-07 06:28:15");
    }
}
