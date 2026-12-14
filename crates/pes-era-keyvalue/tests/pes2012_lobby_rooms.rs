//! PES 2012's plain room list is only listed when the lobby member list the
//! client holds also names each gamer (`docs/pes2012-lobby-rooms.md`).

use pes_era_keyvalue::bridge::Phantom;
use pes_era_keyvalue::pes2013_lists::{
    block_player_list, pes2012_block_players, pes2012_rooms, room_list,
};
use pes_world::ids::{ProfileId, RoomId, UserId};
use pes_world::model::{MatchState, Name, Profile, RoomDetail, RoomOccupant};

/// The keys the client's lobby member reader requires (READ, `0x544b40`).
const BLOCK_PLAYER_KEYS: &[&str] = &[
    "pid",
    "name",
    "division",
    "room_id",
    "rating",
    "kind",
    "lang",
    "npid",
    "xuid",
    "is_restricted",
    "position_want",
    "player_name",
    "selfreport_level",
    "gameplayer_id",
];

/// Table `0x48`, `selfreport_level` (READ).
const SELF_REPORT: &[&str] = &["BEGINNER", "AMA", "PRO", "LEG", "STAR"];
/// Table `0x19`, `division` (READ).
const DIVISION: &[&str] = &["D5", "D4", "D3", "D2", "D1", "NONE"];

fn phantom() -> Phantom {
    Phantom::parse("900@192.168.0.149:5740").expect("parses")
}

fn profile(id: i32, name: &str) -> Profile {
    Profile::new(ProfileId(id), UserId(id as u32), Name::new(name))
}

#[test]
fn a_lobby_member_has_every_key_the_pes2012_reader_requires() {
    let mut list = block_player_list(&[profile(33, "Xavi")], Some(&phantom()));
    pes2012_block_players(&mut list);
    for e in list.list("blockplayer_list").expect("list") {
        for key in BLOCK_PLAYER_KEYS {
            assert!(
                e.text(key).is_some() || e.num(key).is_some(),
                "missing {key}"
            );
        }
        assert!(SELF_REPORT.contains(&e.text("selfreport_level").expect("level")));
        assert!(DIVISION.contains(&e.text("division").expect("division")));
        assert_eq!(e.text("player_name"), e.text("name"));
    }
}

#[test]
fn every_pes2013_skill_level_maps_into_the_pes2012_table() {
    for level in pes_era_keyvalue::pes2013_division::SKILL_LEVELS {
        let mut e = pes_proto::KvMessage::new();
        e.set_text("skill_level", level);
        e.set_num("rating", 500);
        e.set_text("name", "n");
        let mut list = pes_proto::KvMessage::new();
        list.set_list("blockplayer_list", vec![e]);
        pes2012_block_players(&mut list);
        let out = &list.list("blockplayer_list").expect("list")[0];
        assert!(SELF_REPORT.contains(&out.text("selfreport_level").expect("level")));
    }
}

#[test]
fn a_room_gamer_carries_the_players_name() {
    let owner = profile(33, "Xavi");
    let room = RoomDetail {
        id: RoomId(1),
        name: "Room Xavi".into(),
        locked: true,
        occupants: vec![RoomOccupant {
            profile: ProfileId(33),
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
    };
    let mut list = room_list(&[room], None);
    pes2012_rooms(&mut list, &[owner]);
    let rooms = list.list("room_list").expect("rooms");
    let gamers = rooms[0].list("gamer").expect("gamers");
    assert_eq!(gamers[0].text("name"), Some("Xavi"));
}

#[test]
fn a_listed_room_carries_the_settings_its_owner_set() {
    // OBSERVED (PES 2012, 2026-10-21): the owner's `CMD_SET_GAMEENV`.
    let mut set = pes_proto::KvMessage::new();
    let mut env = pes_proto::KvMessage::new();
    env.set_num("ball_type", 9)
        .set_text("condition", "RANDOM")
        .set_text("cpuLevel", "NORMAL")
        .set_text("exGame", "YES")
        .set_text("gametime", "10MINUTES")
        .set_text("injury", "NO")
        .set_text("limitTime", "MIDDLE")
        .set_text("pkOnOff", "YES")
        .set_num("substitution", 3);
    set.set_record("game_env", env);
    pes_era_keyvalue::pes2011::remember_game_env(ProfileId(77), &set);
    let room = RoomDetail {
        id: RoomId(5),
        name: "Room Owner".into(),
        locked: false,
        occupants: vec![RoomOccupant {
            profile: ProfileId(77),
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
    };
    let list = room_list(&[room], None);
    let rooms = list.list("room_list").expect("rooms");
    let listed = rooms[0].record("gameenv").expect("gameenv");
    assert_eq!(listed.text("condition"), Some("RANDOM"));
    assert_eq!(listed.text("exGame"), Some("YES"));
    assert_eq!(listed.text("pkOnOff"), Some("YES"));
    assert_eq!(listed.text("limitTime"), Some("MIDDLE"));
    assert_eq!(listed.num("ball_type"), Some(9));
}
