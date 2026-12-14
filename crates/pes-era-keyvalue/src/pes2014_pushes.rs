//! PES 2014's server pushes that name a way a match or a competition ends.
//!
//! READ: the field list of each decoder is in
//! `corpus/pes2014/reference/command-schema.txt`; every push is `result` plus
//! the fields below. The meaning of each push is INFERRED from PES 2013, which
//! has the same names with the same fields where it has them
//! (`docs/pes2013-in-match.md`, the table of server follow-ups); the
//! competition pushes are PES 2013's (`crate::pes2013_compe`) with the fields
//! PES 2014's decoders add.
//!
//! Values: every yes/no is `YES`/`NO` text (the form PES 2014's room lists use
//! and its decoders for these pushes read as text, OBSERVED for the room
//! lists, INFERRED here). Every number that nothing establishes is CHOSEN.

use pes_proto::KvMessage;
use pes_world::command::MatchEndReason;
use pes_world::competition::CompetitionUpdate;
use pes_world::model::Side;

use crate::pes2013_compe;
use crate::watches::push;

pub const INJURY: &str = "CMD_WATCH_INJURYGAMEEND";
pub const FORFEITED: &str = "CMD_WATCH_FORFEITEDGAMEEND";
pub const OWN_GOAL: &str = "CMD_WATCH_OWNGOALGAMEEND";
pub const ABNORMAL: &str = "CMD_WATCH_ABNORMALEND";
pub const SERVER_MATCH_END: &str = "CMD_WATCH_SERVERMATCHEND";
pub const COMPE_END: &str = "CMD_WATCH_COMPLG_END";
pub const COMPE_END_MATCH: &str = "CMD_WATCH_COMPLG_END_MATCH";
pub const COMPE_END_PRE: &str = "CMD_WATCH_COMPLG_END_PRE";
pub const COMPE_MATCH_START: &str = "CMD_WATCH_COMPLG_MATCH_START";
pub const COMPE_MATCH_START_TIME: &str = "CMD_WATCH_COMPLG_MATCH_START_TIME";

fn yes_no(v: bool) -> &'static str {
    if v {
        "YES"
    } else {
        "NO"
    }
}

fn side(s: Side) -> &'static str {
    match s {
        Side::Home => "HOME",
        Side::Away => "AWAY",
    }
}

/// `CMD_WATCH_INJURYGAMEEND`: the side that still has players, which wins.
pub fn injury_game_end(win_side: Side) -> KvMessage {
    let mut m = push(INJURY);
    m.set_text("win_side", side(win_side));
    m
}

/// `CMD_WATCH_FORFEITEDGAMEEND`, told to the player left in a match whose
/// opponent was lost, ahead of the result. The client answers
/// `CMD_REQ_FORFEITEDGAME_REPLY` (PES 2013, INFERRED for 2014).
pub fn forfeited_game_end() -> KvMessage {
    push(FORFEITED)
}

/// `CMD_WATCH_OWNGOALGAMEEND`: the match was abandoned for deliberate own goals.
pub fn own_goal_game_end() -> KvMessage {
    push(OWN_GOAL)
}

/// `CMD_WATCH_ABNORMALEND`. `reason` is `UNKNOWN`, `SYNC_FAILED` or `DEGRADE`
/// (PES 2013's table, `docs/pes2013-in-match.md`); the World does not keep which
/// a client reported, so [`end_notice`] sends `UNKNOWN`, the decoder's default.
pub fn abnormal_end(reason: &str) -> KvMessage {
    let mut m = push(ABNORMAL);
    m.set_text("reason", reason);
    m
}

/// `CMD_WATCH_SERVERMATCHEND`: the server ends the match at `limit_time`.
/// SEAM: nothing in the World ends a running match by the clock, so nothing
/// sends this yet; the field is a number (the unit is not read, CHOSEN seconds).
pub fn server_match_end(limit_time: i64) -> KvMessage {
    let mut m = push(SERVER_MATCH_END);
    m.set_num("limit_time", limit_time);
    m
}

