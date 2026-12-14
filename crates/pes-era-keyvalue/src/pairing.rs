//! The message that introduces two paired players to each other.
//!
//! A client that has sent `CMD_START_MATCHING` gets a bare `result` back and
//! then waits. What ends the wait is not a reply at all: the server pushes
//! `CMD_WATCH_MATCHING`. The generation before does the same thing - PES 2013
//! carries `CMD_WATCH_MATCHING_CONDITION` and `CMD_WATCH_ENTRY_GAME` in the
//! same family of server-initiated commands - which is why no amount of
//! studying what `CMD_START_MATCHING` answers was going to produce it.
//!
//! # Where the shape comes from
//!
//! **Read from the client's own decoder**, `CmdWatchMatchingResult::decode` at
//! `0x141d8b1c0` in `PES2021.exe`: every key, its type, which records nest
//! where, and every enumeration's values from the tables the client compares
//! against. See `docs/pes2021-matching-sequence.md`. Not yet seen on a wire;
//! a client accepting it is what would make it observed.

use pes_proto::KvMessage;
use pes_world::standings::ResultLine;

use crate::matchmaking::{Pairing, Ticket};

/// The command a paired client is waiting for.
pub const WATCH_MATCHING: &str = "CMD_WATCH_MATCHING";

/// PES 2013's equivalent, which carries the same introduction under its own
/// name and its own field spellings.
pub const MATCHING_CONDITION: &str = "CMD_WATCH_MATCHING_CONDITION";

/// PES 2013 enters a quick match through this rather than `CMD_START_MATCHING`.
pub const START_QUICKMATCH_NTL: &str = "CMD_START_QUICKMATCH_NTL";

/// And leaves it through this.
pub const CANCEL_QUICKMATCH_NTL: &str = "CMD_CANCEL_STARTQUICKMATCH_NTL";

/// Field carrying how many members the list holds.
const PLAYER_NUM: &str = "player_num";
/// The per-player list.
const MEMBER: &str = "member";

/// One player in a PES 2021 pairing.
///
/// What the server knows about a player at the moment of pairing, the
/// addresses included: `CMD_SEND_IPANDPORT_NTL` carries `host_addr`,
/// `reflexive_addr` and `relayed_addr` from login on (observed, once its
/// records were read; each is a MessagePack map serialized into a `str`). The
/// peer connection is built from the opponent's copy of these (`R+0x60` in
/// `docs/pes2021-matching-sequence.md`), so a pairing without them pairs two
/// clients that cannot reach each other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchMember {
    pub pid: i64,
    pub name: String,
    pub nat_type: i64,
    pub addresses: Option<pes_world::model::NtlAddresses>,
}

/// `{address_family, sa_data}`, a `sockaddr` written out field by field, with
/// `sa_data` exactly as the player reported it (base64 in this generation).
/// The family is 1 for an address and 0 for none, as the client itself writes
/// an unused `relayed_addr` (observed: family 0, fourteen zero bytes).
pub(crate) fn address(sa_data: &str) -> KvMessage {
    let unset = sa_data.trim_end_matches('=').bytes().all(|b| b == b'A');
    let mut record = KvMessage::new();
    record.set_num("address_family", if unset { 0 } else { 1 });
    record.set_text("sa_data", sa_data);
    record
}

/// Every `pname` record in `message`, at any depth, as the player's name
/// text.
///
/// PES 2018 reads a player's `pname` as text, as PES 2017 does, where PES
/// 2021 reads a record holding the name and the platform ids. INFERRED from
/// PES 2018's command schema: in PES 2021's decoders the fields `name`,
/// `xuid_one`, `psn_user_id` ... `is_deleted` follow `pname` because they are
/// inside it, and in PES 2018's they come before it or are absent, with no
/// `name` after (`CMD_WATCH_MATCHING`, `CMD_GET_FOLLOW_LIST`,
/// `CMD_GET_CLAN_MEMBER_MODE`), and its guest lists carry `name` directly
/// (`CMD_SET_COOP_ROOM_GUEST`). Not read from the client's decoder types.
pub fn plain_names(message: &mut KvMessage) {
    use pes_proto::kv::KvValue;
    let keys: Vec<String> = message.iter().map(|(k, _)| k.to_string()).collect();
    for key in keys {
        match message.get(&key).cloned() {
            Some(KvValue::Record(record)) if key == "pname" => {
                let name = record.text("name").unwrap_or("").to_string();
                message.set_text(&key, &name);
            }
            Some(KvValue::Record(mut record)) => {
                plain_names(&mut record);
                message.set_record(&key, record);
            }
            Some(KvValue::List(mut records)) => {
                records.iter_mut().for_each(plain_names);
                message.set_list(&key, records);
            }
            _ => {}
        }
    }
}

