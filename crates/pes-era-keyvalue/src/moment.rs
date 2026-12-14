//! A moment in a deployment's configuration, written as Unix seconds or as a
//! UTC date: `"2026-10-01"` or `"2026-10-01T18:00:00Z"`. Shared by
//! `[[events]]` and `[myclub]`.

use serde::{Deserialize, Serialize};

/// A moment, written as Unix seconds or as a UTC date and time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Moment(pub i64);

impl Serialize for Moment {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_i64(self.0)
    }
}

impl<'de> Deserialize<'de> for Moment {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Seconds(i64),
            Text(String),
        }
        match Raw::deserialize(d)? {
            Raw::Seconds(n) => Ok(Moment(n)),
            Raw::Text(t) => parse_utc(&t).map(Moment).ok_or_else(|| {
                serde::de::Error::custom(format!(
                    "{t:?} is not a UTC date; write \"2026-10-01\" or \"2026-10-01T18:00:00Z\""
                ))
            }),
        }
    }
}

/// `YYYY-MM-DD`, optionally `THH:MM`, `:SS` and a trailing `Z`, as Unix
/// seconds. Only UTC, so an operator's schedule means the same wherever the
/// server runs.
pub fn parse_utc(text: &str) -> Option<i64> {
    let text = text.trim().trim_end_matches('Z');
    let (date, time) = text.split_once(['T', ' ']).unwrap_or((text, "00:00:00"));
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    if d.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return None;
    }
    let mut t = time.split(':').map(|p| p.parse::<i64>().ok());
    let (h, min) = (t.next()??, t.next()??);
    let s = t.next().unwrap_or(Some(0))?;
    if !(0..24).contains(&h) || !(0..60).contains(&min) || !(0..61).contains(&s) {
        return None;
    }
    // Days from the civil calendar (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3_600 + min * 60 + s)
}
