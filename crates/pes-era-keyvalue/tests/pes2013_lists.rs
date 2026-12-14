//! PES 2013's lobby player list and room list carry every field the client's
//! descriptor tables name, with the kind of value each reads.
//!
//! The read codec (`FUN_00ce5bc0`) fails a whole table on one missing or
//! unreadable field and the room-list parser then drops the room, which the
//! client reports only later and elsewhere: "You cannot play a Match as there
//! are no other users." The tables are in `pes_era_keyvalue::pes2013_lists`.

use pes_era_keyvalue::bridge::Phantom;
use pes_era_keyvalue::pes2013_lists::{block_player_list, room_list};
use pes_proto::kv::KvMessage;
use pes_world::ids::{ProfileId, RoomId, UserId};
use pes_world::model::{MatchState, Name, Profile, RoomDetail, RoomOccupant};

#[derive(Clone, Copy)]
enum Kind {
    Num,
    Text,
}
use Kind::*;

const BLOCK_PLAYER: &[(&str, Kind)] = &[
    ("pid", Num),
    ("name", Text),
    ("skill_level", Text),
    ("nickname_id", Num),
    ("room_id", Num),
    ("rating", Num),
    ("kind", Text),
    ("lang", Text),
    ("npid", Text),
    ("xuid", Num),
    ("is_restricted", Text),
];

/// `gameenv` is read as text and parsed again, so it is checked as a record.
const ROOM: &[(&str, Kind)] = &[
    ("room_id", Num),
    ("status", Text),
    ("game_phase", Text),
    ("name", Text),
    ("gamer_num", Num),
    ("is_nogame", Text),
    ("is_passwd", Text),
    ("max_players", Num),
    ("match_type", Text),
    ("is_invite_limit", Text),
    ("dlcontent", Text),
    ("enable_guest", Text),
];

const GAMER: &[(&str, Kind)] = &[
    ("pid", Num),
    ("is_room_owner", Text),
    ("side", Text),
    ("enter_no", Num),
    ("game_no", Num),
    ("mpid", Num),
    ("guest_mpid", Num),
    ("name", Text),
    ("xuid", Num),
    ("is_restricted", Text),
    ("lang", Text),
    ("rating", Num),
];

const SCORE: &[(&str, Kind)] = &[
    ("score_1st", Num),
    ("score_2nd", Num),
    ("score_ex1st", Num),
    ("score_ex2nd", Num),
    ("score_pk", Num),
];

const GAMEENV: &[(&str, Kind)] = &[
    ("cpuLevel", Text),
    ("gametime", Text),
    ("injury", Text),
    ("condition", Text),
    ("ball_type", Num),
    ("exGame", Text),
    ("pkOnOff", Text),
    ("substitution", Num),
    ("limitTime", Text),
];

fn assert_fields(what: &str, entry: &KvMessage, table: &[(&str, Kind)]) {
    for (name, kind) in table {
        let ok = match kind {
            Num => entry.num(name).is_some(),
            Text => entry.text(name).is_some(),
        };
        assert!(
            ok,
            "{what} lacks {name} as {}",
            if matches!(kind, Num) {
                "a number"
            } else {
                "text"
            }
        );
    }
}

fn phantom() -> Phantom {
    Phantom::parse("900@192.168.0.149:5740").expect("parses")
}

fn room_with_owner() -> RoomDetail {
    RoomDetail {
        id: RoomId(1),
        name: "Room".into(),
        locked: false,
        occupants: vec![RoomOccupant {
            profile: ProfileId(1),
            is_owner: true,
            is_match_starter: false,
            side: None,
            spectator: false,
            position: 0,
            participant_slot: Some(0),
        }],
        match_state: MatchState::default(),
        match_minutes: 10,
        client_options: Vec::new(),
    }
}

#[test]
fn a_lobby_member_carries_every_field_the_client_reads() {
    let me = Profile::new(ProfileId(1), UserId(1), Name::new("tester"));
    let list = block_player_list(&[me], Some(&phantom()));
    assert_eq!(list.command(), Some("CMD_REQWATCHL_BLOCKPLAYERLIST"));
    assert_eq!(list.text("list_type"), Some("ADD"));
    let entries = list.list("blockplayer_list").expect("a list");
    assert_eq!(list.num("blockplayer_list_num"), Some(entries.len() as i64));
    assert_eq!(entries.len(), 2, "the member and the phantom");
    for e in entries {
        assert_fields("blockplayer_list entry", e, BLOCK_PLAYER);
    }
}