/// The name record: `name`, `xuid_one`, a `psn_user_id` record and
/// `is_deleted`, in the decoder's order (`0x141d8b1c0`).
pub(crate) fn player_name(name: &str) -> KvMessage {
    let mut platform = KvMessage::new();
    platform.set_num("account_id", 0);
    platform.set_text("online_id", name);
    platform.set_text("is_valid_cache", NO);
    let mut record = KvMessage::new();
    record.set_text("name", name);
    record.set_text("xuid_one", "");
    record.set_record("psn_user_id", platform);
    record.set_text("is_deleted", NO);
    record
}

/// The client's yes/no values: a table of `NO`, `YES`, and every test it makes
/// is `== "YES"` (observed, getter `0x141b9fbd0`).
const YES: &str = "YES";
const NO: &str = "NO";

/// One `member[]` record, every field in the type the client's decoder reads it
/// as (`watch-matching-decoder.txt`).
/// Enumerations take their NONE value where the server has nothing to say:
/// `TEAM_POWER_NONE`, `NONE` for `division` (whose table is `NONE`, `D12`..`D1`)
/// and `SKILL_RANK_NONE`. `game_result_wdl` is left out here: it is a list,
/// the client reads only the entries present, and [`with_form`] adds it where
/// a player has results to show.
pub(crate) fn member(player: &MatchMember, order: i64, is_owner: bool, side: &str) -> KvMessage {
    let mut guest = KvMessage::new();
    guest.set_record("pname", player_name(""));
    guest.set_text("is_platform_guest", NO);
    let mut hometown = KvMessage::new();
    hometown.set_num("nation_id", 0);
    hometown.set_text("label", "");
    hometown.set_text("name", "");

    let mut record = KvMessage::new();
    record.set_num("matching_order", order);
    record.set_text("is_owner", if is_owner { YES } else { NO });
    record.set_num("pid", player.pid);
    record.set_record("pname", player_name(&player.name));
    let ntl = player.addresses.clone().unwrap_or_default();
    record.set_record("host_addr", address(&ntl.host));
    record.set_record("reflexive_addr", address(&ntl.reflexive));
    record.set_record("relayed_addr", address(&ntl.relayed));
    record.set_num("ntl_nat_type", player.nat_type);
    record.set_text("has_guestplayer", NO);
    record.set_num("rating", 0);
    record.set_text("manner", "0");
    record.set_text("team_power_lv", "TEAM_POWER_NONE");
    record.set_text("division", "NONE");
    record.set_record("guest_info", guest);
    record.set_text("side", side);
    record.set_num("retry_num", 0);
    record.set_num("base_team_id", 0);
    record.set_text("team_name", "");
    record.set_record("hometown_info", hometown);
    record.set_text("is_pes_league_mode", NO);
    record.set_text("skill_rank", "SKILL_RANK_NONE");
    record.set_text("is_entry_weekly_myclub", NO);
    record.set_num("weekly_point", 0);
    // `join_compe_rating` is left out. The decoder table stores it as a 32-bit
    // number (at `rbp+0xabc`), but the command schema's extractor reads it as a
    // nested record, likely misled by the member record being finished right
    // after it. Absent keeps the client's default; a wrong type faults it.
    record
}

