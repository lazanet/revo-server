//! `[[events]]`, `[[efootball_league]]` and `[[matchday]]`: the competitions a
//! PES 2017 or PES 2021 deployment runs.
//!
//! Konami scheduled these; nothing about one is a fact about the game, so each
//! is written here by the operator and handed to
//! `pes_era_keyvalue::competitions`, which checks every enumerated field
//! against the spellings the client knows before the server starts. Times are
//! Unix seconds or a UTC date, `"2026-10-01"` or `"2026-10-01T18:00:00Z"`.

use serde::{Deserialize, Serialize};

use pes_era_keyvalue::competitions as comp;

pub use pes_era_keyvalue::moment::Moment;

/// One `[[events]]` entry. See `pes_era_keyvalue::competitions::Event`, whose
/// fields these are, for what each one means to the client.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields, default)]
pub struct EventConfig {
    pub id: i64,
    pub name: String,
    /// `EVENT` (against players) or `COM` (against the computer).
    pub mode: String,
    /// `ONEMATCH`, `KO`, `LEAGUE`, `COMEVENT` or `EXHIBITION`.
    pub kind: String,
    pub start: Moment,
    pub end: Moment,
    /// `NOTYPE`, `NATIONAL`, `CLUB`, `TEAMSPIRIT`, `TEAMSTRENGTH` or `COACH`.
    /// Empty is `NOTYPE`.
    pub entry_type: String,
    pub entry_national_id: Option<i64>,
    pub entry_team_id: Option<i64>,
    pub entry_player_num: Option<i64>,
    pub entry_teamspirit_min: Option<i64>,
    pub entry_teamspirit_max: Option<i64>,
    pub entry_teamstrength_min: Option<i64>,
    pub entry_teamstrength_max: Option<i64>,
    pub entry_coach_id: Option<i64>,
    pub cpu_level: Option<String>,
    pub difficulty: Option<String>,
    pub add_limit_vscom_win_rate: Option<i64>,
    pub add_limit_rating_min: Option<i64>,
    pub add_limit_rating_max: Option<i64>,
    pub add_limit_match_num_min: Option<i64>,
    pub add_limit_match_num_max: Option<i64>,
    pub squad_bonus: bool,
    pub coop: bool,
    pub locked: bool,
    pub clear_match_num: i64,
    pub clear_win_point: i64,
    pub ball_id: Option<i64>,
    /// The id of an event that has to be cleared first.
    pub precondition: Option<i64>,
    /// When a search for an opponent is allowed inside `start..end`, as
    /// repeating weekly windows. Empty is any time. Only an `EVENT` is gated.
    pub windows: Vec<WindowConfig>,
    /// Players allowed to enter, by player id (the low 32 bits of the Steam
    /// id, which is the `pid` the logs show). Empty is open to everyone.
    pub invite: Vec<i64>,
}

/// One `[[competitions]]` entry: a knockout cup PES 2017 lists under
/// Competition > Online. Players enter between `start` and `end`; the cup is
/// played in the World like PES 2013's (`pes_era_keyvalue::pes2013_compe`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields, default)]
pub struct CompetitionConfig {
    /// At least 100, so it cannot collide with PES 2013's own cups.
    pub id: u32,
    pub name: String,
    /// Places: 2, 4, 8 or 16.
    pub capacity: u8,
    pub start: Moment,
    pub end: Moment,
}

/// A cup's name as the `'static` string an offer holds. Each distinct name is
/// leaked once, so editing cups from the panel does not grow memory without
/// bound.
fn intern(name: &str) -> &'static str {
    static NAMES: std::sync::Mutex<std::collections::BTreeSet<&'static str>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(known) = names.get(name) {
        return known;
    }
    let leaked: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.insert(leaked);
    leaked
}