/// The push that announces how a match ended, sent ahead of
/// `CMD_WATCH_GAMEADDPOINT`, or `None` for an end that has no notice of its own
/// (a played match, and a give-up, which has `CMD_WATCH_GIVEUP`).
pub fn end_notice(reason: MatchEndReason) -> Option<KvMessage> {
    match reason {
        MatchEndReason::Injury { winner } => Some(injury_game_end(winner)),
        MatchEndReason::Forfeited => Some(forfeited_game_end()),
        MatchEndReason::OwnGoal => Some(own_goal_game_end()),
        MatchEndReason::Abnormal => Some(abnormal_end("UNKNOWN")),
        MatchEndReason::Normal | MatchEndReason::GaveUp => None,
    }
}

/// The competition pushes for one update, in PES 2014's field lists.
///
/// PES 2013's renderer supplies the end kinds and the winner; the 2014
/// decoders read more: `time_limit` with the match start, `is_disqualified` and
/// `my_last_result` with the end, and `CMD_WATCH_COMPLG_END_PRE` when
/// qualifying ends. That "pre" is the qualifying round is INFERRED from
/// `CMD_GET_COMPLG_PRE_RESULTS`, the qualifying table. Updates that answer a
/// request are not pushes and render nothing here.
pub fn competition(update: &CompetitionUpdate) -> Vec<KvMessage> {
    let rendered = || pes2013_compe::render(update);
    match update {
        CompetitionUpdate::RoundStarting { .. } => rendered()
            .into_iter()
            .map(|mut m| {
                match m.command() {
                    Some(COMPE_MATCH_START) => {
                        m.set_text("is_match_start", yes_no(true));
                        m.set_num("time_limit", 0);
                    }
                    Some(COMPE_MATCH_START_TIME) => {
                        m.set_text("is_waiting_time", yes_no(false));
                        m.set_num("match_start_time", 0);
                    }
                    _ => {}
                }
                m
            })
            .collect(),
        CompetitionUpdate::MatchEnded { pk, draw, .. } => rendered()
            .into_iter()
            .map(|mut m| {
                m.set_text("is_pk", yes_no(*pk));
                m.set_text("is_draw", yes_no(*draw));
                m
            })
            .collect(),
        CompetitionUpdate::QualifyingEnded { .. } | CompetitionUpdate::Ended { .. } => {
            let mut out = Vec::new();
            if matches!(update, CompetitionUpdate::QualifyingEnded { .. }) {
                let mut pre = push(COMPE_END_PRE);
                pre.set_text("is_pre_end", yes_no(true));
                out.push(pre);
            }
            out.extend(rendered().into_iter().map(|mut m| {
                m.set_text("is_disqualified", yes_no(false));
                m.set_text("my_last_result", "");
                m
            }));
            out
        }
        _ => Vec::new(),
    }
}

/// Every PES 2014 server push this server sends, and the World message that
/// causes it. `tests/pes2014_pushes.rs` makes each happen and fails on one
/// that does not; the gap report names them from here. The first column is
/// READ (the client's own command name), the second says what triggers it.
pub const PUSHES: &[(&str, &str)] = &[
    (ABNORMAL, "a match ends abnormally (MatchResult)"),
    (COMPE_END, "a competition ends for a player (Competition)"),
    (
        COMPE_END_MATCH,
        "a competition tie is decided (Competition)",
    ),
    (COMPE_END_PRE, "competition qualifying ends (Competition)"),
    (
        COMPE_MATCH_START,
        "a competition tie is ready (Competition)",
    ),
    (
        COMPE_MATCH_START_TIME,
        "a competition tie is ready (Competition)",
    ),
    (
        "CMD_WATCH_DECIDE_GAMEENV",
        "the owner sets the match settings (RoomUpdated)",
    ),
    (
        "CMD_WATCH_ENTRY_GAME",
        "a player enters or leaves the match or the room (PeerAddresses)",
    ),
    (FORFEITED, "an opponent is lost mid-match (MatchResult)"),
    ("CMD_WATCH_GAMEADDPOINT", "a match is decided (MatchResult)"),
    (
        "CMD_WATCH_GAMERELAY_CHECK_RES",
        "the relay check is judged (MatchCheckVerdict)",
    ),
    ("CMD_WATCH_GIVEUP", "an opponent gives up (OpponentGaveUp)"),
    (INJURY, "a side is left without players (MatchResult)"),
    (
        "CMD_WATCH_NOTICE",
        "a room member sends a notice (NoticeReceived)",
    ),
    (OWN_GOAL, "a match is abandoned for own goals (MatchResult)"),
    (
        "CMD_WATCH_ROOMSTATE",
        "the room changes owner or phase (RoomUpdated)",
    ),
    (
        "CMD_WATCH_SYSTEM_NOTICE",
        "a system notice is sent (NoticeReceived)",
    ),
    ("CMD_WATCH_TEXTCHAT", "a chat line is posted (ChatPosted)"),
];