/// `CMD_WATCH_MATCHING` introducing `home` and `away`.
///
/// `home` owns the session and is listed first. The list is the same for both
/// recipients: exactly one member is the owner, whoever receives it (read from
/// the client's handler, `0x141105840`). `matching_state` is `FINISH`, the only
/// value that takes the client off "Searching for an opponent": it sets the
/// matching status the client's wait (`0x141120d10`) proceeds on, and loads
/// `member[]`. `FOUND` only records a ping and leaves the client waiting
/// (observed on a retail client, and read from the handler).
pub fn watch_matching(home: &MatchMember, away: &MatchMember) -> KvMessage {
    let mut message = KvMessage::new();
    message.set_text(crate::envelope::MSG, WATCH_MATCHING);
    message.set_num(crate::envelope::RQID, 0);
    message.set_text(
        crate::envelope::RESULT,
        crate::envelope::ResultCode::NoErr.as_str(),
    );
    message.set_num(PLAYER_NUM, 2);
    message.set_list(
        MEMBER,
        vec![
            member(home, 0, true, "HOME"),
            member(away, 1, false, "AWAY"),
        ],
    );
    message.set_text("matching_state", "FINISH");
    message.set_text("is_special_match", NO);
    message.set_num("special_match_rate", 0);
    message.set_num("ping", 0);
    message.set_text("is_first_rookie_match", NO);
    message.set_text("is_same_group_match", NO);
    message
}

/// Mark every member of `message` as playing with a local guest beside them,
/// for a pairing of two searches that both carried `has_guestplayer` (a 2 vs 2
/// of two consoles). The guest's name is CHOSEN: the World keeps only that a
/// search had a guest, not what the client named it.
pub fn with_guests(message: &mut KvMessage) {
    let Some(members) = message.list(MEMBER) else {
        return;
    };
    let members = members
        .iter()
        .map(|m| {
            let mut m = m.clone();
            m.set_text("has_guestplayer", YES);
            let mut guest = KvMessage::new();
            guest.set_record("pname", player_name("Guest"));
            guest.set_text("is_platform_guest", NO);
            m.set_record("guest_info", guest);
            m
        })
        .collect();
    message.set_list(MEMBER, members);
}

/// [`watch_matching`] as PES 2017 reads it: each member's `pname`, and its
/// guest's, is the name as text, where PES 2021 reads a name record.
///
/// **Observed**, two retail PES 2017 clients, 2026-09-30: sent the record,
/// both showed each player's name as the record's raw bytes
/// (`is_deleted NO name clientb17 psn_user_id ...`) on the Matchmaking screen.
/// PES 2017's decoder types it as text (`corpus/pes2017/reference/decoder-types.txt`).
pub fn with_text_names(message: &mut KvMessage) {
    let Some(members) = message.list(MEMBER) else {
        return;
    };
    let members = members
        .iter()
        .map(|m| {
            let mut m = m.clone();
            let name = m
                .record("pname")
                .and_then(|p| p.text("name"))
                .unwrap_or("")
                .to_string();
            m.set_text("pname", &name);
            if let Some(guest) = m.record("guest_info") {
                let mut guest = guest.clone();
                let name = guest
                    .record("pname")
                    .and_then(|p| p.text("name"))
                    .unwrap_or("")
                    .to_string();
                guest.set_text("pname", &name);
                m.set_record("guest_info", guest);
            }
            m
        })
        .collect();
    message.set_list(MEMBER, members);
}

/// Each member's `game_result_wdl`, from `form(pid)`; a member with no
/// results is left without the key, which keeps the client's empty default.
/// See [`crate::pes2021_myclub_economy::form_of`].
pub fn with_form(message: &mut KvMessage, form: impl Fn(i64) -> Vec<KvMessage>) {
    let Some(members) = message.list(MEMBER) else {
        return;
    };
    let members = members
        .iter()
        .map(|m| {
            let mut m = m.clone();
            if let Some(pid) = m.num("pid") {
                let results = form(pid);
                if !results.is_empty() {
                    m.set_list("game_result_wdl", results);
                }
            }
            m
        })
        .collect();
    message.set_list(MEMBER, members);
}