/// The offers `[[competitions]]` defines, checked.
pub fn offers(
    list: &[CompetitionConfig],
) -> Result<Vec<pes_era_keyvalue::pes2013_compe::Offer>, String> {
    let mut seen = std::collections::BTreeSet::new();
    list.iter()
        .map(|c| {
            if c.id < 100
                || !seen.insert(c.id)
                || pes_era_fixedbinary::pes6_compe::COMPE_IDS.contains(&c.id)
            {
                return Err(format!(
                    "competition {}: the id must be unique, at least 100 and outside {} to {}, which PES 5 and PES 6 cups use",
                    c.id,
                    pes_era_fixedbinary::pes6_compe::COMPE_IDS.start(),
                    pes_era_fixedbinary::pes6_compe::COMPE_IDS.end()
                ));
            }
            if !matches!(c.capacity, 2 | 4 | 8 | 16) {
                return Err(format!(
                    "competition {}: capacity must be 2, 4, 8 or 16",
                    c.id
                ));
            }
            if c.name.is_empty() || c.end.0 <= c.start.0 {
                return Err(format!(
                    "competition {}: needs a name and an end after its start",
                    c.id
                ));
            }
            Ok(pes_era_keyvalue::pes2013_compe::Offer {
                compe: c.id,
                name: intern(&c.name),
                capacity: c.capacity,
                window: Some((c.start.0, c.end.0)),
            })
        })
        .collect()
}

/// One repeating matchmaking window of an `[[events]]` entry, in UTC:
/// `{ days = "weekend", start = "18:00", minutes = 120 }`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields, default)]
pub struct WindowConfig {
    /// `"daily"`, `"weekdays"`, `"weekend"`, or a list of `"mon"` to `"sun"`.
    pub days: Days,
    /// `"HH:MM"`, UTC.
    pub start: String,
    /// How long it stays open. It may run past midnight and past Sunday.
    pub minutes: u32,
}

/// The days of a [`WindowConfig`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Days {
    Named(String),
    List(Vec<String>),
}

impl Default for Days {
    fn default() -> Self {
        Days::Named("daily".into())
    }
}

fn day_bit(name: &str) -> Option<u8> {
    let i = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
        .iter()
        .position(|d| name.len() >= 3 && name.to_ascii_lowercase().starts_with(d))?;
    Some(1 << i)
}

fn window(event: i64, w: &WindowConfig) -> Result<comp::Window, String> {
    let days = match &w.days {
        Days::Named(n) => match n.to_ascii_lowercase().as_str() {
            "daily" => comp::DAYS_ALL,
            "weekend" => comp::DAYS_WEEKEND,
            "weekdays" => comp::DAYS_ALL & !comp::DAYS_WEEKEND,
            other => day_bit(other).ok_or_else(|| {
                format!("event {event}: window days {n:?} is not daily, weekdays, weekend or a day name")
            })?,
        },
        Days::List(list) => list.iter().try_fold(0u8, |bits, d| {
            day_bit(d)
                .map(|b| bits | b)
                .ok_or_else(|| format!("event {event}: {d:?} is not a day name (mon to sun)"))
        })?,
    };
    let start_minute = w
        .start
        .split_once(':')
        .and_then(|(h, m)| Some((h.trim().parse::<u32>().ok()?, m.trim().parse::<u32>().ok()?)))
        .filter(|(h, m)| *h < 24 && *m < 60)
        .map(|(h, m)| h * 60 + m)
        .ok_or_else(|| format!("event {event}: window start {:?} is not \"HH:MM\"", w.start))?;
    Ok(comp::Window {
        days,
        start_minute,
        minutes: w.minutes,
    })
}

