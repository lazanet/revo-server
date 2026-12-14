//! PES 2013's team-rank (widget) matching, and the "nice" votes and
//! evaluations players leave after a match.
//!
//! # Matching
//!
//! OBSERVED, from the client (`docs/pes2013-live-commands.md`, lobby section
//! 2, and `0x6a5770`, `0x6a48e0`, `0x6a38c0` read again for this module):
//!
//! - `CMD_START_WIDGET_MATCHING` (`0x6a5a60`) sends the room's `room_id`; its
//!   reply is read for `result` alone, and a refusal makes the client cancel.
//! - `CMD_CANCEL_WIDGET_MATCHING` sends `pid` and `room_id`; `result` alone.
//!   The client retries it while the result is neither `NOERR` nor
//!   `ERR_MATCHPHASE`.
//! - `CMD_WATCH_WIDGET_MATCHING_RES` is a watch the client registers
//!   (`0x6a5b00`), with a 300 s limit of its own, and is pushed by the server.
//!   `0x6a5770` compares `result` with `ERR_MATCHING_TIMEOUT` and
//!   `matching_state` with `SEARCHING`, `FOUND`, `CANCEL` and `TIMEOUT`; on
//!   `SEARCHING` and `FOUND` it reads the users (`0x6a48e0`):
//!   `user_list_num` (int32) and `teamrank_user_list=[...]`, each element
//!   through the table codec at `0x6a38c0`, every field required: `pid`
//!   (u32), `name`, `is_owner` (enum table 100, `NO`/`YES`), `side` (table
//!   0x22, `HOME`/`AWAY`), `is_leader` (`NO`/`YES`), `nickname_id` (u32),
//!   `host_addr`, `reflexive_addr`, `relayed_addr` (each re-read by `0x54f700`
//!   as `{address_family, sa_data}`) and `ntl_nat_type` (u32). After `FOUND`
//!   the player marked `is_owner` hosts and sets the match up as a room's
//!   owner does.
//!
//! The pairing is the World's (`pes_world::world::teamrank`), which also says
//! what is inferred about it. CHOSEN here: `nickname_id` 0, as in the quick
//! match notice.
//!
//! # Nice votes and evaluations
//!
//! OBSERVED (`0x6460f0`, events 16 to 18): `CMD_SEND_NICE` sends the `pid` a
//! player votes for, `CMD_SEND_NICE_TEAMRANK` sends `to_pid` and the voter's
//! own `pid`, and `CMD_SET_TEAMRANK_EVALUATION` sends the player's own `pid`
//! and `evaluation`, a float times 100. Each reply is read for `result` only
//! and anything but `NOERR` ends the match scene, so each is answered here and
//! kept as a side effect. A team-rank vote is what `team_match_nice_num`
//! counts in the community member list (`0x59a960`, INFERRED from the name).
//! Each voter's votes are one record of theirs ([`NICES_KEY`]), and a
//! player's evaluations another ([`EVALUATION_KEY`]), kept as a player's own
//! records are (`crate::player_settings`).

use pes_proto::KvMessage;
use pes_runtime::parked::{Correlation, Parked, UNCORRELATED};
use pes_world::command::{Message, Reject, TeamMatchUpdate, TeamMatchUser};
use pes_world::ids::wire_pid;
use pes_world::model::Side;
use pes_world::{Command, ConnId};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::player_settings::{self, PlayerSettings};
use crate::service::{ContextHandler, Fidelity};

pub const START: &str = "CMD_START_WIDGET_MATCHING";
pub const CANCEL: &str = "CMD_CANCEL_WIDGET_MATCHING";
pub const WATCH: &str = "CMD_WATCH_WIDGET_MATCHING_RES";
pub const SEND_NICE: &str = "CMD_SEND_NICE";
pub const SEND_NICE_TEAMRANK: &str = "CMD_SEND_NICE_TEAMRANK";
pub const SET_EVALUATION: &str = "CMD_SET_TEAMRANK_EVALUATION";

pub const COMMANDS: &[&str] = &[START, CANCEL, SEND_NICE, SEND_NICE_TEAMRANK, SET_EVALUATION];