/// Each member's Master League team, from `team(pid)` as `(team name, base
/// team id, team power level)`: the three fields of the member record that a
/// Master League quick match's pre-match panel draws (see
/// [`crate::pes2014_ml::pairing_team`]). A member with no team keeps the
/// generic record.
pub fn with_ml_teams(message: &mut KvMessage, team: impl Fn(i64) -> Option<(String, i64, String)>) {
    let Some(members) = message.list(MEMBER) else {
        return;
    };
    let members = members
        .iter()
        .map(|m| {
            let mut m = m.clone();
            if let Some((name, base, level)) = m.num("pid").and_then(&team) {
                m.set_text("team_name", &name);
                m.set_num("base_team_id", base);
                m.set_text("team_power_lv", &level);
            }
            m
        })
        .collect();
    message.set_list(MEMBER, members);
}

/// A search that ended without a pairing. `FAILED` is one of the three
/// states that end the client's search at once, where silence leaves it
/// searching for 300 s (inferred, read from the PES 2017 client: the
/// `matching_state` enum at `0x46c1fa7`, handled at `0x354c89e`; PES 2021's
/// enum has the same names).
pub fn watch_matching_failed() -> KvMessage {
    let mut message = KvMessage::new();
    message.set_text(crate::envelope::MSG, WATCH_MATCHING);
    message.set_num(crate::envelope::RQID, 0);
    message.set_text(
        crate::envelope::RESULT,
        crate::envelope::ResultCode::NoErr.as_str(),
    );
    message.set_num(PLAYER_NUM, 0);
    message.set_text("matching_state", "FAILED");
    message
}

/// The push that tells the client its search is registered.
///
/// READ (PES 2018 image, `docs/pes2018-bringup.md`, "Cancelling a search"):
/// the cancel request the Cancel > Yes dialog raises (`0x140e27b70`) creates
/// `CmdCancelMatching` only when the matching status is 1, and takes the local
/// path (status 6 before the task has sent its start, otherwise nothing) when
/// it is 0. Nothing in `CmdStartMatching`'s completion sets 1 (its wait,
/// `0x140f04010`, only stamps the time and moves on); PES 2021's
/// `CMD_WATCH_MATCHING` handler sets 1 for `SEARCHING` (INFERRED to be the
/// same code in PES 2018, which shares the generator). Without this push a
/// retail PES 2018 client closes the Cancel dialog, sends nothing and keeps
/// searching (OBSERVED, `docs/pes2018-reply-audit.md` step 5).
pub fn watch_matching_searching() -> KvMessage {
    let mut message = watch_matching_failed();
    message.set_text("matching_state", "SEARCHING");
    message
}

/// The push that ends a search the player cancelled.
///
/// READ (PES 2019, `docs/pes2019-bringup.md`): after the user confirms Cancel,
/// the quick-match task sends `CMD_CANCEL_MATCHING` and then keeps its wait
/// state, which leaves only when the matching status leaves searching. Nothing
/// in the cancel command's completion changes that status; the
/// `CMD_WATCH_MATCHING` handler does, for `CANCEL`. Without this push the task
/// waits out its 300 s guard.
pub fn watch_matching_cancelled() -> KvMessage {
    let mut message = watch_matching_failed();
    message.set_text("matching_state", "CANCEL");
    message
}

impl Pairing {
    /// The [`watch_matching`] for this pairing. Tickets carry no names, so each
    /// player's is looked up by pid from the logins this process saw.
    pub fn announce(&self) -> KvMessage {
        let member = |t: &Ticket| MatchMember {
            pid: t.pid,
            name: crate::pes2021_world::name_of_pid(t.pid),
            nat_type: t.nat_type.unwrap_or(0),
            addresses: None,
        };
        watch_matching(&member(&self.home), &member(&self.away))
    }
}

