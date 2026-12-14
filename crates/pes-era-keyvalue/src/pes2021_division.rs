//! PES 2017's and PES 2021's Online Divisions: a player's division, the season
//! under way, and their points and place in it.
//!
//! `CMD_GET_DIVISION_INFO` and `CMD_GET_DIVISION_POINT_INFO` reach the World
//! and are answered from what it keeps (`pes_world::standings`): the division
//! a player's seasons have put them in, the matches of the season under way,
//! and the thresholds of the deployment's season rule. Nothing is answered
//! from configuration directly. The division ranking is an HTTP read and is
//! not served here.
//!
//! # Where the shapes come from
//!
//! PES 2021, OBSERVED from code: `CmdGetDivisionInfoResult`'s decoder
//! (`0x141d32570`) and the reply handler of `CommandObjectCmdGetDivisionInfo`
//! (vtable `0x142858e00`, slot 9, `0x1410eee10`); `CmdGetDivisionPointInfoResult`'s
//! decoder (`0x141d34ee0`) and its handler (vtable `0x1428590b0`, slot 9,
//! `0x1410ef4a0`). Nesting is
//! the generated decoders' usual one: a record is a map serialised into a
//! `bin` and a list is an array of such maps (see
//! `watch-gameaddpoint-decoder.txt`).
//!
//! - Info: `pname` (the usual name record), then `division_info`, a record:
//!   `division` (text), `demotion_point`, `promotion_point`,
//!   `doublerank_promotion_point`, `other_match_num` (unsigned numbers),
//!   `match_record` (a record: `win_count`, `draw_count`, `lose_count`,
//!   `win_s_max`, `rating`) and `match_history_list` (a list of records:
//!   `division_point`, `enemy_team_id`, `home_score`, `away_score` numbers,
//!   `enemy_side`, `enemy_name`, `is_finished_match`, `win_lose`,
//!   `enemy_cpu_level` text). The handler compares `division` against the
//!   13-entry table at `0x143801b50` (`NONE`, `D12` .. `D1`), copies the four
//!   thresholds and the five `match_record` numbers, and converts each history
//!   entry's first four numbers and `enemy_side` (against `HOME`, `AWAY`). It
//!   reads none of `enemy_name`, `is_finished_match`, `win_lose` and
//!   `enemy_cpu_level`.
//! - Points: `server_num` (a number) and `division_list`, a list of records:
//!   `division_type` (text, the same division table), `point`, `rank`
//!   (numbers). The handler keeps `point` and `rank` per division.
//!
//! PES 2017, OBSERVED from its decoders (`0x3fcdbdc` onward for the info,
//! `0x3fcf96e` for the points): the same keys with the same nesting (myClub's
//! own `CMD_GET_MYCLUB_DIVISION_INFO` differs: there `division_info` is a
//! list, `crate::pes2021_myclub`), except
//! that the player is named by a plain `name`, `xuid`, `xuid_one` and an
//! `npid` record where PES 2021 has `pname`. That its division spellings are
//! PES 2021's is INFERRED: the twelve literals `D12` .. `D1` sit together in
//! its string pool in table order, and no reader of them was traced.
//!
//! # What each field is given
//!
//! INFERRED from the names, since no reply has been seen on a wire:
//! `demotion_point`, `promotion_point` and `doublerank_promotion_point` are the
//! season's thresholds, `other_match_num` the matches left in it, and each
//! history entry one match of it, `division_point` the points it earned and
//! `enemy_side` the opponent's side. CHOSEN: `match_record` counts every match
//! the player has finished, not only this season's; `point` and `rank` in the
//! points reply describe the division the player is in now, and it is the one
//! entry. `win_lose` and `enemy_cpu_level` are left out, because their tables
//! were not read and nothing reads them; `server_num` is left out because
//! nothing says what it counts. An absent key keeps the client's default.
//!
//! **Seam**: `is_season_end` in the info request is not acted on. Which season
//! a client asking with `YES` wants to see (the one just finished, for a
//! season-end screen, or the new one) is not established, so both are
//! answered with the standing as it is now, and a season that just ended
//! shows the division it ended in with no matches yet.