/// The `SaveProfileData` keys. **Chosen**; see `crate::player_settings`.
pub const NICES_KEY: &str = "pes2013.nices";
pub const EVALUATION_KEY: &str = "pes2013.teamrank.evaluation";

/// Players one voter's record counts votes for. CHOSEN, to bound the record.
pub const VOTED_MAX: usize = 500;

/// The largest evaluation kept. CHOSEN: the client sends a float times 100
/// and names `ERR_INVALIDARG` for this command, so something is out of range;
/// what the float's own range is was not read.
pub const EVALUATION_MAX: i64 = 100_000;

#[derive(Debug, Clone, Default)]
pub struct Pes2013TeamRank {
    enabled: bool,
    store: PlayerSettings,
}

impl Pes2013TeamRank {
    /// For PES 2013 behind a World, keeping votes in `store`.
    pub fn enabled(store: PlayerSettings) -> Self {
        Self {
            enabled: true,
            store,
        }
    }

    pub fn disabled() -> Self {
        Self::default()
    }
}

/// Team-rank votes `pid` has received, across every voter.
pub fn team_nices(store: &PlayerSettings, pid: i64) -> i64 {
    let field = format!("team.{pid}");
    store
        .records(NICES_KEY)
        .iter()
        .flat_map(|(_, f)| {
            f.iter()
                .filter(|(k, _)| *k == field)
                .filter_map(|(_, v)| v.parse::<i64>().ok())
        })
        .sum()
}

/// A player's average evaluation, times 100 as the client sends it, if it
/// has any.
pub fn evaluation_average(store: &PlayerSettings, pid: i64) -> Option<i64> {
    let sum: i64 = store.field(pid, EVALUATION_KEY, "sum")?.parse().ok()?;
    let count: i64 = store.field(pid, EVALUATION_KEY, "count")?.parse().ok()?;
    (count > 0).then(|| sum / count)
}

/// An NTL address as the client re-reads it (`0x54f700`): a family and the
/// address text as the player reported it.
pub(crate) fn address(sa_data: &str) -> KvMessage {
    let mut a = KvMessage::new();
    a.set_num("address_family", 1);
    a.set_text("sa_data", sa_data);
    a
}

fn yes(b: bool) -> &'static str {
    if b {
        "YES"
    } else {
        "NO"
    }
}

fn user(u: &TeamMatchUser) -> KvMessage {
    let ntl = u.addresses.ntl.clone().unwrap_or_default();
    let mut e = KvMessage::new();
    e.set_num("pid", i64::from(u.profile.id.0 as u32));
    e.set_text("name", u.profile.name.as_str());
    e.set_text("is_owner", yes(u.owner));
    e.set_text("side", if u.side == Side::Home { "HOME" } else { "AWAY" });
    e.set_text("is_leader", yes(u.leader));
    e.set_num("nickname_id", 0);
    e.set_record("host_addr", address(&ntl.host));
    e.set_record("reflexive_addr", address(&ntl.reflexive));
    e.set_record("relayed_addr", address(&ntl.relayed));
    e.set_num("ntl_nat_type", ntl.nat_type);
    e
}

/// `CMD_WATCH_WIDGET_MATCHING_RES` for a pairing.
pub fn found(users: &[TeamMatchUser]) -> KvMessage {
    let mut m = crate::watches::push(WATCH);
    m.set_text("matching_state", "FOUND");
    m.set_num("user_list_num", users.len() as i64);
    m.set_list("teamrank_user_list", users.iter().map(user).collect());
    m
}

fn named(command: &str, result: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command);
    m.set_text(envelope::RESULT, result);
    m
}

/// The client's name for a refused start, from its table for the command
/// (`ERR_NOTROOMOWNER`, `ERR_INVALIDARG`, ...). The mapping is CHOSEN.
fn refusal(reason: Reject) -> &'static str {
    match reason {
        Reject::NotRoomOwner => "ERR_NOTROOMOWNER",
        _ => "ERR_INVALIDARG",
    }
}

impl ContextHandler for Pes2013TeamRank {
    fn context(&self) -> Context {
        Context::Lobby
    }