/// One player as PES 2013 lists them, which is a different field set from the
/// later generations even though the structure is the same.
///
/// Every name and type here is read out of the client: it builds a field
/// descriptor table on the stack at `0x62d3c0`, sixteen bytes an entry, holding
/// the name pointer and a type code, where 4 and 5 are integers and 9 is text.
/// See `corpus/pes2013/reference/quickmatch-member.txt`.
///
/// Four fields the client names are left out, because their type code is not
/// written in that pass and nothing else establishes it: `ml_team_type`,
/// `country`, `area` and `is_restricted`. The three addresses are left out for
/// the same reason the later generations send empty ones - there is nothing
/// real to put in them yet - and a wrong type on a value the client unpacks is
/// what faults it, while an absent key keeps its own default.
/// One player in a PES 2013 quick match.
///
/// **Every name and type here is read from the client's own field table**, not
/// chosen: `MSG_QUICK_MATCH_MEMBER_REPLY`'s table in
/// `corpus/pes2013/reference/field-tables-from-codecs.txt`, recovered by
/// walking the two shared codecs. That matters because the table distinguishes
/// text from number per field and the previous version of this had several the
/// wrong way round, as well as an invented `ntl_nat_type` that appears nowhere
/// in the client.
///
/// **Seam - the six address fields are the ones that make a match connect.**
/// `in_ip`/`in_port` are the player's own address, `ex_ip`/`ex_port` the
/// reflexive one a STUN exchange found, and `det_ip`/`det_port` what the server
/// saw. The client reports the first two through `CMD_SEND_IPANDPORT_NTL` as
/// `host_addr` and `reflexive_addr`. They are empty here because that command
/// carries no `pid` in this era, so nothing yet ties a report to a player; see
/// [`crate::matchmaking::Ticket`]. Two clients introduced with empty addresses
/// can be paired but cannot reach each other.
fn member_2013(ticket: &Ticket, order: i64, is_owner: bool, side: i64) -> KvMessage {
    let mut record = KvMessage::new();
    record.set_text(
        crate::envelope::RESULT,
        crate::envelope::ResultCode::NoErr.as_str(),
    );
    record.set_num("pid", ticket.pid);
    record.set_num("matching_order", order);
    record.set_text("name", "");
    record.set_num("nickname_id", 0);
    record.set_num("area", 0);
    record.set_num("country", 0);

    record.set_text("manner", "0");
    record.set_text("is_owner", if is_owner { "1" } else { "0" });
    record.set_text("is_leader", if is_owner { "1" } else { "0" });
    record.set_text("is_begin", "0");
    record.set_text("is_restricted", "0");
    record.set_text("has_guestplayer", "0");
    record.set_text("side", &side.to_string());

    record.set_num("rating", 0);
    record.set_num("team_power", 0);
    record.set_num("ml_rating", 0);
    record.set_num("ml_base_team_id", 0);
    record.set_text("ml_team_name", "");
    record.set_text("ml_team_type", "");
    record.set_num("ping_result", 0);

    record.set_text("in_ip", "");
    record.set_num("in_port", 0);
    record.set_text("ex_ip", "");
    record.set_num("ex_port", 0);
    record.set_num("det_ip", 0);
    record.set_num("det_port", 0);
    record
}

impl Pairing {
    /// The PES 2013 introduction, carried by `CMD_WATCH_MATCHING_CONDITION`.
    ///
    /// Same shape as [`Pairing::announce`] - a count and a `member` list, with
    /// the recipient marked as owner - because all three generations introduce
    /// two players the same way. Only the per-member field names differ.
    pub fn announce_2013(&self, for_pid: i64) -> KvMessage {
        let mut message = KvMessage::new();
        message.set_text(crate::envelope::MSG, MATCHING_CONDITION);
        message.set_text(
            crate::envelope::RESULT,
            crate::envelope::ResultCode::NoErr.as_str(),
        );
        message.set_num(PLAYER_NUM, 2);
        message.set_list(
            MEMBER,
            vec![
                member_2013(&self.home, 0, self.home.pid == for_pid, 0),
                member_2013(&self.away, 1, self.away.pid == for_pid, 1),
            ],
        );
        message
    }
}