#[test]
fn a_room_carries_every_field_the_client_reads() {
    let list = room_list(&[room_with_owner()], Some(&phantom()));
    assert_eq!(list.command(), Some("CMD_REQWATCHL_ROOMLIST"));
    assert_eq!(list.text("list_type"), Some("ADD"));
    let rooms = list.list("room_list").expect("a list");
    assert_eq!(list.num("room_list_num"), Some(1));
    let room = &rooms[0];
    assert_fields("room", room, ROOM);
    assert_fields(
        "gameenv",
        room.record("gameenv").expect("gameenv as a record"),
        GAMEENV,
    );
    let gamers = room.list("gamer").expect("gamer as a list");
    assert_eq!(room.num("gamer_num"), Some(gamers.len() as i64));
    for g in gamers {
        assert_fields("gamer", g, GAMER);
        assert!(
            matches!(g.text("side"), Some("HOME" | "AWAY")),
            "side outside the client's table"
        );
    }
    let scores = room.list("score").expect("score as a list");
    assert_eq!(
        scores.len(),
        2,
        "one score per side; the parser reads exactly two"
    );
    for s in scores {
        assert_fields("score", s, SCORE);
    }
    // The client's member count is what makes a match playable.
    assert_eq!(gamers.len(), 2, "the owner and the phantom");
    // `team[0]` and `team[1]` are getter paths into this list, never keys.
    assert!(
        room.iter().all(|(k, _)| !k.contains('[')),
        "an indexed key: {}",
        room.to_payload()
    );
}

#[test]
fn a_gamer_the_lobby_list_does_not_name_is_not_sent() {
    // The client drops a room whose gamer it cannot find in the lobby list, so
    // every pid in a room must also be in the lobby list sent to the same
    // client. The phantom is the one member only this module invents.
    let me = Profile::new(ProfileId(1), UserId(1), Name::new("tester"));
    let lobby = block_player_list(&[me], Some(&phantom()));
    let rooms = room_list(&[room_with_owner()], Some(&phantom()));
    let listed: Vec<i64> = lobby
        .list("blockplayer_list")
        .unwrap()
        .iter()
        .filter_map(|e| e.num("pid"))
        .collect();
    for g in rooms.list("room_list").unwrap()[0].list("gamer").unwrap() {
        assert!(
            listed.contains(&g.num("pid").unwrap()),
            "gamer {:?} not in the lobby list",
            g.num("pid")
        );
    }
}

mod entry {
    use pes_era_keyvalue::pes2013_lists::entry_game;
    use pes_world::ids::ProfileId;
    use pes_world::model::PeerRecord;

    fn peer(pid: i32, slot: Option<u8>) -> PeerRecord {
        PeerRecord {
            profile: ProfileId(pid),
            addresses: Default::default(),
            participant_slot: slot,
        }
    }

    /// The client counts `gameNum` values up to `entry_count`, stops at -1, and
    /// proceeds only when the count equals `entry_count` and is at least two.
    /// So only entered players are listed, and every one has a real number.
    #[test]
    fn the_roster_names_only_players_who_entered() {
        let m = entry_game(&[peer(1, Some(0)), peer(2, None), peer(900, Some(1))]);
        assert_eq!(m.command(), Some("CMD_WATCH_ENTRY_GAME"));
        assert_eq!(m.text("result"), Some("NOERR"));
        let entries = m.list("entrygame").unwrap();
        assert_eq!(m.num("entry_count"), Some(entries.len() as i64));
        assert_eq!(entries.len(), 2);
        assert!(entries
            .iter()
            .all(|e| e.num("gameNum").is_some_and(|n| n >= 0)));
    }
}

#[test]
fn a_notice_carries_its_sender_as_text() {
    let m = pes_era_keyvalue::pes2013_lists::notice("900");
    assert_eq!(m.command(), Some("CMD_WATCH_NOTICE"));
    assert_eq!(m.text("result"), Some("NOERR"));
    assert_eq!(m.text("data"), Some("900"));
}