/// Pushes that are rendered and that nothing sends yet, with what is missing.
pub const UNTRIGGERED: &[(&str, &str)] = &[(
    SERVER_MATCH_END,
    "rendered by pes2014_pushes::server_match_end; the World does not end a running match by the clock",
)];

/// The `rating_compe` that makes the client's tier lookup (0xb91090) see
/// `min(rating, 1000)`, so the tier is 1 to 5: the lookup takes `rating -
/// rating_compe` when that is smaller than `rating` and `rating` otherwise,
/// and is only run for a `rating_compe` above 0.
fn compe_for(rating: i64) -> i64 {
    let rating = rating.max(0);
    if rating > 1000 {
        rating - 1000
    } else {
        rating.max(1)
    }
}

/// Fills in the `player_list` records of PES 2014's `CMD_WATCH_GAMEADDPOINT`
/// with what the rank flow copies out of them.
///
/// READ: the push's handler (vtable slot 0xa8a730, converting function in
/// 0xa8a730..0xa8b900) turns each record (0x1a8 bytes) into a 0x88-byte row of
/// the table behind 0xdd9b90 and sets the "loaded" flag read by 0xa3afe0. The
/// row keeps `pid`, the name from `pes_pname` (`name`), the rating before and
/// after (`oldrating`, `rating`), `rating_compe`, and the index of
/// `skill_level_old` in the six-entry skill table and of `side` in a
/// two-entry table. The rank flow (0xb91260) then takes the row whose `pid`
/// is the player's own id (0xa0d5d0) for the placement screen's name box
/// and tier, and the other row as the opponent. The 2013 form of the push
/// carries none of `pes_pname`, `side` and `skill_level_old`, so every
/// row had an empty name and the screen showed its placeholder (OBSERVED:
/// "NotImplement", 2026-10-24).
///
/// READ (0xb91260, per row; the row's `rating` is +0xc, `rating_compe` +0x1c,
/// the index of `skill_level_old` +0x48): the tier shown as the subtitle is
/// `skill_level_old`'s index (0 to 5) unless `rating_compe` is above 0 and
/// that index is not 0, in which case it is 0xb91090 of `rating -
/// rating_compe` (or of `rating` itself when `rating_compe` is not below it):
/// 1 up to 200, 2 up to 400, 3 up to 600, 4 up to 800, 5 up to 1000, else 6.
/// The tier's message (0x878550) exists for 0 to 5 and not for 6. OBSERVED
/// (2026-10-24): with `skill_level_old` `BEGINNER` and `rating_compe` 0 the
/// tier stayed at index 0 and the subtitle was the raw "%s".
///
/// CHOSEN: `skill_level_old` is the band of `oldrating`
/// ([`crate::pes2013_division::skill_level`], thresholds chosen) but never
/// below the second level, so the lookup runs; `rating_compe` is [`compe_for`]
/// of `rating`, which makes the lookup's input the rating itself up to 1000
/// and 1000 above it, a tier from 1 to 5 for any rating. `side` is `HOME` for
/// `home` and `AWAY` otherwise.
pub fn complete_game_add_point(
    push: &mut KvMessage,
    home: Option<i64>,
    name_of: impl Fn(i64) -> String,
) {
    let Some(players) = push.list("player_list") else {
        return;
    };
    let players: Vec<KvMessage> = players
        .iter()
        .map(|p| {
            let mut p = p.clone();
            let pid = p.num("pid").unwrap_or(0);
            let mut name = KvMessage::new();
            name.set_text("name", &name_of(pid));
            p.set_record("pes_pname", name);
            p.set_text("side", if Some(pid) == home { "HOME" } else { "AWAY" });
            let old = p
                .num("oldrating")
                .map_or(crate::pes2013_division::SKILL_LEVELS[1], |r| {
                    crate::pes2013_division::skill_level(r.max(0) as u32)
                });
            let old = if old == crate::pes2013_division::DEFAULT_SKILL_LEVEL {
                crate::pes2013_division::SKILL_LEVELS[1]
            } else {
                old
            };
            p.set_text("skill_level_old", old);
            p.set_num("rating_compe", compe_for(p.num("rating").unwrap_or(0)));
            p
        })
        .collect();
    push.set_list("player_list", players);
}