use pes_proto::{KvMessage, Title};
use pes_runtime::parked::{Correlation, Parked, UNCORRELATED};
use pes_world::command::Message;
use pes_world::ids::ProfileId;
use pes_world::model::Side;
use pes_world::standings::{DivisionReport, DivisionView, SeasonMatch};
use pes_world::{Command, ConnId};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::service::{ContextHandler, Fidelity};

pub const GET_DIVISION_INFO: &str = "CMD_GET_DIVISION_INFO";
pub const GET_DIVISION_POINT_INFO: &str = "CMD_GET_DIVISION_POINT_INFO";

const COMMANDS: &[&str] = &[GET_DIVISION_INFO, GET_DIVISION_POINT_INFO];

/// A division as both clients spell it: `D1` the top, `D12` the bottom, and
/// `NONE` for a number outside the table (never sent for a placed player).
pub fn division_name(division: u8) -> String {
    if (1..=pes_world::standings::MAX_DIVISIONS).contains(&division) {
        format!("D{division}")
    } else {
        "NONE".to_string()
    }
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Home => "HOME",
        Side::Away => "AWAY",
    }
}

/// The Online Divisions reads, for PES 2017 and PES 2021.
#[derive(Debug, Clone)]
pub struct Pes2021Divisions {
    title: Title,
}

impl Pes2021Divisions {
    pub fn for_title(title: Title) -> Self {
        Self { title }
    }

    fn table(&self) -> &'static [&'static str] {
        match self.title {
            Title::Pes2021 | Title::Pes2020 | Title::Pes2017 | Title::Pes2018 | Title::Pes2019 => {
                COMMANDS
            }
            _ => &[],
        }
    }

    /// The player, in each title's own shape: a `pname` record in PES 2021, a
    /// plain `name` in PES 2017.
    fn name_player(&self, reply: &mut KvMessage, name: &str) {
        if self.title.is_2017_dialect() {
            reply.set_text("name", name);
        } else {
            reply.set_record("pname", crate::pairing::player_name(name));
        }
    }

    fn info(&self, report: &DivisionReport) -> KvMessage {
        let mut reply = named(GET_DIVISION_INFO);
        self.name_player(&mut reply, &report.name);
        let rules = &report.rules;
        let s = &report.stats;
        let mut record = KvMessage::new();
        record
            .set_num("win_count", i64::from(s.won))
            .set_num("draw_count", i64::from(s.drawn))
            .set_num("lose_count", i64::from(s.lost))
            .set_num("win_s_max", i64::from(s.best_win_streak))
            .set_num("rating", i64::from(s.current_rating()));
        let mut info = KvMessage::new();
        info.set_text("division", &division_name(report.standing.division))
            .set_num("demotion_point", i64::from(rules.relegation_points))
            .set_num("promotion_point", i64::from(rules.promotion_points))
            .set_num(
                "doublerank_promotion_point",
                i64::from(rules.double_promotion_points),
            )
            .set_num(
                "other_match_num",
                i64::from(rules.matches_left(&report.standing)),
            )
            .set_record("match_record", record);
        if !report.season.is_empty() {
            info.set_list(
                "match_history_list",
                report.season.iter().map(history_entry).collect(),
            );
        }
        reply.set_record("division_info", info);
        reply
    }

    fn points(&self, report: &DivisionReport) -> KvMessage {
        let mut reply = named(GET_DIVISION_POINT_INFO);
        let mut entry = KvMessage::new();
        entry
            .set_text("division_type", &division_name(report.standing.division))
            .set_num("point", i64::from(report.standing.season_points))
            .set_num("rank", i64::from(report.rank));
        reply.set_list("division_list", vec![entry]);
        reply
    }
}