/// One `[[efootball_league]]` entry. See
/// `pes_era_keyvalue::competitions::League`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields, default)]
pub struct LeagueConfig {
    pub id: i64,
    pub name: String,
    /// `PES_LEAGUE_MATCH_1VS1`, `PES_LEAGUE_MATCH_1VS1_RANDOM`,
    /// `PES_LEAGUE_MATCH_3VS3` or `PES_LEAGUE_MATCH_1VS1_LOBBY`. Empty is the
    /// first.
    pub match_type: String,
    pub myclub: bool,
    pub start: Moment,
    pub end: Moment,
    /// Last moment to enter. Unset is the end.
    pub entry_until: Option<Moment>,
    /// Last moment a match counts. Unset is the end.
    pub matches_until: Option<Moment>,
    pub entry_user_max: Option<i64>,
    pub overview: String,
    pub reward_info: String,
    pub team_ids: Vec<i64>,
    pub regulation_match_num: Option<i64>,
    pub matching_first_date: Option<Moment>,
    /// Seconds.
    pub matching_time: Option<i64>,
    /// Seconds.
    pub matching_interval: Option<i64>,
    pub ball_id: Option<i64>,
    /// The Terms of Use page the entry dialog links to.
    pub eula_url: Option<String>,
}

/// One side of a `[[matchday]]`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields, default)]
pub struct MatchdayGroupConfig {
    pub name: String,
    pub description: String,
    pub team_ids: Vec<i64>,
}

/// One `[[matchday]]` entry. See `pes_era_keyvalue::competitions::Matchday`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields, default)]
pub struct MatchdayConfig {
    pub id: i64,
    pub name: String,
    /// `SINGLE_MATCH` or `COOP_MATCH`. Empty is `SINGLE_MATCH`.
    pub match_type: String,
    /// `MATCHDAY_SQUAD_SPECIAL` or `MATCHDAY_SQUAD_MYCLUB`. Empty is the
    /// special squad: with the myClub squad a player who has no myClub team
    /// crashes on entering the Matchday menu (observed, a null myClub team
    /// read at `0x141795190`).
    pub squad_type: String,
    /// `MATCHDAY_GROUP_TYPE_TEAM`, `_LEAGUE`, `_NATIONAL` or `_OTHER`. Empty is
    /// `TEAM`.
    pub group_type: String,
    /// `MATCHDAY_RATING_RANK_NONE`, `_ACADEMY`, `_PRO` or `_ELITE`. Empty is
    /// `NONE`.
    pub rating_rank: String,
    pub start: Moment,
    /// Last moment to pick a side. Unset is the end of the group matches.
    pub entry_until: Option<Moment>,
    /// End of the group stage, when points stop counting.
    pub group_matches_until: Moment,
    pub end: Moment,
    pub entry_user_max: Option<i64>,
    pub group_a: MatchdayGroupConfig,
    pub group_b: MatchdayGroupConfig,
    pub ball_id: Option<i64>,
}

fn or<'a>(value: &'a str, default: &'a str) -> String {
    if value.is_empty() { default } else { value }.to_string()
}

fn group(g: &MatchdayGroupConfig) -> comp::MatchdayGroup {
    comp::MatchdayGroup {
        name: g.name.clone(),
        description: g.description.clone(),
        team_ids: g.team_ids.clone(),
    }
}