#[cfg(test)]
mod complete_tests {
    use super::*;

    #[test]
    fn rows_gain_the_name_the_side_and_the_old_level() {
        let mut push = KvMessage::new();
        let mut a = KvMessage::new();
        a.set_num("pid", 7);
        a.set_num("oldrating", 500);
        let mut b = KvMessage::new();
        b.set_num("pid", 9);
        push.set_list("player_list", vec![a, b]);
        complete_game_add_point(&mut push, Some(7), |pid| format!("p{pid}"));
        let rows = push.list("player_list").unwrap();
        assert_eq!(
            rows[0].record("pes_pname").unwrap().text("name"),
            Some("p7")
        );
        assert_eq!(rows[0].text("side"), Some("HOME"));
        assert_eq!(rows[1].text("side"), Some("AWAY"));
        assert_eq!(rows[0].text("skill_level_old"), Some("AMATEUR"));
        assert_eq!(rows[1].num("rating_compe"), Some(1));
    }

    /// The client's own tier lookup, 0xb91090, and the choice of inputs that
    /// 0xb91260 makes (READ), applied to what a completed row carries.
    fn tier_of(row: &KvMessage) -> u32 {
        let rating = row.num("rating").unwrap() as u32;
        let compe = row.num("rating_compe").unwrap() as u32;
        let index = crate::pes2013_division::SKILL_LEVELS
            .iter()
            .position(|l| Some(*l) == row.text("skill_level_old"))
            .unwrap() as u32;
        if compe == 0 || index == 0 {
            return index;
        }
        let diff = if rating > compe {
            rating - compe
        } else {
            rating
        };
        match diff {
            0..=200 => 1,
            201..=400 => 2,
            401..=600 => 3,
            601..=800 => 4,
            801..=1000 => 5,
            _ => 6,
        }
    }

    #[test]
    fn every_rating_gets_a_tier_the_client_has_a_message_for() {
        for rating in [0, 1, 200, 500, 501, 870, 1000, 1001, 1500, 3000] {
            let mut push = KvMessage::new();
            let mut a = KvMessage::new();
            a.set_num("pid", 7);
            a.set_num("oldrating", rating);
            a.set_num("rating", rating);
            push.set_list("player_list", vec![a]);
            complete_game_add_point(&mut push, Some(7), |_| String::new());
            let tier = tier_of(&push.list("player_list").unwrap()[0]);
            assert!((1..=5).contains(&tier), "rating {rating} gave tier {tier}");
        }
    }

    #[test]
    fn a_new_player_is_in_the_middle_tier() {
        let mut push = KvMessage::new();
        let mut a = KvMessage::new();
        a.set_num("pid", 7);
        a.set_num("oldrating", 500);
        a.set_num("rating", 500);
        push.set_list("player_list", vec![a]);
        complete_game_add_point(&mut push, Some(7), |_| String::new());
        assert_eq!(tier_of(&push.list("player_list").unwrap()[0]), 3);
    }

    #[test]
    fn a_push_without_players_is_left_alone() {
        let mut push = KvMessage::new();
        complete_game_add_point(&mut push, None, |_| String::new());
        assert!(push.list("player_list").is_none());
    }
}
