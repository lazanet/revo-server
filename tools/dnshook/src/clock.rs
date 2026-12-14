//! Move the clock the game sees, without moving the machine's.
//!
//! # Why this exists
//!
//! A title whose online service has been retired can refuse to connect on its
//! own, before it sends a single packet. PES 2017 does exactly that: it shows
//! "The network service for this title was terminated on 05/17/2018 4:00
//! (UTC)" and returns, never resolving its gate. No server can answer a
//! decision the client makes before it asks anything, so the only place to act
//! is inside the client, which is what this DLL already does for name
//! resolution.
//!
//! Whether that decision is a clock comparison is **not established**. The
//! sunset date is not a constant anywhere in `PES2017.exe`, but the message
//! itself is not in any shipped file either - both would sit in the
//! executable's encrypted `.sdata` - so its absence is not evidence. This is
//! the experiment that answers the question, and it is also the fix if the
//! answer is yes.
//!
//! # What it does
//!
//! Applies a constant offset to every wall-clock read that goes through the
//! Win32 entry points, computed once at load as the difference between the
//! configured date and the real clock. A constant offset rather than a frozen
//! value, so time still advances: a frozen clock breaks timeouts, animation and
//! anything measuring an interval, and would look like a hang rather than a
//! result.
//!
//! `GetTickCount` and the performance counter are deliberately **not** hooked.
//! They measure elapsed time since boot, not the date, and shifting them breaks
//! exactly what the constant offset was chosen to protect.

/// Ticks between 1601-01-01 and 1970-01-01, the epoch difference Win32 uses.
#[cfg_attr(not(windows), allow(dead_code))] // only the Windows hooks call it; tests cover it everywhere
const UNIX_EPOCH_TICKS: i64 = 11_644_473_600 * 10_000_000;

/// Parse `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM:SS` into Win32 ticks, always UTC.
///
/// Hand-rolled rather than pulled from a date crate, because this DLL is
/// downloaded next to a game executable and every dependency is weight an
/// operator has to trust.
#[cfg_attr(not(windows), allow(dead_code))] // only the Windows hooks call it; tests cover it everywhere
fn parse_utc(text: &str) -> Option<i64> {
    let (date, time) = match text.split_once(['T', ' ']) {
        Some((d, t)) => (d, t),
        None => (text, "00:00:00"),
    };
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut parts = time.trim_end_matches('Z').split(':');
    let hour: i64 = parts.next().unwrap_or("0").parse().ok()?;
    let minute: i64 = parts.next().unwrap_or("0").parse().ok()?;
    let second: i64 = parts.next().unwrap_or("0").parse().ok()?;
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let unix = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
    Some(unix * 10_000_000 + UNIX_EPOCH_TICKS)
}

/// Days from 1970-01-01 to a civil date, by Howard Hinnant's algorithm. Correct
/// for any proleptic Gregorian date, which is more than this needs and costs
/// nothing.
#[cfg_attr(not(windows), allow(dead_code))] // only the Windows hooks call it; tests cover it everywhere
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(windows)]
pub use windows_clock::{
    arm, armed, hook_get_local_time, hook_get_system_time, hook_get_system_time_as_file_time,
};

#[cfg(windows)]
mod windows_clock {
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

    use super::parse_utc;
    use crate::log::log_line;
    use crate::sys::{
        FileTimeToSystemTime, GetLocalTime, GetSystemTime, GetSystemTimeAsFileTime,
        SystemTimeToFileTime, FILETIME, SYSTEMTIME,
    };

    /// Offset in 100ns ticks, added to every clock read.
    static OFFSET: AtomicI64 = AtomicI64::new(0);
    static ACTIVE: AtomicBool = AtomicBool::new(false);