fn history_entry(m: &SeasonMatch) -> KvMessage {
    let mut e = KvMessage::new();
    e.set_num("division_point", i64::from(m.points))
        .set_num("enemy_team_id", m.opponent_team.map_or(0, i64::from))
        .set_num("home_score", i64::from(m.home_score))
        .set_num("away_score", i64::from(m.away_score))
        .set_text("enemy_side", side_name(m.side.other()))
        .set_text("enemy_name", &m.opponent_name);
    e
}

/// A reply naming its command, before the service stamps `rqid`.
fn named(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command);
    m.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    m
}

fn answers(message: &Message) -> Option<&'static str> {
    match message {
        Message::Division(r) => Some(match r.view {
            DivisionView::Info => GET_DIVISION_INFO,
            DivisionView::Points => GET_DIVISION_POINT_INFO,
        }),
        _ => None,
    }
}

impl ContextHandler for Pes2021Divisions {
    fn context(&self) -> Context {
        Context::Menu
    }

    /// Serves nothing on its own; the handlers behind it name the contexts.
    fn serves(&self, _context: Context) -> bool {
        false
    }

    fn commands(&self) -> &'static [&'static str] {
        self.table()
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        // What each field holds is inferred and two are left out; see the
        // module doc.
        self.table().contains(&command).then_some(Fidelity::Partial)
    }

    fn routes_to_world(&self) -> bool {
        !self.table().is_empty()
    }

    fn answer(&self, _request: &KvMessage) -> Option<KvMessage> {
        None
    }

    /// `pid` names the player, as both requests carry it; none, or zero, is
    /// the requester's own.
    fn world_command(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        let command = request.command()?;
        if !self.table().contains(&command) {
            return None;
        }
        let view = if command == GET_DIVISION_INFO {
            DivisionView::Info
        } else {
            DivisionView::Points
        };
        let profile = ProfileId(request.num("pid").unwrap_or(0) as i32);
        Some(Command::GetDivision {
            conn,
            profile,
            view,
        })
    }

    fn render_world(&self, message: &Message) -> Vec<KvMessage> {
        match message {
            Message::Division(r) if !self.table().is_empty() => vec![match r.view {
                DivisionView::Info => self.info(r),
                DivisionView::Points => self.points(r),
            }],
            _ => Vec::new(),
        }
    }

    /// The recipient's own outstanding request of that name. See
    /// `pes_runtime::parked`.
    fn correlation(&self, parked: &Parked, message: &Message) -> Correlation {
        answers(message)
            .and_then(|c| parked.get(c))
            .unwrap_or(UNCORRELATED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_world::records::PlayerStats;
    use pes_world::standings::{DivisionRules, DivisionStanding, Finish};

    fn report(view: DivisionView) -> DivisionReport {
        DivisionReport {
            view,
            profile: ProfileId(7),
            name: "seven".into(),
            standing: DivisionStanding {
                division: 9,
                season: 2,
                season_played: 1,
                season_points: 3,
                last_change: 1,
            },
            rules: DivisionRules::default(),
            stats: PlayerStats {
                played: 21,
                won: 12,
                drawn: 4,
                lost: 5,
                best_win_streak: 6,
                rating: 611,
                ..Default::default()
            },
            season: vec![SeasonMatch {
                points: 3,
                side: Side::Away,
                opponent_name: "rival".into(),
                opponent_team: Some(174),
                home_score: 0,
                away_score: 2,
                finish: Finish::Win,
            }],
            rank: 4,
        }
    }

    fn request(command: &str, pid: Option<i64>) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, command)
            .set_num(envelope::RQID, 3);
        if let Some(pid) = pid {
            m.set_num("pid", pid);
        }
        m
    }

    #[test]
    fn both_reads_reach_the_world_for_the_player_they_name() {
        let h = Pes2021Divisions::for_title(Title::Pes2021);
        assert_eq!(
            h.world_command(ConnId(1), &request(GET_DIVISION_INFO, Some(41))),
            Some(Command::GetDivision {
                conn: ConnId(1),
                profile: ProfileId(41),
                view: DivisionView::Info
            })
        );
        assert_eq!(
            h.world_command(ConnId(1), &request(GET_DIVISION_POINT_INFO, None)),
            Some(Command::GetDivision {
                conn: ConnId(1),
                profile: ProfileId(0),
                view: DivisionView::Points
            })
        );
        assert!(Pes2021Divisions::for_title(Title::Pes2013)
            .world_command(ConnId(1), &request(GET_DIVISION_INFO, None))
            .is_none());
    }

    #[test]
    fn the_info_nests_as_the_decoder_reads_it() {
        let reply = Pes2021Divisions::for_title(Title::Pes2021).info(&report(DivisionView::Info));
        assert_eq!(reply.text("result"), Some("NOERR"));
        assert_eq!(
            reply.record("pname").and_then(|p| p.text("name")),
            Some("seven")
        );
        let info = reply.record("division_info").expect("division_info");
        assert_eq!(info.text("division"), Some("D9"));
        let rules = DivisionRules::default();
        assert_eq!(
            info.num("promotion_point"),
            Some(i64::from(rules.promotion_points))
        );
        assert_eq!(
            info.num("doublerank_promotion_point"),
            Some(i64::from(rules.double_promotion_points))
        );
        assert_eq!(
            info.num("demotion_point"),
            Some(i64::from(rules.relegation_points))
        );
        assert_eq!(
            info.num("other_match_num"),
            Some(i64::from(rules.season_matches - 1))
        );
        let record = info.record("match_record").expect("match_record");
        assert_eq!(
            (
                record.num("win_count"),
                record.num("draw_count"),
                record.num("lose_count"),
                record.num("win_s_max"),
                record.num("rating")
            ),
            (Some(12), Some(4), Some(5), Some(6), Some(611))
        );
        let history = info.list("match_history_list").expect("match_history_list");
        assert_eq!(history.len(), 1);
        assert_eq!(
            (
                history[0].num("division_point"),
                history[0].num("enemy_team_id"),
                history[0].num("away_score")
            ),
            (Some(3), Some(174), Some(2))
        );
        assert_eq!(
            history[0].text("enemy_side"),
            Some("HOME"),
            "the opponent's side, not the player's"
        );
        assert!(history[0].get("win_lose").is_none());
    }

    #[test]
    fn pes2017_names_the_player_plainly() {
        let reply = Pes2021Divisions::for_title(Title::Pes2017).info(&report(DivisionView::Info));
        assert_eq!(reply.text("name"), Some("seven"));
        assert!(reply.record("pname").is_none());
        assert_eq!(
            reply
                .record("division_info")
                .and_then(|i| i.text("division")),
            Some("D9")
        );
    }

    #[test]
    fn the_points_are_the_current_division_s() {
        let h = Pes2021Divisions::for_title(Title::Pes2021);
        let reply = h.render_world(&Message::Division(Box::new(report(DivisionView::Points))));
        assert_eq!(reply[0].command(), Some(GET_DIVISION_POINT_INFO));
        let list = reply[0].list("division_list").expect("division_list");
        assert_eq!(
            (
                list[0].text("division_type"),
                list[0].num("point"),
                list[0].num("rank")
            ),
            (Some("D9"), Some(3), Some(4))
        );
        let mut parked = Parked::new();
        parked.park(GET_DIVISION_POINT_INFO, 12);
        assert_eq!(
            h.correlation(
                &parked,
                &Message::Division(Box::new(report(DivisionView::Points)))
            ),
            12
        );
    }

    #[test]
    fn every_division_has_a_name_the_clients_know() {
        assert_eq!(division_name(1), "D1");
        assert_eq!(division_name(12), "D12");
        assert_eq!(division_name(0), "NONE");
        assert_eq!(division_name(13), "NONE");
    }
}
