//! The team a member keeps in a community league, for PES 2011 and PES 2012.
//!
//! READ (2026-10-19) from `pes2011.exe` (builder `0x526e40`, reply parser
//! `0x528fe0`, element `0x54e370`) and from a dump of `pes2012.exe`
//! (`0x54f5c0`, `0x551830`, `0x5c93a0`):
//!
//! - `CMD_SET_COMMU_TEAM` sends `team_id`, `member_num` and `member`, each
//!   member a squad entry with the condition it carries between league
//!   matches: `gameplayer_id`, `uniform_number`, `goal`, `assist`, the yellow
//!   and red card counts (now and total), `injury_all`, `injury_one`, the
//!   `injury_data` records (`part`, `symptom`, `level`,
//!   `level_no_self_conscious`) and, in PES 2012, `tiredness`. It names no
//!   cell, so it is the asker's own, INFERRED.
//! - `CMD_GET_COMMU_TEAM` sends `cell_id` and reads `team_id`, `cell_id`,
//!   `member_num` and `member` with the same entries.
//!
//! CHOSEN: the member list is kept as sent, with the member whose team it
//! is (field `T<league>` of [`crate::pes2011_commu_league::KEY`]), and read
//! back for the cell that member holds; a cell nobody has set a team for
//! answers its team id and no members.

use pes_proto::KvMessage;

use crate::envelope::{self, ResultCode};
use crate::pes2011_commu_league::{self as league, Who};
use crate::player_settings::{Fields, PlayerSettings};

pub const SET: &str = "CMD_SET_COMMU_TEAM";
pub const GET: &str = "CMD_GET_COMMU_TEAM";

/// The commands served here.
pub const COMMANDS: &[&str] = &[SET, GET];

/// The most squad entries kept (the builder refuses more than 16). READ.
pub const MEMBERS_MAX: usize = 16;

fn encode(request: &KvMessage) -> String {
    let mut m = KvMessage::new();
    if let Some(team) = request.num("team_id") {
        m.set_num("team_id", team);
    }
    let members: Vec<KvMessage> = request
        .list("member")
        .unwrap_or_default()
        .iter()
        .take(MEMBERS_MAX)
        .cloned()
        .collect();
    m.set_list("member", members);
    m.to_payload()
}

/// The reply to one of [`COMMANDS`], or `None` for any other command.
pub fn answer(store: &PlayerSettings, who: &Who, request: &KvMessage) -> Option<KvMessage> {
    let command = request.command()?;
    let mut reply = envelope::reply_to(request, ResultCode::NoErr);
    match command {
        SET => {
            if league::joined_league(store, who.player).is_none() {
                reply.set_text(envelope::RESULT, "ERR_NOTREGISTERED");
            }
        }
        GET => {
            let cell = request
                .num("cell_id")
                .or_else(|| request.text("cell_id")?.trim().parse().ok())
                .unwrap_or(0);
            let kept = league::joined_league(store, who.player).and_then(|(l, _)| {
                let holder = league::entries(store, &l)
                    .into_iter()
                    .find(|e| e.cell == cell)?;
                let text = store.field(holder.pid, league::KEY, &format!("T{}", l.id))?;
                Some(KvMessage::parse_payload(&text))
            });
            let members = kept
                .as_ref()
                .and_then(|k| k.list("member"))
                .map(<[KvMessage]>::to_vec)
                .unwrap_or_default();
            reply.set_num(
                "team_id",
                kept.as_ref()
                    .and_then(|k| k.num("team_id"))
                    .unwrap_or_else(|| league::team_of(who.title, cell)),
            );
            reply.set_num("cell_id", cell);
            reply.set_num("member_num", members.len() as i64);
            reply.set_list("member", members);
        }
        _ => return None,
    }
    Some(reply)
}

/// Keep the team a `CMD_SET_COMMU_TEAM` sent.
pub fn apply(store: &PlayerSettings, who: &Who, request: &KvMessage) -> Option<Fields> {
    if request.command()? != SET {
        return None;
    }
    let (l, _) = league::joined_league(store, who.player)?;
    let mut fields = store.get(who.player, league::KEY).unwrap_or_default();
    let key = format!("T{}", l.id);
    let value = encode(request);
    match fields.iter_mut().find(|(k, _)| *k == key) {
        Some((_, v)) if *v == value => return None,
        Some((_, v)) => *v = value,
        None => fields.push((key, value)),
    }
    store
        .save(who.player, league::KEY, fields.clone())
        .then_some(fields)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_proto::Title;

    fn who(player: i64) -> Who {
        Who {
            title: Title::Pes2011,
            player,
            commu: Some(7),
            owner: Some(1),
            now: 10,
        }
    }

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, 1)
            .set_text(envelope::MSG, command);
        m
    }

    #[test]
    fn a_members_team_is_kept_for_its_cell() {
        let store = PlayerSettings::default();
        let mut create = request(league::CREATE);
        create.set_text("compe_name", "Cup");
        let w = who(1);
        league::apply(&store, &w, &create);
        let mut join = request(league::JOIN);
        join.set_num("compe_id", 7001);
        let mut entry = request(league::ENTRY_CELL);
        entry.set_num("cell_id", 4);
        league::apply(&store, &who(2), &join);
        league::apply(&store, &who(2), &entry);

        let mut set = request(SET);
        let mut member = KvMessage::new();
        member.set_num("gameplayer_id", 99).set_num("goal", 3);
        let mut injury = KvMessage::new();
        injury.set_num("part", 1).set_num("symptom", 2);
        member.set_list("injury_data", vec![injury]);
        set.set_num("team_id", 21)
            .set_num("member_num", 1)
            .set_list("member", vec![member]);
        assert_eq!(
            answer(&store, &who(2), &set).unwrap().text("result"),
            Some("NOERR")
        );
        assert!(apply(&store, &who(2), &set).is_some());

        let mut get = request(GET);
        get.set_num("cell_id", 4);
        let team = answer(&store, &who(3), &get).unwrap();
        // the asker joined nothing, so the cell is not found
        assert_eq!(team.num("member_num"), Some(0));
        league::apply(&store, &who(3), &join);
        let team = answer(&store, &who(3), &get).unwrap();
        assert_eq!(team.num("team_id"), Some(21));
        assert_eq!(team.num("member_num"), Some(1));
        let kept = &team.list("member").unwrap()[0];
        assert_eq!(kept.num("goal"), Some(3));
        assert_eq!(kept.list("injury_data").unwrap()[0].num("symptom"), Some(2));
    }

    #[test]
    fn a_team_set_outside_a_league_is_refused() {
        let store = PlayerSettings::default();
        assert_eq!(
            answer(&store, &who(2), &request(SET))
                .unwrap()
                .text("result"),
            Some("ERR_NOTREGISTERED")
        );
    }
}