/// The client's own request, as captured: the list has a trailing comma.
#[test]
fn a_captured_notice_request_names_its_recipient() {
    let m = KvMessage::parse_payload(
        r#"rqid=69,svrtype="MENU",pid_list_num=1,pid_list=[900,],data="1",client="NETCLIENT",msg="CMD_SEND_NOTICE""#,
    );
    match m.get("pid_list") {
        Some(pes_proto::kv::KvValue::Array(v)) => {
            assert!(v.iter().any(|p| p.as_i64() == Some(900)))
        }
        other => panic!("pid_list parsed as {other:?}"),
    }
}

mod view {
    use pes_era_keyvalue::bridge::ClientView;
    use pes_world::command::Message;
    use pes_world::ids::{ProfileId, UserId};
    use pes_world::model::{Name, Profile};

    fn p(n: i32) -> Profile {
        Profile::new(ProfileId(n), UserId(n as u32), Name::new(format!("p{n}")))
    }

    /// The client replaces its whole lobby store with each push, so a player
    /// arriving has to be sent together with everyone already there.
    #[test]
    fn a_lobby_arrival_is_applied_to_the_whole_list() {
        let mut v = ClientView::default();
        assert!(v.apply(&Message::LobbyUserList {
            users: vec![p(1)],
            seated: vec![]
        }));
        assert!(v.apply(&Message::LobbyOccupantArrived { profile: p(2) }));
        assert_eq!(
            v.users.iter().map(|u| u.id.0).collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert!(v.apply(&Message::LobbyOccupantLeft {
            profile: ProfileId(1)
        }));
        assert_eq!(v.users.iter().map(|u| u.id.0).collect::<Vec<_>>(), vec![2]);
    }

    #[test]
    fn a_room_arrival_lands_in_the_room_this_client_is_in() {
        let mut v = ClientView::default();
        v.apply(&Message::RoomList(vec![super::room_with_owner()]));
        v.room = Some(pes_world::ids::RoomId(1));
        assert!(v.apply(&Message::RoomOccupantArrived {
            profile: ProfileId(2)
        }));
        let occupants: Vec<_> = v.rooms[0]
            .occupants
            .iter()
            .map(|o| (o.profile.0, o.position))
            .collect();
        assert_eq!(occupants, vec![(1, 0), (2, 1)]);
    }
}

/// At kickoff the host checks each side's team against the usable-team
/// lists; an empty list abandons the match. The client reads at most 400
/// into a fixed buffer.
#[test]
fn pes2013_players_are_given_the_teams_they_can_pick() {
    let limits = pes_era_keyvalue::menu::SessionLimits::pes2013();
    let ids = &limits.usable_team_ids;
    assert!(!ids.is_empty() && ids.len() <= 400, "{} ids", ids.len());
    assert!(
        ids.iter().all(|id| *id < 0xffff),
        "0xffff is the client's empty slot"
    );
}

/// Two clients hold two different lobby lists; a change seen by one must not
/// be sent to the other as part of its list. The runtime renders through one
/// shared instance, so this is keyed by connection.
#[test]
fn each_connection_is_sent_its_own_lists() {
    use pes_era_keyvalue::bridge::WorldBridge;
    use pes_world::command::Message;
    use pes_world::ConnId;
    let bridge = WorldBridge::default().with_list_watches();
    let p = |n: i32| Profile::new(ProfileId(n), UserId(n as u32), Name::new(format!("p{n}")));
    let (a, b) = (ConnId(9001), ConnId(9002));
    bridge.render_to(
        Some(a),
        &Message::LobbyUserList {
            users: vec![p(1), p(2)],
            seated: vec![],
        },
    );
    let to_b = bridge.render_to(Some(b), &Message::LobbyOccupantArrived { profile: p(3) });
    let listed: Vec<i64> = to_b[0]
        .list("blockplayer_list")
        .unwrap()
        .iter()
        .filter_map(|e| e.num("pid"))
        .collect();
    assert_eq!(listed, vec![3], "b's list is b's own");
    let to_a = bridge.render_to(Some(a), &Message::LobbyOccupantArrived { profile: p(3) });
    let listed: Vec<i64> = to_a[0]
        .list("blockplayer_list")
        .unwrap()
        .iter()
        .filter_map(|e| e.num("pid"))
        .collect();
    assert_eq!(listed, vec![1, 2, 3]);
}

/// A closed room and a departed player are removed with `list_type="DEL"`;
/// an ADD without them leaves them on the client's screen.
#[test]
fn departures_are_sent_as_deletions() {
    use pes_era_keyvalue::bridge::WorldBridge;
    use pes_world::command::Message;
    use pes_world::ConnId;
    let bridge = WorldBridge::default().with_list_watches();
    let conn = ConnId(9101);
    let mut closed = room_with_owner();
    bridge.render_to(Some(conn), &Message::RoomList(vec![closed.clone()]));
    closed.occupants.clear();
    let out = bridge.render_to(Some(conn), &Message::RoomUpdated(closed));
    assert_eq!(out[0].text("list_type"), Some("DEL"));
    assert_eq!(out[0].list("room_list").unwrap()[0].num("room_id"), Some(1));

    let left = bridge.render_to(
        Some(conn),
        &Message::LobbyOccupantLeft {
            profile: ProfileId(7),
        },
    );
    assert_eq!(left[0].text("list_type"), Some("DEL"));
    assert_eq!(left[0].command(), Some("CMD_REQWATCHL_BLOCKPLAYERLIST"));
    assert_eq!(
        left[0].list("blockplayer_list").unwrap()[0].num("pid"),
        Some(7)
    );
}

/// Players the client refuses are read back as it wrote them. Its unlocked
/// nicknames are tested with the other player records, in
/// `tests/player_settings.rs`.
#[test]
fn a_player_s_own_settings_are_read_back() {
    use pes_era_keyvalue::pes2013_player::Pes2013PlayerHandler;
    use pes_era_keyvalue::service::ContextHandler;
    let h = Pes2013PlayerHandler::enabled();
    let ask = |p: &str| h.answer(&KvMessage::parse_payload(p)).expect("answered");
    ask(r#"rqid=3,pid=9,is_reject="YES",msg="CMD_SET_MATCHREJECTPID""#);
    let got = ask(r#"rqid=4,msg="CMD_GET_MATCHREJECTLIST""#);
    assert_eq!(got.list("reject_list").unwrap()[0].num("pid"), Some(9));
    ask(r#"rqid=5,pid=9,is_reject="NO",msg="CMD_SET_MATCHREJECTPID""#);
    let got = ask(r#"rqid=6,msg="CMD_GET_MATCHREJECTLIST""#);
    assert_eq!(got.num("reject_list_num"), Some(0));
}

/// The status a room is listed with follows its phase, so the list and the
/// pushes (which the World withholds from outsiders while a room is not
/// waiting) agree.
#[test]
fn a_rooms_listed_status_follows_its_phase() {
    use pes_world::model::MatchPhase;
    let mut detail = room_with_owner();
    let status = |d: &RoomDetail| {
        let list = room_list(std::slice::from_ref(d), None);
        list.list("room_list").unwrap()[0]
            .text("status")
            .map(str::to_string)
    };
    assert_eq!(status(&detail).as_deref(), Some("WAITING"));
    detail.match_state.phase = MatchPhase::TeamSelect;
    assert_eq!(status(&detail).as_deref(), Some("SETENV"));
    detail.match_state.phase = MatchPhase::Playing;
    assert_eq!(status(&detail).as_deref(), Some("GAME"));
}

fn numbered_room(id: i32, occupants: usize) -> RoomDetail {
    let mut r = room_with_owner();
    r.id = RoomId(id);
    r.occupants = (0..occupants)
        .map(|i| RoomOccupant {
            profile: ProfileId(id * 10 + i as i32),
            is_owner: i == 0,
            is_match_starter: false,
            side: None,
            spectator: false,
            position: i as u8,
            participant_slot: Some(i as u8),
        })
        .collect();
    r
}

fn listed_ids(list: &KvMessage) -> Vec<i64> {
    list.list("room_list")
        .expect("a list")
        .iter()
        .filter_map(|r| r.num("room_id"))
        .collect()
}

/// The client keeps 100 rooms. Full rooms listed first must not push the ones
/// a player can enter off the end of what it keeps.
#[test]
fn a_crowded_lobby_lists_joinable_rooms_before_trimming_to_the_clients_limit() {
    let mut rooms: Vec<RoomDetail> = (1..=100).map(|i| numbered_room(i, 2)).collect();
    rooms.extend((101..=105).map(|i| numbered_room(i, 1)));
    let list = room_list(&rooms, None);
    let ids = listed_ids(&list);
    assert_eq!(ids.len(), 100, "the client's own limit");
    assert_eq!(list.num("room_list_num"), Some(100));
    assert_eq!(
        &ids[..5],
        &[101, 102, 103, 104, 105],
        "joinable rooms first"
    );
    assert_eq!(ids[5], 1, "then the full ones, in the World's order");
}

#[test]
fn a_lobby_under_the_limit_lists_every_room() {
    let rooms: Vec<RoomDetail> = (1..=7)
        .map(|i| numbered_room(i, 1 + (i as usize % 2)))
        .collect();
    let ids = listed_ids(&room_list(&rooms, None));
    assert_eq!(ids.len(), 7);
}

fn playing_room(id: i32) -> RoomDetail {
    use pes_world::model::MatchPhase;
    let mut r = numbered_room(id, 2);
    r.match_state.phase = MatchPhase::Playing;
    r.match_state.home = Some(ProfileId(id * 10));
    r.match_state.away = Some(ProfileId(id * 10 + 1));
    r.match_state.home_team = Some(7);
    r.match_state.home_goals.0 = [1, 1, 0, 0, 0];
    r.match_state.away_goals.0 = [0, 1, 0, 0, 0];
    r.match_state.state = 2;
    r.match_state.clock = 50;
    r
}

/// The match list scene's parser (`0x625cb0`) wants `match_num` and, per
/// match, `room_name`, `home`, `away`, `game_phase`, `match_id` and
/// `room_id`; each side (`0x6258f0`) wants `name`, `pid`, `xuid`, `team_id`
/// and a `score` record of the five periods.
#[test]
fn the_lobby_match_list_names_each_match_under_way_with_its_score() {
    use pes_era_keyvalue::pes2013_lists::lobby_match_list;
    let rooms = vec![numbered_room(1, 2), playing_room(2), playing_room(3)];
    let list = lobby_match_list(&rooms);
    assert_eq!(list.num("match_num"), Some(2), "only rooms playing");
    let matches = list.list("match_list").unwrap();
    let first = &matches[0];
    for key in ["room_name", "game_phase", "match_id"] {
        assert!(first.text(key).is_some(), "{key}");
    }
    assert_eq!(first.num("room_id"), Some(2));
    assert_eq!(first.text("game_phase"), Some("2ND"));
    for (key, pid) in [("home", 20), ("away", 21)] {
        let side = first.record(key).unwrap();
        assert_eq!(side.num("pid"), Some(pid));
        assert!(side.text("name").is_some());
        assert!(side.num("xuid").is_some());
        assert!(side.num("team_id").is_some());
        assert_fields(key, side.record("score").unwrap(), SCORE);
    }
    assert_eq!(first.record("home").unwrap().num("team_id"), Some(7));
    let score = first.record("home").unwrap().record("score").unwrap();
    assert_eq!(score.num("score_2nd"), Some(1));
}

#[test]
fn the_lobby_match_list_holds_no_more_than_the_clients_fifty() {
    use pes_era_keyvalue::pes2013_lists::lobby_match_list;
    let rooms: Vec<RoomDetail> = (1..=60).map(playing_room).collect();
    let list = lobby_match_list(&rooms);
    assert_eq!(list.num("match_num"), Some(50));
    assert_eq!(list.list("match_list").unwrap().len(), 50);
}

#[test]
fn a_match_phase_is_spelled_in_the_clients_table() {
    use pes_era_keyvalue::pes2013_lists::game_phase;
    assert_eq!(game_phase(0, 0), "ENTRY");
    assert_eq!(game_phase(0, 3), "1ST");
    assert_eq!(game_phase(1, 45), "BREAK1");
    assert_eq!(game_phase(6, 100), "EX2ND");
    assert_eq!(game_phase(8, 0), "PK");
}