/// The schedule the key-value handlers read, checked against the client's
/// spellings. An error names the entry and the value.
pub fn schedule(
    events: &[EventConfig],
    leagues: &[LeagueConfig],
    matchdays: &[MatchdayConfig],
) -> Result<comp::Schedule, String> {
    let schedule = comp::Schedule {
        events: events
            .iter()
            .map(|e| {
                Ok(comp::Event {
                    id: e.id,
                    mode: e.mode.clone(),
                    kind: e.kind.clone(),
                    name: e.name.clone(),
                    start: e.start.0,
                    end: e.end.0,
                    entry_type: or(&e.entry_type, "NOTYPE"),
                    entry_national_id: e.entry_national_id,
                    entry_team_id: e.entry_team_id,
                    entry_player_num: e.entry_player_num,
                    entry_teamspirit_min: e.entry_teamspirit_min,
                    entry_teamspirit_max: e.entry_teamspirit_max,
                    entry_teamstrength_min: e.entry_teamstrength_min,
                    entry_teamstrength_max: e.entry_teamstrength_max,
                    entry_coach_id: e.entry_coach_id,
                    cpu_level: e.cpu_level.clone(),
                    difficulty: e.difficulty.clone(),
                    add_limit_vscom_win_rate: e.add_limit_vscom_win_rate,
                    add_limit_rating_min: e.add_limit_rating_min,
                    add_limit_rating_max: e.add_limit_rating_max,
                    add_limit_match_num_min: e.add_limit_match_num_min,
                    add_limit_match_num_max: e.add_limit_match_num_max,
                    squad_bonus: e.squad_bonus,
                    coop: e.coop,
                    locked: e.locked,
                    clear_match_num: e.clear_match_num,
                    clear_win_point: e.clear_win_point,
                    ball_id: e.ball_id,
                    precondition: e.precondition,
                    windows: e
                        .windows
                        .iter()
                        .map(|w| window(e.id, w))
                        .collect::<Result<_, String>>()?,
                    invite: e.invite.clone(),
                })
            })
            .collect::<Result<_, String>>()?,
        leagues: leagues
            .iter()
            .map(|l| comp::League {
                id: l.id,
                name: l.name.clone(),
                match_type: or(&l.match_type, comp::LEAGUE_MATCH_TYPES[0]),
                myclub: l.myclub,
                start_date: l.start.0,
                end_date: l.end.0,
                entry_limit_date: l.entry_until.unwrap_or(l.end).0,
                match_end_date: l.matches_until.unwrap_or(l.end).0,
                entry_user_max: l.entry_user_max,
                overview: l.overview.clone(),
                reward_info: l.reward_info.clone(),
                team_ids: l.team_ids.clone(),
                regulation_match_num: l.regulation_match_num,
                matching_first_date: l.matching_first_date.map(|m| m.0),
                matching_time: l.matching_time,
                matching_interval: l.matching_interval,
                ball_id: l.ball_id,
                eula_url: l.eula_url.clone().filter(|u| !u.is_empty()),
            })
            .collect(),
        matchdays: matchdays
            .iter()
            .map(|m| comp::Matchday {
                id: m.id,
                name: m.name.clone(),
                match_type: or(&m.match_type, comp::MATCHDAY_MATCH_TYPES[0]),
                squad_type: or(&m.squad_type, "MATCHDAY_SQUAD_SPECIAL"),
                group_type: or(&m.group_type, comp::MATCHDAY_GROUP_TYPES[0]),
                rating_rank: or(&m.rating_rank, comp::MATCHDAY_RATING_RANKS[0]),
                start_date: m.start.0,
                entry_limit_date: m.entry_until.unwrap_or(m.group_matches_until).0,
                end_group_match_date: m.group_matches_until.0,
                // The final is not hosted, so the pick-up moment is when the
                // group stage ends.
                pickup_member_date: m.group_matches_until.0,
                end_date: m.end.0,
                entry_user_max: m.entry_user_max,
                group_a: group(&m.group_a),
                group_b: group(&m.group_b),
                ball_id: m.ball_id,
            })
            .collect(),
    };
    schedule.check()?;
    Ok(schedule)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_era_keyvalue::moment::parse_utc;

    #[test]
    fn dates_read_as_utc_seconds() {
        assert_eq!(parse_utc("1970-01-01"), Some(0));
        assert_eq!(parse_utc("2026-10-01T18:00:00Z"), Some(1_790_877_600));
        assert_eq!(parse_utc("2000-02-29T00:00"), Some(951_782_400));
        assert_eq!(parse_utc("2026-13-01"), None);
        assert_eq!(parse_utc("tomorrow"), None);
    }

    /// The commented example in the shipped `revoserver.toml`, uncommented,
    /// is a valid schedule, so the documentation cannot drift from the code.
    #[test]
    fn the_shipped_example_is_valid() {
        #[derive(Deserialize)]
        struct File {
            events: Vec<EventConfig>,
            efootball_league: Vec<LeagueConfig>,
            matchday: Vec<MatchdayConfig>,
        }
        let shipped = include_str!("../../../revoserver.toml");
        let start = shipped
            .find("# [[events]]")
            .expect("the example is shipped");
        let example: String = shipped[start..]
            .lines()
            .map_while(|l| l.strip_prefix("# ").or_else(|| (l == "#").then_some("")))
            .collect::<Vec<_>>()
            .join("\n");
        let file: File = toml::from_str(&example).expect("the example parses");
        let s = schedule(&file.events, &file.efootball_league, &file.matchday)
            .expect("the example is valid");
        assert_eq!(
            (s.events.len(), s.leagues.len(), s.matchdays.len()),
            (1, 1, 1)
        );
    }

    #[test]
    fn a_schedule_reads_from_toml_and_is_checked() {
        #[derive(Deserialize)]
        struct File {
            events: Vec<EventConfig>,
            matchday: Vec<MatchdayConfig>,
        }
        let file: File = toml::from_str(
            r#"
            [[events]]
            id = 7
            name = "Weekend Cup"
            mode = "EVENT"
            kind = "LEAGUE"
            start = "2026-10-01"
            end = 1790900000
            clear_match_num = 5
            clear_win_point = 9

            [[matchday]]
            id = 3
            name = "Derby"
            start = "2026-10-01"
            group_matches_until = "2026-10-03"
            end = "2026-10-04"
            group_a = { name = "Home", team_ids = [101] }
            group_b = { name = "Away", team_ids = [102] }
            "#,
        )
        .expect("parses");
        let s = schedule(&file.events, &[], &file.matchday).expect("valid");
        assert_eq!(s.events[0].entry_type, "NOTYPE");
        assert_eq!(s.events[0].start, parse_utc("2026-10-01").unwrap());
        assert_eq!(s.matchdays[0].squad_type, "MATCHDAY_SQUAD_SPECIAL");
        assert_eq!(
            s.matchdays[0].entry_limit_date,
            parse_utc("2026-10-03").unwrap()
        );

        let mut wrong = file.events.clone();
        wrong[0].kind = "CUP".into();
        let err = schedule(&wrong, &[], &[]).unwrap_err();
        assert!(err.contains("event 7"), "{err}");
    }

    #[test]
    fn windows_read_from_toml_and_a_bad_one_names_the_event() {
        #[derive(Deserialize)]
        struct File {
            events: Vec<EventConfig>,
        }
        let file: File = toml::from_str(
            r#"
            [[events]]
            id = 7
            name = "Cup"
            mode = "EVENT"
            kind = "LEAGUE"
            start = "2026-10-01"
            end = "2026-11-01"
            invite = [5, 6]
            windows = [
              { days = "weekend", start = "18:00", minutes = 240 },
              { days = ["Wed", "friday"], start = "23:30", minutes = 60 },
              { days = "daily", start = "04:05", minutes = 10 },
            ]
            "#,
        )
        .expect("parses");
        let s = schedule(&file.events, &[], &[]).expect("valid");
        let w = &s.events[0].windows;
        assert_eq!(
            (w[0].days, w[0].start_minute, w[0].minutes),
            (comp::DAYS_WEEKEND, 1080, 240)
        );
        assert_eq!(w[1].days, 0b001_0100);
        assert_eq!(w[1].start_minute, 23 * 60 + 30);
        assert_eq!(w[2].days, comp::DAYS_ALL);
        assert_eq!(s.events[0].invite, [5, 6]);

        for (days, start, minutes) in [
            ("someday", "18:00", 60),
            ("daily", "6pm", 60),
            ("daily", "25:00", 60),
            ("daily", "18:00", 0),
        ] {
            let mut bad = file.events.clone();
            bad[0].windows = vec![WindowConfig {
                days: Days::Named(days.into()),
                start: start.into(),
                minutes,
            }];
            let err = schedule(&bad, &[], &[]).unwrap_err();
            assert!(err.contains("event 7") || err.contains("window"), "{err}");
        }
    }
}