    /// Arm the shift from a configured date. An empty string leaves the clock
    /// alone, which is the default and what every title but a retired one
    /// wants.
    pub fn arm(date: &str) {
        let date = date.trim();
        if date.is_empty() {
            return;
        }
        let Some(target) = parse_utc(date) else {
            log_line(&format!(
                "clock: {date:?} is not YYYY-MM-DD[THH:MM:SS], ignored"
            ));
            return;
        };
        let mut now = FILETIME::default();
        unsafe { GetSystemTimeAsFileTime(&mut now) };
        let offset = target - now.ticks() as i64;
        OFFSET.store(offset, Ordering::Release);
        ACTIVE.store(true, Ordering::Release);
        log_line(&format!(
            "clock: pretending it is {date} UTC, offset {} days",
            offset / (10_000_000 * 86_400),
        ));
    }

    /// Whether the shift is armed, so the patcher installs these hooks only
    /// when a deployment asked for them.
    pub fn armed() -> bool {
        ACTIVE.load(Ordering::Acquire)
    }

    fn shifted_ticks() -> u64 {
        let mut now = FILETIME::default();
        unsafe { GetSystemTimeAsFileTime(&mut now) };
        (now.ticks() as i64 + OFFSET.load(Ordering::Acquire)).max(0) as u64
    }

    pub unsafe extern "system" fn hook_get_system_time_as_file_time(out: *mut FILETIME) {
        if out.is_null() {
            return;
        }
        *out = FILETIME::from_ticks(shifted_ticks());
    }

    pub unsafe extern "system" fn hook_get_system_time(out: *mut SYSTEMTIME) {
        if out.is_null() {
            return;
        }
        let ticks = FILETIME::from_ticks(shifted_ticks());
        // A conversion Win32 refuses means the offset put the clock outside the
        // range it represents. Falling back to the real time beats leaving the
        // caller's buffer untouched for it to read as stack garbage.
        if FileTimeToSystemTime(&ticks, out) == 0 {
            GetSystemTime(out);
        }
    }

    /// Local time gets the same offset applied to the real local time, so the
    /// machine's time zone still applies. Converting UTC and adding a zone bias
    /// by hand would get daylight saving wrong for the pretended date.
    pub unsafe extern "system" fn hook_get_local_time(out: *mut SYSTEMTIME) {
        if out.is_null() {
            return;
        }
        let mut local = SYSTEMTIME::default();
        GetLocalTime(&mut local);
        let mut as_file = FILETIME::default();
        if SystemTimeToFileTime(&local, &mut as_file) == 0 {
            *out = local;
            return;
        }
        let shifted = (as_file.ticks() as i64 + OFFSET.load(Ordering::Acquire)).max(0) as u64;
        if FileTimeToSystemTime(&FILETIME::from_ticks(shifted), out) == 0 {
            *out = local;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_convert_to_the_ticks_win32_uses() {
        assert_eq!(parse_utc("1970-01-01"), Some(UNIX_EPOCH_TICKS));
        // 2018-05-17 04:00:00 UTC is 1526529600 in Unix seconds: the moment
        // PES 2017 says its service ended.
        let want = 1_526_529_600i64 * 10_000_000 + UNIX_EPOCH_TICKS;
        assert_eq!(parse_utc("2018-05-17T04:00:00"), Some(want));
        assert_eq!(parse_utc("2018-05-17 04:00:00Z"), Some(want));
    }

    #[test]
    fn a_date_only_value_means_midnight() {
        assert_eq!(parse_utc("2018-05-17"), parse_utc("2018-05-17T00:00:00"));
    }

    /// Leap years are what a hand-rolled calendar gets wrong, so both century
    /// rules are checked.
    #[test]
    fn leap_years_are_handled_including_the_century_rules() {
        assert_eq!(
            days_from_civil(2000, 3, 1) - days_from_civil(2000, 2, 28),
            2
        );
        assert_eq!(
            days_from_civil(1900, 3, 1) - days_from_civil(1900, 2, 28),
            1
        );
        assert_eq!(
            days_from_civil(2020, 3, 1) - days_from_civil(2020, 2, 28),
            2
        );
    }

    #[test]
    fn nonsense_is_rejected_rather_than_silently_shifting_the_clock() {
        for bad in [
            "",
            "not-a-date",
            "2018-13-01",
            "2018-05-32",
            "2018-05-17T25:00:00",
            "2018-05",
        ] {
            assert_eq!(parse_utc(bad), None, "{bad:?} should not parse");
        }
    }
}