/// `CMD_WATCH_GAMEADDPOINT`, the result of a match, pushed to both players.
///
/// Shape read from the client's decoder (`0x141d87c40`, see
/// `watch-gameaddpoint-decoder.txt`):
/// `result` must be `NOERR` or the watch is dropped; `player_count` bounds how
/// many `player_list` records are read, each a map serialized into a `bin`;
/// there are no score fields. `NORMAL_END` ends the client's match watch quietly
/// and any other reason selects an end-of-match dialog (observed, in the
/// watch's handler). The push is only kept while that watch exists, from the
/// relay verdict until the player leaves the full-time screen, so it is sent
/// when the match ends rather than on request.
///
/// `rating` and `oldrating` are the rating after and before the match,
/// `team_id` the team the player used and `contWin_num` their run of wins
/// after it, all from the World's standings (`pes_world::standings`, whose
/// rules are chosen); what each field holds is INFERRED from its name. A
/// player the World recorded nothing for (a no contest) keeps the rating the
/// match started from on both. `rating_type` stays [`RATING_TYPE`], see there.
pub fn watch_gameaddpoint(
    home: Option<&MatchMember>,
    away: Option<&MatchMember>,
    winner: Option<pes_world::model::Side>,
    reason: pes_world::command::MatchEndReason,
    lines: &[ResultLine],
    others: &[(MatchMember, pes_world::model::Side)],
) -> KvMessage {
    use pes_world::model::Side;
    let player = |m: &MatchMember, side: &str| {
        let line = lines
            .iter()
            .find(|l| i64::from(l.profile.get() as u32) == m.pid);
        let unrated = i64::from(pes_world::standings::START_RATING);
        let (before, after) = line.map_or((unrated, unrated), |l| {
            (
                i64::from(l.progress.rating_before),
                i64::from(l.progress.rating_after),
            )
        });
        let mut r = KvMessage::new();
        r.set_num("pid", m.pid);
        r.set_record("pes_pname", player_name(&m.name));
        r.set_text("rating_type", RATING_TYPE);
        r.set_num("rating", after);
        r.set_num("oldrating", before);
        r.set_text("rating_boost_type", "");
        r.set_num("rating_boost_rate", 0);
        r.set_num("rating_compe", 0);
        r.set_num("team_id", line.and_then(|l| l.team).map_or(0, i64::from));
        r.set_text("side", side);
        r.set_num(
            "contWin_num",
            line.map_or(0, |l| i64::from(l.stats.win_streak)),
        );
        r.set_text("skill_rank", "SKILL_RANK_NONE");
        r.set_text("is_rankup_skill_rank", NO);
        r.set_text("is_first_skillrank", NO);
        r
    };
    let mut players = Vec::new();
    if let Some(m) = home {
        players.push(player(m, "HOME"));
    }
    if let Some(m) = away {
        players.push(player(m, "AWAY"));
    }
    // A side's other players (Team Play) are listed after the two leaders,
    // each on its side (INFERRED: the list has no cap below `player_count`,
    // and a result line exists for each of them).
    for (m, side) in others {
        players.push(player(
            m,
            match side {
                Side::Home => "HOME",
                Side::Away => "AWAY",
            },
        ));
    }
    let mut m = crate::watches::push("CMD_WATCH_GAMEADDPOINT");
    m.set_num("player_count", players.len() as i64);
    if !players.is_empty() {
        m.set_list("player_list", players);
    }
    m.set_text(
        "winner_side",
        match winner {
            Some(Side::Home) => "WINNER_HOME",
            Some(Side::Away) => "WINNER_AWAY",
            None => "",
        },
    );
    m.set_text("gameend_reason", end_reason(reason));
    m.set_text("is_pk", NO);
    m
}

/// Which rating the result push says it carries, from the client's table
/// (getter `0x141b9fac0`): `NONE`, `RANKMATCH`, then the league kinds.
///
/// **Chosen**: `NONE`, the value every tested match so far was sent and after
/// which the client showed no rating screen (observed). `RANKMATCH` is the
/// entry that plausibly makes it show `rating` against `oldrating`; which
/// screen reads the stored index was not traced, so switching is a change to
/// try against a real client, not one made on this reading.
pub const RATING_TYPE: &str = "NONE";

