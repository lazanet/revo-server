//! Warnings, bans with an end, and the automatic sanctions behind
//! `[moderation]`.
//!
//! Every sanction is a row in the account table's `sanctions`
//! (`pes_storage_sqlite::SanctionRow`): a warning (W), a ban (B) or an
//! inactive mark (I), with a reason and an end (0 is permanent). The hourly
//! job ends the ones whose time is up, a ban's end lifting the account's ban.
//! With `[moderation] enabled = true` it also, once a week, warns or bans
//! players who keep disconnecting, and a banned word in chat bans its sender.
//! Every rule and number below is chosen.

use pes_storage_sqlite::{SanctionKind, SqliteIdentity, SqliteStorage};
use pes_world::ids::UserId;
use serde::{Deserialize, Serialize};

/// `[moderation]`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct ModerationConfig {
    /// The weekly disconnect check and the banned-word ban. Expiry runs
    /// either way.
    pub enabled: bool,
}

/// Disconnects in a week that earn a warning.
pub const WARN_AT: u32 = 3;
/// Disconnects in a week that earn a ban.
pub const BAN_AT: u32 = 7;
/// Days a weekly warning stands.
pub const WARNING_DAYS: i64 = 7;

const DAY: i64 = 86_400;
const WEEK: i64 = 7 * DAY;

/// Days of a disconnect ban: one more than the bans already served, times
/// the month's disconnects in tens, rounded up.
pub fn disconnect_ban_days(expired_bans: u32, disconnects_in_30_days: u32) -> i64 {
    i64::from(1 + expired_bans) * i64::from(disconnects_in_30_days.div_ceil(10).max(1))
}

/// Days of a banned-word ban: one, and two more for every ban already served.
pub fn word_ban_days(expired_bans: u32) -> i64 {
    1 + 2 * i64::from(expired_bans)
}

/// The week a Unix time falls in, counted from a Monday.
pub fn week_of(now: i64) -> i64 {
    // 1970-01-01 was a Thursday; four days on is the first Monday.
    (now - 4 * DAY).div_euclid(WEEK)
}

/// What the weekly check did to one account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sanctioned {
    Warned,
    Banned { days: i64 },
}

/// The weekly disconnect check: seven or more disconnects in the last week
/// ban (unless already banned in that week), three or more warn (unless a
/// warning stands).
pub fn weekly(
    identity: &mut SqliteIdentity,
    storage: &SqliteStorage,
    now: i64,
) -> Result<Vec<(UserId, Sanctioned)>, String> {
    let week = storage
        .disconnects_since(now - WEEK)
        .map_err(|e| e.to_string())?;
    let month: std::collections::HashMap<u32, u32> = storage
        .disconnects_since(now - 30 * DAY)
        .map_err(|e| e.to_string())?
        .into_iter()
        .collect();
    let mut done = Vec::new();
    for (account, count) in week {
        let account = UserId(account);
        if count >= BAN_AT {
            if identity
                .banned_since(account, now - WEEK)
                .map_err(|e| e.to_string())?
            {
                continue;
            }
            let served = identity.expired_bans(account).map_err(|e| e.to_string())?;
            let days =
                disconnect_ban_days(served, month.get(&account.get()).copied().unwrap_or(count));
            let reason = format!("{count} disconnects in a week");
            identity
                .add_sanction(account, SanctionKind::Ban, &reason, now, days)
                .map_err(|e| e.to_string())?;
            done.push((account, Sanctioned::Banned { days }));
        } else if count >= WARN_AT {
            if identity
                .has_active_sanction(account, SanctionKind::Warning)
                .map_err(|e| e.to_string())?
            {
                continue;
            }
            let reason = format!("{count} disconnects in a week");
            identity
                .add_sanction(account, SanctionKind::Warning, &reason, now, WARNING_DAYS)
                .map_err(|e| e.to_string())?;
            done.push((account, Sanctioned::Warned));
        }
    }
    Ok(done)
}

