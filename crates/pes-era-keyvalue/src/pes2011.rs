//! PES 2011's own spellings, where they differ from PES 2013's.
//!
//! PES 2011 is PES 2013's watch-list generation (`CMD_REQWATCHL_*`, `block_id`
//! in `CMD_JOIN_BLOCK`) with the earlier titles' plain address report
//! (`CMD_SEND_IPANDPORT`, `ex_ip`, `in_ip`) instead of NTL's. Every name here is
//! READ from `pes2011.exe` (the disc's replacement executable, not packed; the
//! address given beside each is virtual, image base 0x400000).
//! `corpus/pes2011/reference/message-table.txt` holds what the client sends and
//! `corpus/pes2011/reference/enums.txt` the text values its readers accept.

use pes_proto::KvMessage;
use pes_world::ids::wire_pid;
use pes_world::ids::{ProfileId, RoomId};
use pes_world::model::{PeerRecord, RoomDetail};

use crate::envelope::{self, ResultCode};

/// The reply to `CMD_REQWATCHL_ROOMPLAYERLIST`.
///
/// The reader (0x6407b0) takes `roomplayer_list_num` and, for each
/// `roomplayer_list[i]`, `pid`, `room_player_id`, `room_entry_no`,
/// `game_entry_no`, thirteen `desiredPosition[j]` values (text, enumeration
/// 0x4c: `NO` or `YES`) and an optional `gameplayer_name`, plus the addresses a second reader takes.  `list_type` is read
/// by the network layer's list handler (`ADD` merges by pid).
pub fn room_player_list(room: RoomId, peers: &[PeerRecord]) -> KvMessage {
    let mut reply = KvMessage::new();
    reply.set_text(envelope::MSG, "CMD_REQWATCHL_ROOMPLAYERLIST");
    reply.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    reply.set_num("room_id", i64::from(room.0));
    reply.set_text("list_type", "ADD");
    reply.set_num("roomplayer_list_num", peers.len() as i64);
    let entries = peers
        .iter()
        .enumerate()
        .map(|(i, peer)| {
            let pid = wire_pid(peer.profile.0);
            let mut e = KvMessage::new();
            e.set_num("pid", pid);
            e.set_num("room_player_id", pid);
            e.set_num("room_entry_no", i as i64);
            e.set_num("game_entry_no", peer.participant_slot.map_or(-1, i64::from));
            e.set_text_array("desiredPosition", &["NO"; 13]);
            // A second reader of the same list (0x640dd0) picks one member's
            // `ex_ip`, `ex_port`, `in_ip` and `in_port` out of it (READ); the
            // Match Room Details screen waits on them (OBSERVED: a spinner
            // while they were missing).
            e.set_text("ex_ip", &peer.addresses.primary.addr);
            e.set_num("ex_port", i64::from(peer.addresses.primary.port));
            let (in_ip, in_port) = internal_or_external(&peer.addresses);
            e.set_text("in_ip", &in_ip);
            e.set_num("in_port", in_port);
            e
        })
        .collect();
    reply.set_list("roomplayer_list", entries);
    reply
}

/// The internal address a room member is listed with. READ: the room
/// path's peer node (`0x6403c0`) drops a member whose `inet_addr(in_ip)` is
/// -1 or 0 before sending a packet, and the joiner then waits 40 s and shows
/// "Unable to enter Match Room." (`0x5e4e20`, OBSERVED). A client whose
/// address table has no usable entry reports `255.255.255.255` (READ,
/// `0x5ee720`; OBSERVED from both clients). Quick Match does
/// not check it. CHOSEN: such a member is listed with its external pair in
/// both places, which only repeats the first probe.
pub fn internal_or_external(a: &pes_world::model::PeerAddresses) -> (String, i64) {
    let unusable = matches!(
        a.secondary.addr.as_str(),
        "" | "0.0.0.0" | "255.255.255.255"
    );
    if unusable {
        (a.primary.addr.clone(), i64::from(a.primary.port))
    } else {
        (a.secondary.addr.clone(), i64::from(a.secondary.port))
    }
}