/// A reason as PES 2021 spells it, for the result push and the results list,
/// whose decoders compare against the same 28-entry table (getter
/// `0x141b9f750`; see `watch-gameaddpoint-decoder.txt`).
///
/// The table (observed) has a reason for each way a match ends. An abnormal
/// end reaches the World without its reason, and `DISCONN` is the general
/// one (chosen).
pub(crate) fn end_reason(reason: pes_world::command::MatchEndReason) -> &'static str {
    use pes_world::command::MatchEndReason;
    match reason {
        MatchEndReason::Normal => "NORMAL_END",
        MatchEndReason::GaveUp => "GIVEUP",
        MatchEndReason::Forfeited | MatchEndReason::Abnormal => "DISCONN",
        MatchEndReason::Injury { .. } => "INJURY",
        MatchEndReason::OwnGoal => "OWNGOAL",
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_result_lists_both_players_by_side() {
        use pes_world::command::MatchEndReason;
        use pes_world::model::Side;
        use pes_world::standings::{Finish, Progress};
        let line = |pid: i32, side, before, after, finish| ResultLine {
            profile: pes_world::ids::ProfileId(pid),
            side,
            team: Some(100 + pid as u16),
            progress: Progress {
                finish,
                rating_before: before,
                rating_after: after,
                points: 0,
                standing: Default::default(),
                shared: false,
                ladder_delta: 0,
            },
            stats: pes_world::records::PlayerStats {
                win_streak: u32::from(finish == Finish::Win),
                ..Default::default()
            },
        };
        let lines = [
            line(11, Side::Home, 500, 484, Finish::Loss),
            line(22, Side::Away, 500, 516, Finish::Win),
        ];
        let m = watch_gameaddpoint(
            Some(&player(11, 0)),
            Some(&player(22, 0)),
            Some(Side::Away),
            MatchEndReason::Normal,
            &lines,
            &[],
        );
        assert_eq!(m.command(), Some("CMD_WATCH_GAMEADDPOINT"));
        assert_eq!(m.text("result"), Some("NOERR"));
        assert_eq!(m.num("player_count"), Some(2));
        let list = m.list("player_list").expect("player_list");
        assert_eq!(
            (list[0].num("pid"), list[0].text("side")),
            (Some(11), Some("HOME"))
        );
        assert_eq!(
            (list[1].num("pid"), list[1].text("side")),
            (Some(22), Some("AWAY"))
        );
        assert_eq!(
            (list[0].num("oldrating"), list[0].num("rating")),
            (Some(500), Some(484))
        );
        assert_eq!(
            (list[1].num("oldrating"), list[1].num("rating")),
            (Some(500), Some(516))
        );
        assert_eq!(
            (list[1].num("team_id"), list[1].num("contWin_num")),
            (Some(122), Some(1))
        );
        assert_eq!(m.text("winner_side"), Some("WINNER_AWAY"));
        assert_eq!(m.text("gameend_reason"), Some("NORMAL_END"));
    }
    use super::*;
    use crate::matchmaking::Constraints;

    #[test]
    fn a_sides_other_players_are_listed_after_the_leaders() {
        use pes_world::command::MatchEndReason;
        use pes_world::model::Side;
        let m = watch_gameaddpoint(
            Some(&player(11, 0)),
            Some(&player(22, 0)),
            None,
            MatchEndReason::Normal,
            &[],
            &[(player(33, 0), Side::Home)],
        );
        assert_eq!(m.num("player_count"), Some(3));
        let list = m.list("player_list").expect("player_list");
        assert_eq!(
            (list[2].num("pid"), list[2].text("side")),
            (Some(33), Some("HOME"))
        );
    }

    fn player(pid: i64, nat: i64) -> MatchMember {
        MatchMember {
            pid,
            name: format!("p{pid}"),
            nat_type: nat,
            addresses: None,
        }
    }

    #[test]
    fn it_is_the_push_that_ends_the_search() {
        let message = watch_matching(&player(11, 3), &player(22, 1));
        assert_eq!(message.command(), Some(WATCH_MATCHING));
        assert_eq!(message.text("matching_state"), Some("FINISH"));
        assert_eq!(message.num(PLAYER_NUM), Some(2));
        assert_eq!(message.list(MEMBER).expect("a member list").len(), 2);
    }

    #[test]
    fn pes2017_reads_each_name_as_text() {
        let mut message = watch_matching(&player(11, 3), &player(22, 1));
        with_text_names(&mut message);
        let members = message.list(MEMBER).expect("a member list");
        assert_eq!(members[0].text("pname"), Some("p11"));
        assert_eq!(members[1].text("pname"), Some("p22"));
        assert_eq!(
            members[0]
                .record("guest_info")
                .and_then(|g| g.text("pname")),
            Some("")
        );
    }

    /// Each player's reported addresses go to the other as reported, since
    /// the peer connection is built from them.
    #[test]
    fn each_member_carries_its_reported_addresses() {
        let mut home = player(11, 3);
        home.addresses = Some(pes_world::model::NtlAddresses {
            nat_type: 3,
            host: "2RQAAMCoAJUAAAAAAAA=".into(),
            reflexive: "2RQAAMCoAJUAAAAAAAA=".into(),
            relayed: "AAAAAAAAAAAAAAAAAAA=".into(),
        });
        let message = watch_matching(&home, &player(22, 1));
        let members = message.list(MEMBER).expect("members");
        let host = members[0].record("host_addr").expect("host_addr");
        assert_eq!(host.text("sa_data"), Some("2RQAAMCoAJUAAAAAAAA="));
        assert_eq!(host.num("address_family"), Some(1));
        assert_eq!(
            members[0]
                .record("relayed_addr")
                .and_then(|r| r.num("address_family")),
            Some(0)
        );
        assert_eq!(
            members[1]
                .record("host_addr")
                .and_then(|r| r.num("address_family")),
            Some(0),
            "away reported nothing"
        );
    }

    /// One owner, the same one whoever receives it, on HOME; the other on AWAY.
    #[test]
    fn exactly_one_member_owns_the_session() {
        let message = watch_matching(&player(11, 3), &player(22, 1));
        let members = message.list(MEMBER).expect("a member list");
        let owners: Vec<_> = members
            .iter()
            .filter(|m| m.text("is_owner") == Some(YES))
            .collect();
        assert_eq!(owners.len(), 1);
        assert_eq!(owners[0].num("pid"), Some(11));
        assert_eq!(members[0].text("side"), Some("HOME"));
        assert_eq!(members[1].text("side"), Some("AWAY"));
        assert_eq!(members[1].text("is_owner"), Some(NO));
    }

    /// The client reads these as integers, and a negative MessagePack integer
    /// decodes as zero there, so each must be a number and none negative.
    #[test]
    fn numeric_fields_are_numbers() {
        let message = watch_matching(&player(11, 3), &player(22, 1));
        let member = &message.list(MEMBER).expect("a member list")[0];
        for key in [
            "matching_order",
            "pid",
            "ntl_nat_type",
            "rating",
            "retry_num",
            "base_team_id",
            "weekly_point",
        ] {
            assert!(member.num(key).is_some_and(|n| n >= 0), "{key}");
        }
        assert_eq!(
            member.num("ntl_nat_type"),
            Some(3),
            "the reported NAT type is carried"
        );
    }

    /// Nested records go out as records, which the wire encoder writes as a
    /// `bin` of their own MessagePack.
    #[test]
    fn nested_values_are_records() {
        let message = watch_matching(&player(11, 3), &player(22, 1));
        for member in message.list(MEMBER).expect("a member list") {
            for key in [
                "pname",
                "host_addr",
                "reflexive_addr",
                "relayed_addr",
                "guest_info",
                "hometown_info",
            ] {
                assert!(member.record(key).is_some(), "{key} is a record");
            }
            assert!(member
                .record("pname")
                .and_then(|p| p.record("psn_user_id"))
                .is_some());
        }
    }

    #[test]
    fn a_queued_pairing_announces_its_two_tickets() {
        let ticket = |pid, nat| Ticket {
            pid,
            constraints: Constraints::default(),
            nat_type: nat,
        };
        let message = Pairing {
            home: ticket(11, Some(3)),
            away: ticket(22, None),
        }
        .announce();
        let members = message.list(MEMBER).expect("a member list");
        assert_eq!(members[0].num("pid"), Some(11));
        assert_eq!(
            members[1].num("ntl_nat_type"),
            Some(0),
            "away reported nothing"
        );
    }
}