/// Ban an account whose chat hit a banned word. Returns the days.
pub fn banned_word(
    identity: &mut SqliteIdentity,
    account: UserId,
    line: &str,
    now: i64,
) -> Result<i64, String> {
    let served = identity.expired_bans(account).map_err(|e| e.to_string())?;
    let days = word_ban_days(served);
    identity
        .add_sanction(
            account,
            SanctionKind::Ban,
            &word_ban_reason(line),
            now,
            days,
        )
        .map_err(|e| e.to_string())?;
    Ok(days)
}

/// The sanction's reason, quoting the line (cut to 120 characters).
fn word_ban_reason(line: &str) -> String {
    if line.is_empty() {
        return "a banned word in chat".into();
    }
    let cut: String = line.chars().take(120).collect();
    format!("a banned word in chat: \"{cut}\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_ban_quotes_the_line() {
        assert_eq!(word_ban_reason(""), "a banned word in chat");
        assert_eq!(
            word_ban_reason("you are rude"),
            "a banned word in chat: \"you are rude\""
        );
        assert_eq!(
            word_ban_reason(&"x".repeat(200)).chars().count(),
            23 + 2 + 120
        );
    }

    #[test]
    fn ban_lengths_follow_the_rules() {
        assert_eq!(disconnect_ban_days(0, 7), 1);
        assert_eq!(disconnect_ban_days(0, 11), 2);
        assert_eq!(disconnect_ban_days(2, 25), 9);
        assert_eq!(word_ban_days(0), 1);
        assert_eq!(word_ban_days(3), 7);
    }

    #[test]
    fn a_week_starts_on_monday() {
        // 2026-10-05 is a Monday, 2026-10-04 a Sunday.
        let monday = 1_791_158_400;
        assert_eq!(week_of(monday), week_of(monday + 6 * DAY + 86_399));
        assert_eq!(week_of(monday - 1) + 1, week_of(monday));
    }

    fn played_and_dropped(storage: &mut SqliteStorage, profile: i32, account: u32, times: u32) {
        use pes_storage::storage::Storage;
        use pes_world::command::Event;
        use pes_world::ids::{MatchId, ProfileId, RoomId};
        let mut events = vec![Event::ProfileCreated {
            profile: ProfileId(profile),
            user: UserId(account),
            name: format!("p{profile}"),
            slot: 0,
        }];
        for i in 0..times {
            events.push(Event::MatchAbandoned {
                match_id: MatchId(u64::from(i) + 1),
                room: RoomId(1),
                by: ProfileId(profile),
            });
        }
        // A batch per account, each its own sequence number.
        storage.apply(u64::from(account), &events).unwrap();
    }

    #[test]
    fn the_weekly_check_warns_at_three_and_bans_at_seven() {
        let mut storage = SqliteStorage::in_memory().unwrap();
        let mut identity = SqliteIdentity::in_memory().unwrap();
        let warned = identity.register("warned", "password1").unwrap();
        let banned = identity.register("banned", "password1").unwrap();
        played_and_dropped(&mut storage, 10, warned.get(), 3);
        played_and_dropped(&mut storage, 20, banned.get(), 7);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let done = weekly(&mut identity, &storage, now).unwrap();
        assert_eq!(
            done,
            vec![
                (warned, Sanctioned::Warned),
                (banned, Sanctioned::Banned { days: 1 })
            ]
        );
        assert_eq!(
            identity.account_row(banned).unwrap().unwrap().status,
            "banned"
        );
        // Run again the same week: nothing more.
        assert!(weekly(&mut identity, &storage, now).unwrap().is_empty());
        // The ban ends a day on, and the account is let in again.
        assert_eq!(identity.expire_sanctions(now + DAY).unwrap(), vec![banned]);
        assert_eq!(
            identity.account_row(banned).unwrap().unwrap().status,
            "active"
        );
        assert_eq!(identity.expired_bans(banned).unwrap(), 1);
        assert_eq!(
            banned_word(&mut identity, banned, "", now + DAY).unwrap(),
            3
        );
    }
}