/// `CMD_WATCH_ROOMSTATE`, the room's state changing.
///
/// READ: the watch's reader stores `event` (enumeration 0x45: `OwnerChanged`,
/// `AppointOwner`, `Kicked`, `StateChanged`), `owner_pid` and `state`
/// (enumeration 0x44: `WAITING`, `SETENV`, `GAME`, `RESULT`, `DISCONWAIT`,
/// `RESULTWAIT`) into the room-state object (0x162e3b0). The owner's team
/// setup unit (0x65a430, state 7) waits until that object's state field is 1,
/// `SETENV`, before it sends `CMD_SET_GAMEMEMBER` and `CMD_SET_GAMEMEMBERENV`.
/// `owner_pid` is the room's owner (CHOSEN: the first member).
pub fn room_state(owner: i64, state: &str) -> KvMessage {
    let mut m = crate::watches::push("CMD_WATCH_ROOMSTATE");
    m.set_text("event", "StateChanged");
    m.set_num("owner_pid", owner);
    m.set_text("state", state);
    m
}

/// PES 2011's quick match: the router (0x1000350, READ) is PES 2010's job
/// with a longer member record, under the same names without `_NTL`. Its
/// replies that differ from [`crate::pes2010::quick`]'s are here.
pub mod quick {
    use pes_proto::KvMessage;
    use pes_world::command::QuickMatchMember;
    use pes_world::ids::wire_pid;

    use crate::envelope;

    fn message(name: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, name);
        m.set_text(envelope::RESULT, "NOERR");
        m
    }

    /// The search's criteria: PES 2010's, plus the size of the match.
    ///
    /// READ (the request builder 0xfffe50 and the menu's setting builder
    /// 0x5eaa60): the request carries `player_num`, 2 to 8, defaulting to 2
    /// when absent. The menu sets it from its mode: Ranking Match 1 vs 1 sends
    /// `type` `OC_Rank` with 2, Ranking Match 2 vs 2 `OC_Rank` with 4, Friendly
    /// `OC_Free` with 8, and the friend match `FD_Free` with 4. The client also
    /// compares the notice's member count with `player_num` (0xfff91e) and,
    /// when equal, restarts its 40 s wait.
    ///
    /// INFERRED: a ranking search for 4 without a guest is four consoles with
    /// one player each, so it is held for four searchers
    /// ([`pes_world::model::FOUR_PLAYER_SEARCH`]) and never pairs with a 1 vs 1
    /// search. With `has_guestplayer` the pairing is the two-console guest
    /// arrangement PES 2013 uses (`GUEST_SEARCH`), whatever `player_num` says.
    /// CHOSEN: `OC_Free` with 8 and `FD_Free` stay at two searchers, as the
    /// friendly match that two clients played to a stored result did.
    pub fn criteria(request: &KvMessage) -> pes_world::model::QuickMatchCriteria {
        let mut c = crate::pes2010::quick::criteria(request);
        let guest = c.mode & pes_world::model::GUEST_SEARCH != 0;
        if !guest && request.text("type") == Some("OC_Rank") && request.num("player_num") == Some(4)
        {
            c.mode |= pes_world::model::FOUR_PLAYER_SEARCH;
        }
        c
    }

    /// `MSG_QUICK_MATCH_MEMBER_NOTICE`. Per member the reader (0x1000842)
    /// fails the whole notice unless `is_owner`, `pid`, `pname`,
    /// `has_guestplayer`, `is_begin`, the four address fields, `manner`,
    /// `from_country`, `from_area`, `player_name`, `division`, `rating`,
    /// `ml_division` and `ml_point` are all there; `matching_order` is
    /// optional and the `fd_*` fields are read only for a search of type 2.
    /// `is_begin` NO, `ml_division` and `ml_point` are CHOSEN: nothing the
    /// World holds maps to them.
    pub fn member_notice(members: &[QuickMatchMember]) -> KvMessage {
        let records = crate::pes2013_quickmatch::records(members);
        let mut m = message("MSG_QUICK_MATCH_MEMBER_NOTICE");
        m.set_num("member_num", records.len() as i64);
        m.set_text("is_old_member", "NO");
        let entries = records
            .iter()
            .enumerate()
            .map(|(order, (member, guest_record))| {
                let mut e = KvMessage::new();
                e.set_num("matching_order", order as i64);
                e.set_text("is_owner", if order == 0 { "YES" } else { "NO" });
                e.set_num("pid", wire_pid(member.profile.id.0));
                e.set_text("pname", member.profile.name.as_str());
                e.set_text("player_name", member.profile.name.as_str());
                e.set_text(
                    "has_guestplayer",
                    if member.guests && !guest_record {
                        "YES"
                    } else {
                        "NO"
                    },
                );
                e.set_text("is_begin", "NO");
                e.set_text("ex_ip", &member.addresses.primary.addr);
                e.set_num("ex_port", i64::from(member.addresses.primary.port));
                e.set_text("in_ip", &member.addresses.secondary.addr);
                e.set_num("in_port", i64::from(member.addresses.secondary.port));
                e.set_num("manner", 3);
                e.set_num("from_country", 0);
                e.set_num("from_area", 0);
                e.set_text("division", crate::pes2010::DIVISION);
                e.set_num("rating", i64::from(member.profile.stats.current_rating()));
                e.set_text("ml_division", "ML_DIVISION_5");
                e.set_num("ml_point", 0);
                e
            })
            .collect();
        m.set_list("member", entries);
        m
    }

    /// PES 2012's `MSG_QUICK_MATCH_MEMBER_NOTICE`: PES 2011's record plus the
    /// fields its reader (0x1105b90 in a `dump_image`) declares beyond it,
    /// `ml_team_name`, `ml_base_team_id`, `ml_team_type`, `is_chat`, `is_nice`
    /// and `is_restricted`. READ: the names and that the table has no `manner`
    /// or `player_name`; which of them the reader requires was not read, so
    /// all are sent. Values are CHOSEN (the World holds none of them): empty
    /// team name and type, base team 0, chat YES, nice NO, restricted NO.
    pub fn member_notice_2012(members: &[QuickMatchMember]) -> KvMessage {
        let mut m = member_notice(members);
        let entries: Vec<KvMessage> = m
            .list("member")
            .map(|list| list.to_vec())
            .unwrap_or_default()
            .into_iter()
            .map(|mut e| {
                e.set_text("ml_team_name", "");
                e.set_num("ml_base_team_id", 0);
                e.set_text("ml_team_type", "");
                e.set_text("is_chat", "YES");
                e.set_text("is_nice", "NO");
                e.set_text("is_restricted", "NO");
                e
            })
            .collect();
        m.set_list("member", entries);
        m
    }

    /// `MSG_QUICK_ACCEPT_MATCH_OFFER_RES`: unlike PES 2010's, each member
    /// record must carry the `pid` of a member the notice named (READ,
    /// 0x1001a9f: a pid the client does not know fails the reply), in order.
    /// `matching_order` and `frrate` are optional.
    pub fn accept_res(pids: &[i64]) -> KvMessage {
        let mut m = message("MSG_QUICK_ACCEPT_MATCH_OFFER_RES");
        let entries = pids
            .iter()
            .enumerate()
            .map(|(order, pid)| {
                let mut e = KvMessage::new();
                e.set_num("pid", *pid);
                e.set_num("matching_order", order as i64);
                e
            })
            .collect();
        m.set_list("member", entries);
        m
    }
}

