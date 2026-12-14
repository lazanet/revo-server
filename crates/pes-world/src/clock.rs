//! Calendar arithmetic on the World's clock (Unix seconds, UTC), for the few
//! lines and records that carry a date as text.

/// The proleptic Gregorian date of a day count since the Unix epoch, as
/// `(year, month, day)`: the standard constant-time civil-from-days
/// conversion, with no library and no floating point.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `(hour, minute, second)` of a Unix time, UTC.
pub fn time_of_day(now: i64) -> (u32, u32, u32) {
    let s = now.rem_euclid(86_400) as u32;
    (s / 3600, s / 60 % 60, s % 60)
}

/// `YYYY-MM-DD HH:MM:SS`, UTC.
pub fn date_time(now: i64) -> String {
    let (y, m, d) = civil_from_days(now.div_euclid(86_400));
    let (h, mi, s) = time_of_day(now);
    format!("{y:04}-{m:02}-{d:02} {h:02}:{mi:02}:{s:02}")
}

/// C's `ctime` layout without its newline (`Mon Oct  5 00:00:01 2026`), UTC.
pub fn ctime(now: i64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = now.div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let (h, mi, s) = time_of_day(now);
    let weekday = DAYS[days.rem_euclid(7) as usize];
    format!(
        "{weekday} {} {d:>2} {h:02}:{mi:02}:{s:02} {y}",
        MONTHS[m as usize - 1]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_read_as_a_calendar_would() {
        // 2026-10-05 00:00:01 UTC, a Monday.
        let t = 1_791_158_401;
        assert_eq!(date_time(t), "2026-10-05 00:00:01");
        assert_eq!(ctime(t), "Mon Oct  5 00:00:01 2026");
        assert_eq!(ctime(0), "Thu Jan  1 00:00:00 1970");
    }
}