    fn commands(&self) -> &'static [&'static str] {
        if self.enabled {
            COMMANDS
        } else {
            &[]
        }
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        self.commands().contains(&command).then_some(Fidelity::Full)
    }

    fn routes_to_world(&self) -> bool {
        self.enabled
    }

    /// The votes and the evaluation, which the match scene needs answered at
    /// once.
    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        if !self.enabled
            || !matches!(
                request.command()?,
                SEND_NICE | SEND_NICE_TEAMRANK | SET_EVALUATION
            )
        {
            return None;
        }
        Some(envelope::reply_to(request, ResultCode::NoErr))
    }

    fn world_command(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if !self.enabled {
            return None;
        }
        match request.command()? {
            START => Some(Command::StartTeamMatch { conn }),
            CANCEL => Some(Command::CancelTeamMatch { conn }),
            _ => None,
        }
    }

    /// Keep a vote in the voter's record, or an evaluation in the player's.
    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if !self.enabled {
            return None;
        }
        let command = request.command()?;
        if !matches!(command, SEND_NICE | SEND_NICE_TEAMRANK | SET_EVALUATION) {
            return None;
        }
        let me = crate::bridge::selected_profile(conn).map(|p| wire_pid(p.0))?;
        let (key, fields) = if command == SET_EVALUATION {
            let evaluation = request
                .num("evaluation")
                .filter(|e| (0..=EVALUATION_MAX).contains(e))?;
            let held = |k: &str| {
                self.store
                    .field(me, EVALUATION_KEY, k)
                    .and_then(|v| v.parse::<i64>().ok())
                    .unwrap_or(0)
            };
            let fields = player_settings::fields(&[
                ("sum", (held("sum") + evaluation).to_string()),
                ("count", (held("count") + 1).to_string()),
            ]);
            (EVALUATION_KEY, fields)
        } else {
            let (target, kind) = match command {
                SEND_NICE_TEAMRANK => (request.num("to_pid")?, "team"),
                _ => (request.num("pid")?, "match"),
            };
            if target == me {
                return None;
            }
            let mut fields = self.store.get(me, NICES_KEY).unwrap_or_default();
            let name = format!("{kind}.{target}");
            match fields.iter().position(|(k, _)| *k == name) {
                Some(i) => fields[i].1 = (fields[i].1.parse::<i64>().unwrap_or(0) + 1).to_string(),
                None if fields.len() < VOTED_MAX => fields.push((name, "1".into())),
                None => return None,
            }
            (NICES_KEY, fields)
        };
        self.store
            .save(me, key, fields.clone())
            .then(|| Command::SaveProfileData {
                conn,
                key: key.to_string(),
                fields,
            })
    }

    fn render_world(&self, message: &Message) -> Vec<KvMessage> {
        if !self.enabled {
            return Vec::new();
        }
        match message {
            Message::TeamMatch(TeamMatchUpdate::Searching { .. }) => vec![named(START, "NOERR")],
            Message::TeamMatch(TeamMatchUpdate::Cancelled) => vec![named(CANCEL, "NOERR")],
            Message::TeamMatch(TeamMatchUpdate::Found { users, .. }) => vec![found(users)],
            Message::TeamMatch(TeamMatchUpdate::Refused(reason)) => {
                vec![named(START, refusal(*reason))]
            }
            _ => Vec::new(),
        }
    }

    fn correlation(&self, parked: &Parked, message: &Message) -> Correlation {
        let command = match message {
            Message::TeamMatch(TeamMatchUpdate::Searching { .. })
            | Message::TeamMatch(TeamMatchUpdate::Refused(_)) => START,
            Message::TeamMatch(TeamMatchUpdate::Cancelled) => CANCEL,
            _ => return UNCORRELATED,
        };
        if !self.enabled {
            return UNCORRELATED;
        }
        parked.get(command).unwrap_or(UNCORRELATED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_is_one_the_client_sends() {
        let names = include_str!("../../../corpus/pes2013/reference/command-names.txt");
        for command in COMMANDS.iter().chain([&WATCH]) {
            assert!(names.lines().any(|l| l.trim() == *command), "{command}");
        }
    }
}