/// The `team_flag` each room's owner chose, by owner.
///
/// READ: the room record's `team_flag` ends up in three bytes of the
/// client's session object (0x5e562f copies them from the room store), and
/// the third one decides whether the "ONLINE DATA SYNC" scene (0x603950)
/// exchanges the 0x179c-byte edit data of each side: with it set, a client
/// waits for the other side's chunks and a client without it never sends
/// them. OBSERVED: the owner's `CMD_CREATEJOIN_ROOM` carried
/// `[YES, YES, NO]` while the room list told the joiner `[YES, YES, YES]`, so
/// the joiner waited for chunks the owner never sent. The World keeps no
/// such field, so it is kept here, in memory, for the life of the process
/// (CHOSEN: a room does not outlive its owner's session).
fn team_flags() -> std::sync::MutexGuard<'static, std::collections::HashMap<ProfileId, Vec<String>>>
{
    static FLAGS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<ProfileId, Vec<String>>>,
    > = std::sync::OnceLock::new();
    FLAGS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Keeps the `team_flag` of the room `owner` creates.
pub fn remember_team_flag(owner: ProfileId, request: &KvMessage) {
    let Some(values) = request.array("team_flag") else {
        return;
    };
    let flags: Vec<String> = values
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    if !flags.is_empty() {
        team_flags().insert(owner, flags);
    }
}

/// The `match_type` each room's owner created it with, by owner. A room
/// created from Community Match is `COMMU` (OBSERVED in its
/// `CMD_CREATEJOIN_ROOM`), and listed as anything else the other members'
/// Community Match does not show it (OBSERVED: "Room Numbers 0" with the room
/// in the list as `OC_FREE`).
fn match_types() -> std::sync::MutexGuard<'static, std::collections::HashMap<ProfileId, String>> {
    static TYPES: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<ProfileId, String>>,
    > = std::sync::OnceLock::new();
    TYPES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Keeps the `match_type` of the room `owner` creates.
pub fn remember_match_type(owner: ProfileId, request: &KvMessage) {
    if let Some(t) = request.text("match_type").filter(|t| !t.is_empty()) {
        match_types().insert(owner, t.to_string());
    }
}

/// The `match_type` its owner created `detail` with, if this process saw it.
pub fn match_type_of(detail: &RoomDetail) -> Option<String> {
    let owner = detail.occupants.iter().find(|o| o.is_owner)?.profile;
    match_types().get(&owner).cloned()
}

/// The `game_env` each room's owner last sent in `CMD_SET_GAMEENV`, by
/// owner. The room list read the defaults while the owner had chosen others
/// (OBSERVED, PES 2012: `condition` `RANDOM`, `exGame` and `pkOnOff` `YES`,
/// `limitTime` `MIDDLE` sent; `NORMAL`, `NO`, `NO`, `NOSET` listed, and the
/// joiner's room details showed those). Kept like [`team_flags`] (CHOSEN).
fn game_envs() -> std::sync::MutexGuard<'static, std::collections::HashMap<ProfileId, KvMessage>> {
    static ENVS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<ProfileId, KvMessage>>,
    > = std::sync::OnceLock::new();
    ENVS.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Keeps the `game_env` record of `owner`'s `CMD_SET_GAMEENV`.
pub fn remember_game_env(owner: ProfileId, request: &KvMessage) {
    if let Some(env) = request.record("game_env") {
        game_envs().insert(owner, env.clone());
    }
}

/// The `game_env` its owner last set for `detail`, if this process saw it.
pub fn game_env_of(detail: &RoomDetail) -> Option<KvMessage> {
    let owner = detail.occupants.iter().find(|o| o.is_owner)?.profile;
    game_envs().get(&owner).cloned()
}

/// The `team_flag` its owner chose for `detail`, if this process saw the room
/// created.
pub fn team_flag_of(detail: &RoomDetail) -> Option<Vec<String>> {
    let owner = detail.occupants.iter().find(|o| o.is_owner)?.profile;
    team_flags().get(&owner).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_2012_notice_carries_the_fields_its_reader_declares() {
        use pes_world::command::QuickMatchMember;
        use pes_world::ids::UserId;
        use pes_world::model::{Name, Profile};
        let member = QuickMatchMember {
            profile: Profile::new(ProfileId(3), UserId(3), Name::new("p3".to_string())),
            addresses: Default::default(),
            guests: false,
        };
        let notice = quick::member_notice_2012(&[member]);
        let records = notice.list("member").expect("member");
        assert_eq!(records.len(), 1);
        for key in [
            "ml_team_name",
            "ml_team_type",
            "is_chat",
            "is_nice",
            "is_restricted",
            "ml_point",
            "ml_division",
        ] {
            assert!(
                records[0].text(key).is_some() || records[0].num(key).is_some(),
                "{key}"
            );
        }
        assert!(records[0].num("ml_base_team_id").is_some());
    }

    fn start_request(kind: &str, player_num: i64, guest: &str) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_text(crate::envelope::MSG, "MSG_QUICK_REQ_MATCHING_START");
        r.set_text("type", kind);
        r.set_num("player_num", player_num);
        r.set_text("game_time", "GT10");
        r.set_text("has_guestplayer", guest);
        r
    }

    #[test]
    fn a_ranking_search_for_four_is_held_for_four_consoles() {
        use pes_world::model::{FOUR_PLAYER_SEARCH, FOUR_PLAYER_SEATS};
        let c = quick::criteria(&start_request("OC_Rank", 4, "NO"));
        assert_ne!(c.mode & FOUR_PLAYER_SEARCH, 0);
        assert_eq!(c.seats(), FOUR_PLAYER_SEATS);
        assert!(!c.unranked);
    }

    #[test]
    fn the_other_searches_stay_at_two_consoles() {
        use pes_world::model::GUEST_SEARCH;
        let one = quick::criteria(&start_request("OC_Rank", 2, "NO"));
        assert_eq!((one.seats(), one.mode), (2, 0));
        // The friendly search asks for 8 and is CHOSEN to stay at two.
        let free = quick::criteria(&start_request("OC_Free", 8, "NO"));
        assert_eq!(free.seats(), 2);
        assert!(free.unranked);
        // With a guest the two-console arrangement applies, whatever the count.
        let guest = quick::criteria(&start_request("OC_Rank", 4, "YES"));
        assert_eq!(guest.seats(), 2);
        assert_ne!(guest.mode & GUEST_SEARCH, 0);
    }

    #[test]
    fn a_four_console_notice_lists_each_console_once_in_order() {
        use pes_world::command::QuickMatchMember;
        use pes_world::ids::UserId;
        use pes_world::model::{Name, Profile};
        let members: Vec<QuickMatchMember> = (1..=4)
            .map(|i| QuickMatchMember {
                profile: Profile::new(ProfileId(i), UserId(i as u32), Name::new(format!("p{i}"))),
                addresses: Default::default(),
                guests: false,
            })
            .collect();
        let notice = quick::member_notice(&members);
        assert_eq!(notice.num("member_num"), Some(4));
        let records = notice.list("member").expect("member");
        let pids: Vec<_> = records.iter().filter_map(|r| r.num("pid")).collect();
        assert_eq!(pids, vec![1, 2, 3, 4]);
        let owners: Vec<_> = records.iter().filter_map(|r| r.text("is_owner")).collect();
        assert_eq!(owners, vec!["YES", "NO", "NO", "NO"]);
        assert!(records
            .iter()
            .all(|r| r.text("has_guestplayer") == Some("NO")));
        let accept = quick::accept_res(&crate::pes2013_quickmatch::notice_pids(&members));
        assert_eq!(accept.list("member").map(<[_]>::len), Some(4));
    }

    #[test]
    fn the_usable_team_list_is_the_clients_own_database_within_its_buffer() {
        let teams = crate::menu::pes2011_usable_teams();
        assert!(teams.len() > 300 && teams.len() <= 400, "{}", teams.len());
        // The team both clients picked in the stored match (North London).
        assert!(teams.contains(&101));
        let distinct: std::collections::HashSet<_> = teams.iter().collect();
        assert_eq!(distinct.len(), teams.len());
        assert_eq!(crate::menu::SessionLimits::pes2011().usable_team_ids, teams);
    }

    #[test]
    fn the_accept_reply_names_each_member_by_pid() {
        let reply = quick::accept_res(&[17, 18]);
        let members = reply.list("member").expect("member");
        assert_eq!(
            members.iter().map(|e| e.num("pid")).collect::<Vec<_>>(),
            [Some(17), Some(18)]
        );
    }

    #[test]
    fn the_owners_team_flag_is_kept_for_the_room() {
        let mut request = KvMessage::new();
        request.set_text_array("team_flag", &["YES", "YES", "NO"]);
        remember_team_flag(ProfileId(900_001), &request);
        assert_eq!(
            team_flags().get(&ProfileId(900_001)).cloned(),
            Some(vec!["YES".to_string(), "YES".to_string(), "NO".to_string()])
        );
    }

    #[test]
    fn an_unusable_internal_address_is_replaced_by_the_external_one() {
        use pes_world::model::{PeerAddresses, SocketAddrPair};
        let pair = |addr: &str, port| SocketAddrPair {
            addr: addr.into(),
            port,
        };
        let mut a = PeerAddresses {
            primary: pair("192.168.0.149", 25110),
            secondary: pair("255.255.255.255", 25110),
            ..Default::default()
        };
        assert_eq!(
            internal_or_external(&a),
            ("192.168.0.149".to_string(), 25110)
        );
        a.secondary = pair("10.0.0.2", 5739);
        assert_eq!(internal_or_external(&a), ("10.0.0.2".to_string(), 5739));
    }

    #[test]
    fn a_community_room_keeps_its_match_type() {
        let mut request = KvMessage::new();
        request.set_text("match_type", "COMMU");
        remember_match_type(ProfileId(900_002), &request);
        assert_eq!(
            match_types().get(&ProfileId(900_002)).cloned(),
            Some("COMMU".to_string())
        );
    }

    #[test]
    fn an_empty_room_still_carries_the_count_the_reader_requires() {
        let reply = room_player_list(RoomId(1), &[]);
        assert_eq!(reply.num("roomplayer_list_num"), Some(0));
        assert_eq!(reply.text("msg"), Some("CMD_REQWATCHL_ROOMPLAYERLIST"));
    }
}
