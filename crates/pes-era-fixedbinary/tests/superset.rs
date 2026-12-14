//! The PES5/PES6 superset work list (the development log), each
//! item held through the World and on the wire. Facts are labelled where they
//! are asserted: READ (from the client image), inferred, or chosen.

use pes_era_fixedbinary::profile_pes5::Pes5Profile;
use pes_era_fixedbinary::{ids, Pes6Profile};
use pes_proto::{Packet, Title};
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Effect, Message, ReadyState};
use pes_world::ids::{LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::world::{LobbyConfig, LOBBY_TYPE_DEFAULT};
use pes_world::{Command, ConnId, World};

fn world_for(title: Title) -> World {
    World::new(vec![LobbyConfig {
        id: LobbyId(1),
        name: "Lobby".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: LOBBY_TYPE_DEFAULT,
        title,
    }])
}

fn player(n: i32) -> Profile {
    Profile::new(
        ProfileId(n),
        UserId(n as u32),
        Name::new(format!("player{n}")),
    )
}

/// Log `n` in on `title`, select its profile and seat it in the lobby.
fn arrive(world: &mut World, title: Title, n: i32) -> ConnId {
    let conn = ConnId(n as u64);
    world.apply(Command::Connected { conn, title });
    world.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(n as u32),
            display_name: Name::new(format!("user{n}")),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![player(n)],
    });
    world.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n),
    });
    world.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    conn
}

/// Every message one connection receives from `effects`, in order.
fn to(effects: &[Effect], conn: ConnId) -> Vec<Message> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Send { conn: c, message } if *c == conn => Some(message.clone()),
            Effect::Broadcast { conns, message } if conns.contains(&conn) => Some(message.clone()),
            _ => None,
        })
        .collect()
}

fn render<P: TitleProfile>(profile: &P, message: &Message) -> Vec<(u16, Vec<u8>)> {
    let mut out = PacketBuf::new();
    profile.render(message, &mut out);
    out.iter().map(|(id, body)| (id, body.to_vec())).collect()
}

/// What one connection receives from `effects`, on the wire.
fn wire<P: TitleProfile>(profile: &P, effects: &[Effect], conn: ConnId) -> Vec<(u16, Vec<u8>)> {
    to(effects, conn)
        .iter()
        .flat_map(|m| render(profile, m))
        .collect()
}

fn ids_of(packets: &[(u16, Vec<u8>)]) -> Vec<u16> {
    packets.iter().map(|(id, _)| *id).collect()
}

fn parse<P: TitleProfile>(profile: &P, conn: ConnId, id: u16, body: &[u8]) -> Option<Command> {
    match profile.parse(conn, &Packet::new(id, 1, body.to_vec())) {
        Parsed::Command(c) => Some(c),
        _ => None,
    }
}

/// A PES5 room with its owner and a second player in it.
fn pes5_room() -> (World, ConnId, ConnId) {
    let mut w = world_for(Title::Pes5);
    let owner = arrive(&mut w, Title::Pes5, 1);
    let guest = arrive(&mut w, Title::Pes5, 2);
    w.apply(Command::CreateRoom {
        conn: owner,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: guest,
        room: RoomId(1),
        password: None,
    });
    (w, owner, guest)
}

/// Both PES5 players pick a team and say ready; the effects of the last ready.
fn pick_and_ready(w: &mut World, owner: ConnId, guest: ConnId) -> Vec<Effect> {
    let p = Pes5Profile::new();
    for (conn, team) in [(owner, 10u16), (guest, 20)] {
        let cmd = parse(&p, conn, 0x4366, &team.to_be_bytes()).expect("0x4366 parses");
        w.apply(cmd);
    }
    w.apply(Command::SetReady {
        conn: guest,
        state: ReadyState::from_code(1),
    });
    w.apply(Command::SetReady {
        conn: owner,
        state: ReadyState::from_code(1),
    })
    .effects
}

// --- 1. A PES5 room starts again after an unconcluded match -------------------

#[test]
fn a_pes5_room_starts_again_after_a_match_nobody_concluded() {
    let (mut w, owner, guest) = pes5_room();
    let first = pick_and_ready(&mut w, owner, guest);
    assert!(
        ids_of(&wire(&Pes5Profile::new(), &first, owner)).contains(&0x4344),
        "the first match starts"
    );
    // No `0x4370` and no disconnect: the match is never concluded. A fresh
    // team pick replaces it (inferred), so two readies start the next one.
    let second = pick_and_ready(&mut w, owner, guest);
    assert!(
        ids_of(&wire(&Pes5Profile::new(), &second, owner)).contains(&0x4344),
        "the room starts a second match"
    );
    assert!(ids_of(&wire(&Pes5Profile::new(), &second, guest)).contains(&0x4344));
}

#[test]
fn the_fresh_match_keeps_the_sides_and_resets_the_score() {
    use pes_world::command::Event;
    use pes_world::model::Side;
    let (mut w, owner, guest) = pes5_room();
    pick_and_ready(&mut w, owner, guest);
    // A goal in the match nobody concludes; it must not reach the next one.
    w.apply(Command::ReportGoal {
        conn: guest,
        side: Side::Home,
    });
    pick_and_ready(&mut w, owner, guest);
    w.apply(Command::ReportGoal {
        conn: guest,
        side: Side::Away,
    });
    w.apply(Command::ReportMatchExit {
        conn: owner,
        abnormal: false,
    });
    let out = w.apply(Command::ReportMatchExit {
        conn: guest,
        abnormal: false,
    });
    let (home, away, score, record) = out
        .events
        .iter()
        .find_map(|e| match e {
            Event::MatchCompleted {
                home,
                away,
                score,
                record,
                ..
            } => Some((*home, *away, *score, record.clone())),
            _ => None,
        })
        .expect("the second match is recorded");
    assert_eq!(
        (home, away),
        (ProfileId(1), ProfileId(2)),
        "the owner is still at home"
    );
    assert_eq!(score, (0, 1), "only the second match's goal counts");
    let record = record.expect("a full record");
    assert_eq!(
        (record.home.team, record.away.team),
        (Some(10), Some(20)),
        "the teams are kept"
    );
}

// --- 2. PES5 `0x4325` from a seated occupant is leaving ----------------------

#[test]
fn an_accepted_challenger_s_0x4325_leaves_the_room_on_the_wire() {
    let mut w = world_for(Title::Pes5);
    let owner = arrive(&mut w, Title::Pes5, 1);
    let challenger = arrive(&mut w, Title::Pes5, 2);
    let watcher = arrive(&mut w, Title::Pes5, 3);
    w.apply(Command::CreateRoom {
        conn: owner,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::Challenge {
        conn: challenger,
        room: RoomId(1),
        ping: 0,
        password: None,
    });
    w.apply(Command::RespondToChallenge {
        conn: owner,
        accept: true,
    });

    let p = Pes5Profile::new();
    let cmd = parse(&p, challenger, 0x4325, &1i32.to_be_bytes()).expect("0x4325 parses");
    let out = w.apply(cmd);
    let to_owner = wire(&p, &out.effects, owner);
    assert!(
        to_owner.contains(&(0x4324, vec![0; 4])),
        "{:x?}",
        ids_of(&to_owner)
    );
    assert!(
        !ids_of(&to_owner).contains(&0x4331),
        "no room-exit notice: the leaver's client is on the challenge screen"
    );
    let to_sender = wire(&p, &out.effects, challenger);
    assert!(
        to_sender.contains(&(0x4326, vec![0; 4])),
        "{:x?}",
        ids_of(&to_sender)
    );
    assert!(!ids_of(&to_sender).contains(&0x432b));
    let to_lobby = ids_of(&wire(&p, &out.effects, watcher));
    assert!(
        to_lobby.contains(&0x4306) && to_lobby.contains(&0x4222),
        "{to_lobby:x?}"
    );
}

#[test]
fn the_last_occupant_s_0x4325_closes_the_room() {
    let mut w = world_for(Title::Pes5);
    let owner = arrive(&mut w, Title::Pes5, 1);
    let watcher = arrive(&mut w, Title::Pes5, 3);
    w.apply(Command::CreateRoom {
        conn: owner,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    let p = Pes5Profile::new();
    let out = w.apply(parse(&p, owner, 0x4325, &1i32.to_be_bytes()).unwrap());
    assert!(wire(&p, &out.effects, owner).contains(&(0x4326, vec![0; 4])));
    assert!(
        ids_of(&wire(&p, &out.effects, watcher)).contains(&0x4305),
        "the lobby hears the room close"
    );
}

#[test]
fn a_0x4325_outside_a_room_is_answered_with_zeros() {
    let mut w = world_for(Title::Pes5);
    let lone = arrive(&mut w, Title::Pes5, 1);
    let p = Pes5Profile::new();
    let out = w.apply(parse(&p, lone, 0x4325, &1i32.to_be_bytes()).unwrap());
    assert_eq!(wire(&p, &out.effects, lone), vec![(0x4326, vec![0; 4])]);
}

// --- 3. PES6 `0x4101` is the client's 96 bytes --------------------------------

#[test]
fn the_pes6_lobby_profile_confirmation_is_96_bytes_with_the_group_name_at_45() {
    use pes_era_fixedbinary::{
        PROFILE_SELECT_GROUP_NAME_AT, PROFILE_SELECT_LOBBY_LEN, PROFILE_SELECT_TAIL,
    };
    use pes_world::model::ProfileGroup;
    let mut profile = player(7);
    profile.group = Some(ProfileGroup {
        id: pes_world::ids::GroupId(3),
        name: "Playmakers".into(),
        role: pes_world::groups::GroupRole::Member,
    });
    let got = render(
        &Pes6Profile::new(),
        &Message::LobbyProfileSelected(Box::new(profile)),
    );
    let (id, body) = &got[0];
    assert_eq!(*id, ids::PROFILE_SELECT_LOBBY_REPLY);
    assert_eq!(body.len(), 96, "READ: 0xb6a240 reads 96 bytes");
    assert_eq!(PROFILE_SELECT_LOBBY_LEN, 96);
    assert_eq!(&body[0..4], &[0; 4], "status");
    assert_eq!(&body[4..8], &7i32.to_be_bytes(), "profile id");
    assert_eq!(&body[8..41], &PROFILE_SELECT_TAIL[..], "the captured run");
    assert_eq!(&body[41..45], &[0; 4]);
    assert_eq!(PROFILE_SELECT_GROUP_NAME_AT, 45);
    assert_eq!(&body[45..55], b"Playmakers");
    assert!(
        body[55..93].iter().all(|b| *b == 0),
        "the name is NUL-padded to 48"
    );
    assert_eq!(&body[93..], &[0; 3]);
    // The detail record still follows.
    assert_eq!(got[1].0, ids::PROFILE_SELECT_LOBBY_INFO);
}

#[test]
fn a_player_with_no_group_sends_an_empty_group_name() {
    let got = render(
        &Pes6Profile::new(),
        &Message::LobbyProfileSelected(Box::new(player(7))),
    );
    assert_eq!(got[0].1.len(), 96);
    assert!(got[0].1[45..93].iter().all(|b| *b == 0));
}

// --- 4. PES6 `0x3020` keeps the client's 48-byte name ------------------------

/// A PES6 account logged in with no profiles yet.
fn pes6_account(w: &mut World, n: i32) -> ConnId {
    let conn = ConnId(n as u64);
    w.apply(Command::Connected {
        conn,
        title: Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(n as u32),
            display_name: Name::new(format!("user{n}")),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![],
    });
    conn
}

#[test]
fn a_thirty_byte_utf8_name_survives_creation_into_the_profile_list() {
    // READ: the sender 0xb76b80 writes a u8 slot and a 48-byte name.
    let name = "Ðragan Ćosić Žarković Šo"; // 30 bytes of UTF-8
    assert_eq!(name.len(), 30);
    let mut w = world_for(Title::Pes6);
    let conn = pes6_account(&mut w, 1);
    let p = Pes6Profile::new();
    let mut body = vec![0u8];
    body.extend_from_slice(name.as_bytes());
    body.resize(1 + 48, 0);
    let create = parse(&p, conn, ids::PROFILE_CREATE, &body).expect("0x3020 parses");
    w.apply(create);
    let out = w.apply(parse(&p, conn, 0x3010, &[]).expect("0x3010 parses"));
    let list = wire(&p, &out.effects, conn);
    let (_, body) = list.iter().find(|(id, _)| *id == 0x3012).expect("a 0x3012");
    // Status, then the first record: slot, id, 48-byte name.
    assert_eq!(&body[4 + 1 + 4..4 + 1 + 4 + 30], name.as_bytes());
}

#[test]
fn a_name_cut_at_48_bytes_does_not_end_in_half_a_character() {
    let p = Pes6Profile::new();
    let mut body = vec![1u8];
    body.extend_from_slice("ž".repeat(30).as_bytes()); // 60 bytes, two per character
    match parse(&p, ConnId(1), ids::PROFILE_CREATE, &body) {
        Some(Command::CreateProfile { slot: 1, name, .. }) => assert_eq!(name, "ž".repeat(24)),
        other => panic!("{other:?}"),
    }
    // PES5's field stays 16 bytes.
    let five = Pes5Profile::new();
    let mut body = vec![0u8];
    body.extend_from_slice(b"abcdefghijklmnopqrstuvwxyz");
    match parse(&five, ConnId(1), ids::PROFILE_CREATE, &body) {
        Some(Command::CreateProfile { name, .. }) => assert_eq!(name, "abcdefghijklmnop"),
        other => panic!("{other:?}"),
    }
}

// --- 5. PES6 `0x3042` is the client's 396-byte record --------------------------

#[test]
fn the_pes6_profile_selection_carries_the_record_at_the_client_s_offsets() {
    use pes_era_fixedbinary::{PROFILE_SELECTED_LEN, PROFILE_SELECTED_READ_LEN};
    let mut p = player(7);
    p.comment = "hello there".into();
    p.rating = 0x0123;
    p.stats.won = 3;
    p.stats.drawn = 1;
    p.stats.lost = 2;
    p.stats.played = 6;
    p.stats.goals_for = 11;
    p.stats.goals_against = 5;
    p.stats.win_streak = 2;
    p.stats.best_win_streak = 4;
    p.rank = 9;
    let msg = Message::ProfileSelected {
        profile: p.id,
        name: p.name.clone(),
        detail: Some(Box::new(p)),
    };
    let got = render(&Pes6Profile::new(), &msg);
    assert_eq!(got.len(), 1);
    let (id, b) = &got[0];
    assert_eq!(*id, 0x3042);
    assert_eq!(
        PROFILE_SELECTED_READ_LEN, 396,
        "READ: 0xb76a00 reads 396 bytes"
    );
    assert_eq!(
        b.len(),
        PROFILE_SELECTED_LEN,
        "the captured length, two bytes past what is read"
    );
    let u16_at = |o: usize| u16::from_be_bytes([b[o], b[o + 1]]);
    let u32_at = |o: usize| u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    assert_eq!(u32_at(0), 0, "status");
    assert_eq!(&b[4..12], b"player7\0", "name[48] at 4");
    assert_eq!(u32_at(52), 0, "group id at 52");
    assert_eq!(u16_at(110), 0x0123, "rating, the first u16, at 110");
    assert_eq!(u16_at(112), 6, "matches at 112");
    assert_eq!(
        (u16_at(114), u16_at(116), u16_at(118)),
        (3, 2, 1),
        "wins, losses, draws"
    );
    assert_eq!((u16_at(120), u16_at(122)), (2, 4), "streak and best streak");
    assert_eq!((u32_at(124), u32_at(128)), (11, 5), "goals for and against");
    assert_eq!(&b[132..143], b"hello there", "comment[256] at 132");
    assert_eq!(u32_at(388), 9, "rank at 388");
    assert_eq!(u32_at(392), 0);
}

#[test]
fn selecting_a_pes6_profile_sends_its_record() {
    let mut w = world_for(Title::Pes6);
    let conn = pes6_account(&mut w, 1);
    let p = Pes6Profile::new();
    let mut body = vec![0u8];
    body.extend_from_slice(b"Seven");
    w.apply(parse(&p, conn, ids::PROFILE_CREATE, &body).unwrap());
    let created = w
        .apply(parse(&p, conn, 0x3010, &[]).unwrap())
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::ProfileList(list),
                ..
            } => list.first().map(|p| p.id),
            _ => None,
        })
        .expect("a profile");
    let out = w.apply(parse(&p, conn, 0x3040, &created.0.to_be_bytes()).expect("0x3040 parses"));
    let sent = wire(&p, &out.effects, conn);
    let (_, b) = sent.iter().find(|(id, _)| *id == 0x3042).expect("a 0x3042");
    assert_eq!(&b[4..9], b"Seven");
    assert_eq!(b.len(), 0x18e);
}

// --- 6. A refused profile selection goes out on `0x3042` ----------------------

#[test]
fn a_refused_pes6_profile_selection_is_0x3042_with_ffffffff() {
    let msg = Message::Rejected {
        operation: pes_world::command::Operation::SelectProfile,
        reason: pes_world::command::Reject::NotAuthenticated,
    };
    let got = render(&Pes6Profile::new(), &msg);
    assert_eq!(
        ids_of(&got),
        vec![0x3042],
        "the client routes only 0x3042 (READ, 0xb76a00)"
    );
    assert_eq!(&got[0].1[..4], &[0xff; 4]);
    assert_eq!(
        got[0].1.len(),
        0x18e,
        "the client reads the record whatever the status"
    );
    assert!(got[0].1[4..].iter().all(|b| *b == 0));
}

#[test]
fn selecting_a_profile_the_account_does_not_hold_is_refused_on_0x3042() {
    let mut w = world_for(Title::Pes6);
    let conn = pes6_account(&mut w, 1);
    let p = Pes6Profile::new();
    let out = w.apply(parse(&p, conn, 0x3040, &99i32.to_be_bytes()).unwrap());
    assert_eq!(ids_of(&wire(&p, &out.effects, conn)), vec![0x3042]);
}

// --- 8. PES5 `0x432a` and `0x4370` outside a room are answered ---------------

#[test]
fn pes5_room_and_match_exits_outside_a_room_are_answered_with_zeros() {
    let mut w = world_for(Title::Pes5);
    let lone = arrive(&mut w, Title::Pes5, 1);
    let p = Pes5Profile::new();
    let out = w.apply(parse(&p, lone, 0x432a, &[]).expect("0x432a parses"));
    assert_eq!(wire(&p, &out.effects, lone), vec![(0x432b, vec![0; 4])]);
    let out = w.apply(parse(&p, lone, 0x4370, &[0, 0]).expect("0x4370 parses"));
    assert_eq!(wire(&p, &out.effects, lone), vec![(0x4371, vec![0; 4])]);
}

// --- 9. A refused PES5 `0x4323` is silent ---------------------------------------

#[test]
fn a_refused_pes5_challenge_answer_sends_nothing() {
    let mut w = world_for(Title::Pes5);
    let owner = arrive(&mut w, Title::Pes5, 1);
    w.apply(Command::CreateRoom {
        conn: owner,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    let p = Pes5Profile::new();
    // No challenge is waiting, so the answer is refused.
    let out = w.apply(parse(&p, owner, 0x4323, &[1]).expect("0x4323 parses"));
    assert!(
        out.effects.iter().any(|e| matches!(
            e,
            Effect::Send {
                message: Message::Rejected { .. },
                ..
            }
        )),
        "the World refuses it"
    );
    assert_eq!(
        wire(&p, &out.effects, owner),
        vec![],
        "0x4330 reads a name and a room name (READ, 0x83c2e0); nothing is sent"
    );
}

// --- 10. Player search returns the client's records ---------------------------

fn search_body(kind: u8, name: &str) -> Vec<u8> {
    let mut b = vec![kind];
    b.extend_from_slice(name.as_bytes());
    b.resize(1 + 16, 0);
    b
}

#[test]
fn a_pes6_search_lists_players_in_the_client_s_158_byte_record() {
    use pes_era_fixedbinary::SEARCH_HIT_LEN;
    let mut w = world_for(Title::Pes6);
    let asker = arrive(&mut w, Title::Pes6, 1);
    let found = arrive(&mut w, Title::Pes6, 2);
    w.apply(Command::CreateRoom {
        conn: found,
        name: "Room Two".into(),
        password: None,
        capacity: None,
    });
    let p = Pes6Profile::new();
    let out = w.apply(parse(&p, asker, 0x4600, &search_body(1, "PLAYER")).expect("0x4600 parses"));
    let got = wire(&p, &out.effects, asker);
    assert_eq!(ids_of(&got), vec![0x4601, 0x4602, 0x4603]);
    let body = &got[1].1;
    assert_eq!(SEARCH_HIT_LEN, 158, "READ: 0xb6bde0");
    assert_eq!(
        body.len(),
        2 * 158,
        "both players, case-insensitive, no status in front"
    );
    let hit = &body[158..];
    assert_eq!(&hit[0..4], &2i32.to_be_bytes());
    assert_eq!(&hit[4..11], b"player2");
    assert_eq!(hit[54], 0, "the lobby's index, from zero");
    assert_eq!(&hit[55..60], b"Lobby");
    assert_eq!(
        &hit[52..54],
        &pes_era_fixedbinary::MAIN_SERVER_ID.to_be_bytes(),
        "the server, looked up in the list"
    );
    assert_eq!(hit[87], pes_era_fixedbinary::STATE_IN_LOBBY);
    assert_eq!(&hit[89..93], &1i32.to_be_bytes(), "the room id");
    assert_eq!(&hit[93..101], b"Room Two");
    // The asker itself, in the lobby but in no room.
    assert_eq!(&body[89..93], &[0; 4]);
}

#[test]
fn a_short_partial_search_finds_nobody_and_an_exact_one_matches_whole_names() {
    let mut w = world_for(Title::Pes6);
    let asker = arrive(&mut w, Title::Pes6, 1);
    arrive(&mut w, Title::Pes6, 2);
    let p = Pes6Profile::new();
    let out = w.apply(parse(&p, asker, 0x4600, &search_body(1, "pla")).unwrap());
    assert_eq!(
        ids_of(&wire(&p, &out.effects, asker)),
        vec![0x4601, 0x4603],
        "under four characters (inferred)"
    );
    let out = w.apply(parse(&p, asker, 0x4600, &search_body(2, "player")).unwrap());
    assert_eq!(
        ids_of(&wire(&p, &out.effects, asker)),
        vec![0x4601, 0x4603],
        "exact: no name is just 'player'"
    );
    let out = w.apply(parse(&p, asker, 0x4600, &search_body(2, "PLAYER2")).unwrap());
    let got = wire(&p, &out.effects, asker);
    assert_eq!(got[1].1.len(), 158);
}

#[test]
fn a_search_finds_a_stored_profile_nobody_is_playing() {
    let mut w = world_for(Title::Pes6);
    let asker = arrive(&mut w, Title::Pes6, 1);
    let gone = arrive(&mut w, Title::Pes6, 2);
    w.apply(Command::Disconnected { conn: gone });
    let p = Pes6Profile::new();
    let out = w.apply(parse(&p, asker, 0x4600, &search_body(2, "player2")).unwrap());
    let got = wire(&p, &out.effects, asker);
    assert_eq!(ids_of(&got), vec![0x4601, 0x4602, 0x4603]);
    assert_eq!(got[1].1[54], 0xff, "not in a lobby");
    assert_eq!(&got[1].1[52..54], &[0, 0], "server id 0: logged out");
}

#[test]
fn a_pes5_search_uses_the_client_s_89_byte_record() {
    use pes_era_fixedbinary::pes5::SEARCH_HIT_LEN;
    let mut w = world_for(Title::Pes5);
    let asker = arrive(&mut w, Title::Pes5, 1);
    arrive(&mut w, Title::Pes5, 2);
    let p = Pes5Profile::new();
    let out = w.apply(parse(&p, asker, 0x4600, &search_body(2, "player2")).unwrap());
    let got = wire(&p, &out.effects, asker);
    assert_eq!(ids_of(&got), vec![0x4601, 0x4602, 0x4603]);
    let hit = &got[1].1;
    assert_eq!(SEARCH_HIT_LEN, 89, "READ: 0x83b8c0");
    assert_eq!(hit.len(), 89);
    assert_eq!(&hit[0..4], &2i32.to_be_bytes());
    assert_eq!(&hit[4..11], b"player2");
    assert_eq!(&hit[22..27], b"Lobby");
    assert_eq!(hit[54], 0, "the lobby's index");
    // READ, 0x4a7140: the lobby is shown only when this byte is 2; at 0 the
    // result dialog read "Logout" for a player sitting in Lobby 1 (seen on a
    // retail client, 2026-10-06).
    assert_eq!(hit[87], 2, "an online player's state");
    // READ, 0x4796d0: a server id of 0 is "Logout"; the main entry's is 2.
    assert_eq!(&hit[20..22], &2u16.to_be_bytes());
    assert_eq!(hit[88], 0);
}

#[test]
fn a_pes5_challenge_shows_the_challenger_s_rank() {
    let (mut w, owner, guest) = pes5_room();
    pick_and_ready(&mut w, owner, guest);
    w.apply(Command::ReportGoal {
        conn: owner,
        side: pes_world::model::Side::Home,
    });
    w.apply(Command::ReportMatchExit {
        conn: owner,
        abnormal: false,
    });
    w.apply(Command::ReportMatchExit {
        conn: guest,
        abnormal: false,
    });
    w.apply(Command::LeaveRoom { conn: guest });
    let out = w.apply(Command::Challenge {
        conn: guest,
        room: RoomId(1),
        ping: 0,
        password: None,
    });
    let rank = to(&out.effects, owner)
        .into_iter()
        .find_map(|m| match m {
            Message::ChallengeReceived { challenger, .. } => Some(challenger.rank),
            _ => None,
        })
        .expect("the owner is challenged");
    // Left at 0 the client's challenge dialog showed "-" (retail client,
    // 2026-10-06).
    assert_eq!(rank, 2, "the loser ranks second");
}

// --- 11. Rank and recent teams after a `0x4100` lobby profile select ----------

#[test]
fn a_lobby_profile_select_carries_rank_and_recent_teams() {
    use pes_world::model::Side;
    let (mut w, owner, guest) = pes5_room();
    pick_and_ready(&mut w, owner, guest);
    w.apply(Command::ReportGoal {
        conn: owner,
        side: Side::Home,
    });
    w.apply(Command::ReportMatchExit {
        conn: owner,
        abnormal: false,
    });
    w.apply(Command::ReportMatchExit {
        conn: guest,
        abnormal: false,
    });

    let out = w.apply(Command::SelectProfileSlot {
        conn: owner,
        slot: 0,
    });
    let selected = to(&out.effects, owner)
        .into_iter()
        .find_map(|m| match m {
            Message::LobbyProfileSelected(p) => Some(*p),
            _ => None,
        })
        .expect("0x4100 is answered");
    assert_eq!(selected.rank, 1, "the winner ranks first");
    assert_eq!(selected.recent_teams, vec![10], "the team just played");

    // PES5's 0x4103: rank is the record's last i32 (offset 53, inferred).
    let p = Pes5Profile::new();
    let got = wire(&p, &out.effects, owner);
    let (_, detail) = got.iter().find(|(id, _)| *id == 0x4103).expect("0x4103");
    assert_eq!(&detail[4 + 53..4 + 57], &1i32.to_be_bytes());

    // PES6's 0x4103: rank at record offset 390, recent teams at 408, newest
    // first, `ffff` padded.
    let six = render(
        &Pes6Profile::new(),
        &Message::LobbyProfileSelected(Box::new(selected)),
    );
    let (_, detail) = six.iter().find(|(id, _)| *id == 0x4103).expect("0x4103");
    let r = &detail[4..];
    assert_eq!(&r[390..394], &1i32.to_be_bytes());
    assert_eq!(&r[408..410], &10u16.to_be_bytes());
    assert_eq!(&r[410..412], &[0xff, 0xff]);
}

// --- 15. Roster mismatch: refusal body, SYSTEM line, per-lobby switch --------

/// A PES6 player logged in with `roster`, seated in the lobby.
fn arrive_with_roster(w: &mut World, n: i32, roster: [u8; 16]) -> ConnId {
    let conn = ConnId(n as u64);
    w.apply(Command::Connected {
        conn,
        title: Title::Pes6,
    });
    w.apply(Command::AuthenticatedWithRoster {
        conn,
        account: Account {
            id: UserId(n as u32),
            display_name: Name::new(format!("user{n}")),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        roster,
    });
    w.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(n as u32),
            display_name: Name::new(format!("user{n}")),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![player(n)],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n),
    });
    w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    conn
}

fn roster_room(check_lobby: bool) -> (World, ConnId, ConnId) {
    let mut w = world_for(Title::Pes6);
    w.set_roster_comparison(true);
    w.set_lobby_flags(
        LobbyId(1),
        pes_world::world::LobbyFlags {
            check_roster_hash: check_lobby,
            show_matches: true,
            quiet_in_match: false,
            continents: 0,
            ranked: true,
        },
    );
    let host = arrive_with_roster(&mut w, 1, [1; 16]);
    let guest = arrive_with_roster(&mut w, 2, [2; 16]);
    w.apply(Command::CreateRoom {
        conn: host,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: guest,
        room: RoomId(1),
        password: None,
    });
    let p = Pes6Profile::new();
    w.apply(parse(&p, host, 0x4363, &[1]).expect("0x4363 parses"));
    (w, host, guest)
}

#[test]
fn a_roster_mismatch_is_refused_in_six_bytes_and_explained_to_the_room() {
    let (mut w, host, guest) = roster_room(true);
    let p = Pes6Profile::new();
    let out = w.apply(parse(&p, guest, 0x4363, &[1]).unwrap());
    let to_guest = wire(&p, &out.effects, guest);
    assert!(
        to_guest.contains(&(0x4364, vec![0, 0, 0, 1, 1, 0xff])),
        "READ 0xb717c0: status, u8, u8; {:x?}",
        ids_of(&to_guest)
    );
    let line = |packets: &[(u16, Vec<u8>)]| {
        packets
            .iter()
            .find(|(id, _)| *id == 0x4402)
            .map(|(_, b)| b.clone())
    };
    let to_host = wire(&p, &out.effects, host);
    let body = line(&to_host).expect("the room hears why");
    assert_eq!(&body[0..2], &[0x01, 0x08], "room scope");
    assert_eq!(&body[2..6], &[0; 4]);
    assert_eq!(&body[6..10], &[0; 4], "from profile 0");
    assert_eq!(&body[10..16], b"SYSTEM");
    let text = String::from_utf8_lossy(&body[58..])
        .trim_end_matches('\0')
        .to_string();
    assert_eq!(
        text,
        "Roster mismatch: player1 vs player2. Player player2 cannot participate."
    );
    assert!(line(&to_guest).is_some(), "the refused player sees it too");
}

#[test]
fn a_lobby_that_does_not_check_rosters_lets_the_player_take_part() {
    let (mut w, _host, guest) = roster_room(false);
    let p = Pes6Profile::new();
    let out = w.apply(parse(&p, guest, 0x4363, &[1]).unwrap());
    let to_guest = wire(&p, &out.effects, guest);
    let (_, ack) = to_guest
        .iter()
        .find(|(id, _)| *id == 0x4364)
        .expect("0x4364");
    assert_eq!(&ack[0..4], &[0; 4], "accepted");
}

// --- 16. `0x4380` lockout --------------------------------------------------------

#[test]
fn a_player_the_owner_cancelled_cannot_take_part_again_for_ten_seconds() {
    let mut w = world_for(Title::Pes6);
    w.set_now(1000);
    let host = arrive(&mut w, Title::Pes6, 1);
    let guest = arrive(&mut w, Title::Pes6, 2);
    w.apply(Command::CreateRoom {
        conn: host,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: guest,
        room: RoomId(1),
        password: None,
    });
    let p = Pes6Profile::new();
    w.apply(parse(&p, guest, 0x4363, &[1]).unwrap());
    w.apply(parse(&p, host, 0x4380, &2i32.to_be_bytes()).expect("0x4380 parses"));

    w.set_now(1009);
    let out = w.apply(parse(&p, guest, 0x4363, &[1]).unwrap());
    let to_guest = wire(&p, &out.effects, guest);
    assert!(
        to_guest.contains(&(0x4364, vec![0xff, 0xff, 0xfd, 0xb6, 1, 0xff])),
        "{:x?}",
        ids_of(&to_guest)
    );
    assert!(
        ids_of(&wire(&p, &out.effects, host)).contains(&0x4365),
        "the room still hears who takes part"
    );

    w.set_now(1010);
    let out = w.apply(parse(&p, guest, 0x4363, &[1]).unwrap());
    let (_, ack) = wire(&p, &out.effects, guest)
        .into_iter()
        .find(|(id, _)| *id == 0x4364)
        .unwrap();
    assert_eq!(&ack[..4], &[0; 4], "ten seconds later it is accepted");
}

#[test]
fn entering_a_room_clears_the_lockout() {
    let mut w = world_for(Title::Pes6);
    w.set_now(1000);
    let host = arrive(&mut w, Title::Pes6, 1);
    let guest = arrive(&mut w, Title::Pes6, 2);
    w.apply(Command::CreateRoom {
        conn: host,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: guest,
        room: RoomId(1),
        password: None,
    });
    let p = Pes6Profile::new();
    w.apply(parse(&p, guest, 0x4363, &[1]).unwrap());
    w.apply(parse(&p, host, 0x4380, &2i32.to_be_bytes()).unwrap());
    w.apply(parse(&p, guest, 0x432a, &[]).unwrap());
    w.apply(Command::JoinRoom {
        conn: guest,
        room: RoomId(1),
        password: None,
    });
    let out = w.apply(parse(&p, guest, 0x4363, &[1]).unwrap());
    let (_, ack) = wire(&p, &out.effects, guest)
        .into_iter()
        .find(|(id, _)| *id == 0x4364)
        .unwrap();
    assert_eq!(&ack[..4], &[0; 4]);
}

// --- 19. Cups with medals ------------------------------------------------------------

#[test]
fn a_cup_final_played_in_a_room_awards_medals_on_the_profile_record() {
    use pes_world::command::Event;
    use pes_world::cup::{CupAction, CupKind, CupStatus};
    use pes_world::model::Side;
    let (mut w, owner, guest) = pes5_room();
    let saved = |out: &pes_world::Outcome| {
        out.events
            .iter()
            .filter_map(|e| match e {
                Event::CupSaved { cup } => Some(cup.status),
                _ => None,
            })
            .next_back()
    };
    let out = w.apply(Command::AdminCup {
        action: CupAction::Create {
            name: "Spring".into(),
            kind: CupKind::WinnersCup,
        },
    });
    assert_eq!(saved(&out), Some(CupStatus::Open));
    w.apply(Command::AdminCup {
        action: CupAction::Enter {
            cup: 1,
            profile: ProfileId(1),
        },
    });
    w.apply(Command::AdminCup {
        action: CupAction::Enter {
            cup: 1,
            profile: ProfileId(2),
        },
    });
    assert_eq!(
        saved(&w.apply(Command::AdminCup {
            action: CupAction::Activate { cup: 1 }
        })),
        Some(CupStatus::Active)
    );

    // The final: the guest wins it in the room.
    pick_and_ready(&mut w, owner, guest);
    w.apply(Command::ReportGoal {
        conn: guest,
        side: Side::Away,
    });
    w.apply(Command::ReportMatchExit {
        conn: owner,
        abnormal: false,
    });
    let out = w.apply(Command::ReportMatchExit {
        conn: guest,
        abnormal: false,
    });
    assert_eq!(
        saved(&out),
        Some(CupStatus::Finished),
        "the recorded match decided the final"
    );

    // PES6's profile record carries the winners' cup gold at 400 and silver at 402.
    let shown = |w: &mut World, conn: ConnId| {
        to(
            &w.apply(Command::SelectProfileSlot { conn, slot: 0 })
                .effects,
            conn,
        )
        .into_iter()
        .find_map(|m| match m {
            Message::LobbyProfileSelected(p) => Some(*p),
            _ => None,
        })
        .unwrap()
    };
    let gold = shown(&mut w, guest);
    let silver = shown(&mut w, owner);
    let record = |p: Profile| {
        let got = render(
            &Pes6Profile::new(),
            &Message::LobbyProfileSelected(Box::new(p)),
        );
        got.into_iter().find(|(id, _)| *id == 0x4103).unwrap().1[4..].to_vec()
    };
    let (g, s) = (record(gold), record(silver));
    assert_eq!(
        (&g[394..398], &g[400..404]),
        (&[0u8, 0, 0, 0][..], &[0u8, 1, 0, 0][..])
    );
    assert_eq!(
        (&s[394..398], &s[400..404]),
        (&[0u8, 0, 0, 0][..], &[0u8, 0, 0, 1][..])
    );

    // Deleting the cup takes its medals with it.
    let out = w.apply(Command::AdminCup {
        action: CupAction::Delete { cup: 1 },
    });
    assert!(out
        .events
        .iter()
        .any(|e| matches!(e, Event::CupDeleted { cup: 1 })));
    assert!(w.cups().is_empty());
    assert_eq!(&record(shown(&mut w, guest))[400..404], &[0u8, 0, 0, 0][..]);
    let again = w.apply(Command::AdminCup {
        action: CupAction::Delete { cup: 1 },
    });
    assert!(again.events.is_empty(), "no such cup any more");
}

// --- 20. Seasons for fixed-binary titles ------------------------------------------

#[test]
fn closing_a_season_places_the_players_and_starts_their_counts_again() {
    use pes_world::command::Event;
    use pes_world::model::Side;
    let (mut w, owner, guest) = pes5_room();
    pick_and_ready(&mut w, owner, guest);
    w.apply(Command::ReportGoal {
        conn: owner,
        side: Side::Home,
    });
    w.apply(Command::ReportMatchExit {
        conn: owner,
        abnormal: false,
    });
    w.apply(Command::ReportMatchExit {
        conn: guest,
        abnormal: false,
    });
    let out = w.apply(Command::CloseSeason);
    let (season, rows) = out
        .events
        .iter()
        .find_map(|e| match e {
            Event::SeasonClosed { season, rows, .. } => Some((*season, rows.clone())),
            _ => None,
        })
        .expect("the season closes");
    assert_eq!(season, 1);
    assert_eq!(
        rows.iter()
            .map(|r| (r.profile.get(), r.position, r.won))
            .collect::<Vec<_>>(),
        vec![(1, 1, 1), (2, 2, 0)]
    );
    // The next profile detail counts this season only.
    let got = to(
        &w.apply(Command::GetProfileDetail {
            conn: owner,
            profile: ProfileId(1),
        })
        .effects,
        owner,
    );
    let Some(Message::ProfileDetail(p)) = got
        .into_iter()
        .find(|m| matches!(m, Message::ProfileDetail(_)))
    else {
        panic!()
    };
    assert_eq!(p.stats.won, 0);
    assert_eq!(p.stats.best_win_streak, 1, "streaks kept");
}

// --- 21. Observed peer address option ----------------------------------------------

fn lobby_select_from(lan: &str, port: u16) -> Vec<u8> {
    let mut body = vec![0u8; 39];
    body[1..1 + lan.len()].copy_from_slice(lan.as_bytes());
    body[17..19].copy_from_slice(&port.to_be_bytes());
    body
}

fn reported_primary(command: Option<Command>) -> (String, u16) {
    match command {
        Some(Command::JoinLobbyReportingAddresses { addresses, .. }) => {
            (addresses.primary.addr, addresses.primary.port)
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_observed_address_replaces_a_lan_one_only_when_asked() {
    let public: std::net::IpAddr = "203.0.113.5".parse().unwrap();
    let body = lobby_select_from("192.168.1.10", 5739);
    let six = Pes6Profile::new().with_source(public);
    assert_eq!(
        reported_primary(parse(&six, ConnId(1), 0x4202, &body)),
        ("192.168.1.10".into(), 5739),
        "off by default"
    );
    let six = six.with_observed_address(true);
    assert_eq!(
        reported_primary(parse(&six, ConnId(1), 0x4202, &body)),
        ("203.0.113.5".into(), 5739),
        "the port is kept"
    );
    let five = Pes5Profile::new()
        .with_source(public)
        .with_observed_address(true);
    assert_eq!(
        reported_primary(parse(&five, ConnId(1), 0x4202, &body)),
        ("203.0.113.5".into(), 5739)
    );
    // A server on the player's own LAN sees a private address; the client's
    // own report then stands.
    let lan = Pes6Profile::new()
        .with_source("192.168.1.10".parse().unwrap())
        .with_observed_address(true);
    let body = lobby_select_from("198.51.100.7", 5739);
    assert_eq!(
        reported_primary(parse(&lan, ConnId(1), 0x4202, &body)).0,
        "198.51.100.7"
    );
}

// --- 23. PES5 recording rule and disconnect start -----------------------------

fn pes5_exit(w: &mut World, conn: ConnId, side: u8, kind: u8) -> pes_world::Outcome {
    let p = Pes5Profile::new();
    let cmd = parse(&p, conn, 0x4370, &[side, kind]).expect("0x4370 parses");
    w.apply(cmd)
}

fn recorded(out: &pes_world::Outcome) -> bool {
    use pes_world::command::Event;
    out.events
        .iter()
        .any(|e| matches!(e, Event::MatchCompleted { .. }))
}

/// A room match played to full time (OBSERVED 2026-10-14, two retail
/// clients): leaving the result screen, each client sent `0x4370` with its
/// side and 1, then again with 0. It was discarded as a mutual disconnect
/// while 1 was read as one. It is recorded once, under either policy.
#[test]
fn a_pes5_full_time_exit_sequence_is_recorded_once_under_either_policy() {
    use pes_world::model::DisconnectPolicy;
    for policy in [DisconnectPolicy::default(), DisconnectPolicy::Discard] {
        let (mut w, owner, guest) = pes5_room();
        w.set_disconnect_policy(policy);
        pick_and_ready(&mut w, owner, guest);
        let mut records = 0;
        for (conn, side, kind) in [(owner, 0, 1), (guest, 1, 1), (owner, 0, 0), (guest, 1, 0)] {
            let out = pes5_exit(&mut w, conn, side, kind);
            assert!(
                ids_of(&wire(&Pes5Profile::new(), &out.effects, conn)).contains(&0x4371),
                "every report is answered"
            );
            records += usize::from(recorded(&out));
        }
        assert_eq!(records, 1, "{policy:?}");
    }
}

#[test]
fn a_pes5_drop_after_both_team_picks_counts_a_disconnect() {
    use pes_world::command::Event;
    let (mut w, owner, guest) = pes5_room();
    let p = Pes5Profile::new();
    for (conn, team) in [(owner, 10u16), (guest, 20)] {
        w.apply(parse(&p, conn, 0x4366, &team.to_be_bytes()).unwrap());
    }
    let out = w.apply(Command::Disconnected { conn: guest });
    assert!(
        out.events
            .iter()
            .any(|e| matches!(e, Event::MatchAbandoned { by, .. } if *by == ProfileId(2))),
        "{:?}",
        out.events
    );

    // One pick only: nothing is charged.
    let (mut w, owner, guest) = pes5_room();
    w.apply(parse(&p, owner, 0x4366, &10u16.to_be_bytes()).unwrap());
    let out = w.apply(Command::Disconnected { conn: guest });
    assert!(!out
        .events
        .iter()
        .any(|e| matches!(e, Event::MatchAbandoned { .. })));
}

// --- 24. Chat history completeness --------------------------------------------

fn chat(w: &mut World, p: &Pes6Profile, conn: ConnId, scope: [u8; 2], target: i32, text: &str) {
    let mut body = vec![scope[0], scope[1], 9, 9, 9, 9];
    body.extend_from_slice(&target.to_be_bytes());
    body.extend_from_slice(text.as_bytes());
    body.push(0);
    let cmd = parse(p, conn, 0x4400, &body).expect("0x4400 parses");
    w.apply(cmd);
}

/// Chat texts on the wire, the daily date line (item 25) left out.
fn replayed_texts(packets: &[(u16, Vec<u8>)]) -> Vec<String> {
    chat_texts(packets)
        .into_iter()
        .filter(|t| !t.starts_with("Date: "))
        .collect()
}

fn chat_texts(packets: &[(u16, Vec<u8>)]) -> Vec<String> {
    packets
        .iter()
        .filter(|(id, _)| *id == 0x4402)
        .map(|(_, b)| String::from_utf8_lossy(&b[58..b.len() - 2]).into_owned())
        .collect()
}

#[test]
fn history_replays_three_seconds_after_the_lobby_select_with_private_lines_to_their_two() {
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    w.set_now(1000);
    w.apply(Command::Tick);
    let a = arrive(&mut w, Title::Pes6, 1);
    let b = arrive(&mut w, Title::Pes6, 2);
    let c = arrive(&mut w, Title::Pes6, 3);
    chat(&mut w, &p, a, [0, 1], 0, "hello lobby");
    chat(&mut w, &p, a, [0, 2], 2, "psst b");

    // Newcomers: one who was sent the private line, one who was not.
    w.apply(Command::LeaveLobby { conn: b });
    w.apply(Command::JoinLobby {
        conn: b,
        lobby: LobbyId(1),
    });
    w.apply(Command::LeaveLobby { conn: c });
    w.apply(Command::JoinLobby {
        conn: c,
        lobby: LobbyId(1),
    });
    w.set_now(1002);
    let early = w.apply(Command::Tick);
    assert!(
        replayed_texts(&wire(&p, &early.effects, b)).is_empty(),
        "not before three seconds"
    );
    w.set_now(1003);
    let out = w.apply(Command::Tick);
    assert_eq!(
        replayed_texts(&wire(&p, &out.effects, b)),
        vec!["hello lobby", "psst b"]
    );
    assert_eq!(
        replayed_texts(&wire(&p, &out.effects, c)),
        vec!["hello lobby"]
    );
    // The private line keeps the bytes its request carried; the lobby line
    // goes out on the lobby scope with zeros.
    let b_lines: Vec<_> = wire(&p, &out.effects, b)
        .into_iter()
        .filter(|(id, b)| *id == 0x4402 && !b[58..].starts_with(b"Date: "))
        .collect();
    assert_eq!(&b_lines[0].1[..6], &[0, 1, 0, 0, 0, 0]);
    assert_eq!(&b_lines[1].1[..6], &[0, 2, 9, 9, 9, 9]);
    // Once only.
    w.set_now(1004);
    assert!(replayed_texts(&wire(&p, &w.apply(Command::Tick).effects, b)).is_empty());
}

#[test]
fn history_keeps_fifty_lines_and_drops_lines_older_than_five_days() {
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    w.set_now(1000);
    w.apply(Command::Tick);
    let a = arrive(&mut w, Title::Pes6, 1);
    for i in 0..60 {
        chat(&mut w, &p, a, [0, 1], 0, &format!("line {i}"));
    }
    let b = arrive(&mut w, Title::Pes6, 2);
    w.set_now(1003);
    let texts = chat_texts(&wire(&p, &w.apply(Command::Tick).effects, b));
    assert_eq!(texts.len(), 50);
    assert_eq!(texts[0], "line 10");

    // Six days on, the daily job has dropped them all.
    w.set_now(6 * 86_400 + 1000);
    w.apply(Command::Tick);
    let c = arrive(&mut w, Title::Pes6, 3);
    w.set_now(6 * 86_400 + 1003);
    assert!(replayed_texts(&wire(&p, &w.apply(Command::Tick).effects, c)).is_empty());
}

#[test]
fn leaving_a_room_others_stay_in_replays_the_history() {
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    w.set_now(100);
    let a = arrive(&mut w, Title::Pes6, 1);
    let b = arrive(&mut w, Title::Pes6, 2);
    w.set_now(110);
    w.apply(Command::Tick);
    chat(&mut w, &p, a, [0, 1], 0, "while you were away");
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });
    w.apply(Command::Tick);
    w.apply(Command::LeaveRoom { conn: b });
    w.set_now(113);
    let out = w.apply(Command::Tick);
    assert_eq!(
        replayed_texts(&wire(&p, &out.effects, b)),
        vec!["while you were away"]
    );
}

// --- 25. Daily date line --------------------------------------------------------

#[test]
fn the_date_goes_to_every_lobby_at_start_and_at_one_second_past_midnight() {
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    // 2026-10-04 23:00:00 UTC.
    w.set_now(1_791_154_800);
    let a = arrive(&mut w, Title::Pes6, 1);
    let start = w.apply(Command::Tick);
    assert_eq!(
        chat_texts(&wire(&p, &start.effects, a)),
        vec!["Date: Sun Oct  4 23:00:00 2026 UTC"]
    );
    let (_, body) = wire(&p, &start.effects, a)
        .into_iter()
        .find(|(id, _)| *id == 0x4402)
        .unwrap();
    assert_eq!(
        &body[..10],
        &[0, 1, 0, 0, 0, 0, 0, 0, 0, 0],
        "lobby scope, zeros, profile id 0"
    );
    assert_eq!(&body[10..16], b"SYSTEM");

    // The arrival's history replay, out of the way.
    w.set_now(1_791_154_803);
    w.apply(Command::Tick);
    w.set_now(1_791_158_400);
    assert!(
        chat_texts(&wire(&p, &w.apply(Command::Tick).effects, a)).is_empty(),
        "midnight itself"
    );
    w.set_now(1_791_158_401);
    assert_eq!(
        chat_texts(&wire(&p, &w.apply(Command::Tick).effects, a)),
        vec!["Date: Mon Oct  5 00:00:01 2026 UTC"]
    );
    // Kept: a newcomer is shown both lines.
    let b = arrive(&mut w, Title::Pes6, 2);
    w.set_now(1_791_158_404);
    assert_eq!(
        chat_texts(&wire(&p, &w.apply(Command::Tick).effects, b)).len(),
        2
    );
}

// --- 27. Maintenance mode --------------------------------------------------------

#[test]
fn maintenance_refuses_rooms_and_disconnects_players_after_their_match() {
    use pes_world::command::Effect;
    // PES6: no room is opened or joined.
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    let a = arrive(&mut w, Title::Pes6, 1);
    w.set_maintenance(true);
    let out = w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    let (_, body) = wire(&p, &out.effects, a)
        .into_iter()
        .find(|(id, _)| *id == 0x4311)
        .expect("0x4311");
    assert_ne!(&body[..4], &[0; 4], "refused");

    // PES5: a match already under way is recorded, then its players go.
    let (mut w, owner, guest) = pes5_room();
    pick_and_ready(&mut w, owner, guest);
    w.set_maintenance(true);
    let p5 = Pes5Profile::new();
    let out = w.apply(parse(&p5, owner, 0x4320, &1i32.to_be_bytes()).unwrap_or(
        Command::Challenge {
            conn: owner,
            room: RoomId(1),
            ping: 0,
            password: None,
        },
    ));
    assert!(
        ids_of(&wire(&p5, &out.effects, owner)).contains(&0x4321),
        "a challenge is refused"
    );
    pes5_exit(&mut w, owner, 0, 0);
    assert!(recorded(&pes5_exit(&mut w, guest, 1, 0)));
    let tick = w.apply(Command::Tick);
    let gone: Vec<ConnId> = tick
        .effects
        .iter()
        .filter_map(|e| {
            if let Effect::Disconnect { conn } = e {
                Some(*conn)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(gone, vec![owner, guest]);
}

// --- 28. In-game admin commands and empty lines ---------------------------------

fn lobby_line(w: &mut World, conn: ConnId, text: &str) -> pes_world::Outcome {
    let p = Pes6Profile::new();
    let mut body = vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
    body.extend_from_slice(text.as_bytes());
    body.push(0);
    let cmd = parse(&p, conn, 0x4400, &body).expect("0x4400 parses");
    w.apply(cmd)
}

#[test]
fn admin_hash_commands_are_answered_to_the_admin_and_never_relayed() {
    use pes_world::command::{Effect, Event};
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    let admin = arrive(&mut w, Title::Pes6, 1);
    let other = arrive(&mut w, Title::Pes6, 2);
    w.apply(Command::SetAdmins {
        accounts: vec![UserId(1)],
    });
    w.apply(Command::PeerAddress {
        conn: other,
        address: "198.51.100.4".parse().unwrap(),
        continent: None,
    });

    let out = lobby_line(&mut w, admin, "#getusername PLAYER2");
    assert_eq!(
        chat_texts(&wire(&p, &out.effects, admin)),
        vec!["PLAYER2 is user2"]
    );
    assert!(wire(&p, &out.effects, other).is_empty(), "not relayed");
    let (_, body) = wire(&p, &out.effects, admin).into_iter().next().unwrap();
    assert_eq!(&body[..2], &[0, 2], "a private line");

    let out = lobby_line(&mut w, admin, "#getipaddress player2");
    assert_eq!(
        chat_texts(&wire(&p, &out.effects, admin)),
        vec!["player2 ip: 198.51.100.4"]
    );

    let out = lobby_line(&mut w, admin, "#supersay hello all");
    let heard = wire(&p, &out.effects, other);
    assert_eq!(chat_texts(&heard), vec!["hello all", "hello all"]);
    assert_eq!(
        (&heard[0].1[..2], &heard[1].1[..2]),
        (&[0u8, 2][..], &[0u8, 1][..])
    );

    let out = lobby_line(&mut w, admin, "#shutdown 23:30");
    assert!(out
        .events
        .contains(&Event::ShutdownRequested { at: "23:30".into() }));

    let out = lobby_line(&mut w, admin, "#kick player2");
    assert!(out
        .effects
        .iter()
        .any(|e| matches!(e, Effect::Disconnect { conn } if *conn == other)));
}

#[test]
fn a_non_admin_hash_line_is_chat_and_an_empty_line_is_dropped() {
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    let a = arrive(&mut w, Title::Pes6, 1);
    let b = arrive(&mut w, Title::Pes6, 2);
    let out = lobby_line(&mut w, a, "#kick player2");
    assert_eq!(
        chat_texts(&wire(&p, &out.effects, b)),
        vec!["#kick player2"]
    );
    assert!(!out
        .effects
        .iter()
        .any(|e| matches!(e, Effect::Disconnect { .. })));

    let out = lobby_line(&mut w, a, "   ");
    assert!(out.effects.is_empty());
    let out = w.apply(Command::Chat {
        conn: a,
        text: " ".into(),
    });
    assert!(out.effects.is_empty());
    w.set_relay_empty_chat(true);
    let out = lobby_line(&mut w, a, "   ");
    assert_eq!(chat_texts(&wire(&p, &out.effects, b)), vec!["   "]);
    w.set_swallow_commands(true);
    let out = lobby_line(&mut w, a, "#kick player2");
    assert!(chat_texts(&wire(&p, &out.effects, b)).is_empty());
    let out = lobby_line(&mut w, a, "!hello");
    assert!(chat_texts(&wire(&p, &out.effects, b)).is_empty());
}

// --- 29. Rank ties and title pools -----------------------------------------------

fn shown_rank(w: &mut World, conn: ConnId) -> u32 {
    let out = w.apply(Command::SelectProfileSlot { conn, slot: 0 });
    to(&out.effects, conn)
        .into_iter()
        .find_map(|m| match m {
            Message::LobbyProfileSelected(p) => Some(p.rank),
            _ => None,
        })
        .expect("0x4100 is answered")
}

#[test]
fn under_points_ties_equal_points_share_a_rank_whatever_the_play_time() {
    use pes_world::records::{PlayerStats, RankTies, RankingRules};
    let mut w = world_for(Title::Pes6);
    let a = arrive(&mut w, Title::Pes6, 1);
    let b = arrive(&mut w, Title::Pes6, 2);
    let c = arrive(&mut w, Title::Pes6, 3);
    let won = |secs| PlayerStats {
        played: 1,
        won: 1,
        play_seconds: secs,
        ..Default::default()
    };
    w.records_mut()
        .restore_titles([1, 2, 3].map(|n| (ProfileId(n), "pes6".to_string())));
    w.records_mut()
        .restore_stats([(ProfileId(1), won(600)), (ProfileId(2), won(300))]);
    assert_eq!(
        (shown_rank(&mut w, a), shown_rank(&mut w, b)),
        (1, 2),
        "the default needs equal play time too"
    );
    assert_eq!(
        shown_rank(&mut w, c),
        0,
        "and ranks only players with a match"
    );

    w.set_ranking_rules(RankingRules {
        ties: RankTies::Points,
        ..Default::default()
    });
    assert_eq!((shown_rank(&mut w, a), shown_rank(&mut w, b)), (1, 1));
    assert_eq!(shown_rank(&mut w, c), 3, "everyone is ranked: 1, 1, 3");
}

#[test]
fn we9_and_we9le_are_ranked_with_pes5() {
    use pes_world::records::ranking_pool;
    assert_eq!(ranking_pool("we9"), "pes5");
    assert_eq!(ranking_pool("we9le"), "pes5");
    assert_eq!(ranking_pool("pes5"), "pes5");
}

// --- 30. PES5 game language byte ------------------------------------------------

#[test]
fn a_challenge_between_two_game_languages_is_refused_when_asked() {
    let p = Pes5Profile::new();
    let setup = |compare: bool| {
        let mut w = world_for(Title::Pes5);
        w.set_language_comparison(compare);
        let owner = arrive(&mut w, Title::Pes5, 1);
        let guest = arrive(&mut w, Title::Pes5, 2);
        w.apply(parse(&p, owner, 0x4200, &[1]).expect("0x4200 parses"));
        w.apply(parse(&p, guest, 0x4200, &[3]).expect("0x4200 parses"));
        w.apply(Command::CreateRoom {
            conn: owner,
            name: "r".into(),
            password: None,
            capacity: None,
        });
        let out = w.apply(Command::Challenge {
            conn: guest,
            room: RoomId(1),
            ping: 0,
            password: None,
        });
        wire(&p, &out.effects, guest)
    };
    assert!(
        setup(true).contains(&(0x4321, vec![0, 0, 0, 1])),
        "refused with 00000001"
    );
    assert!(
        !setup(false).contains(&(0x4321, vec![0, 0, 0, 1])),
        "off by default"
    );
}

// --- 31. PES5 `0x4364` from any occupant -----------------------------------------

#[test]
fn a_pes5_match_time_from_a_guest_is_applied_when_the_rule_says_so() {
    use pes_world::world::RoomRules;
    let p = Pes5Profile::new();
    let (mut w, owner, guest) = pes5_room();
    let out = w.apply(parse(&p, guest, 0x4364, &[9]).expect("0x4364 parses"));
    let (_, body) = wire(&p, &out.effects, guest)
        .into_iter()
        .find(|(id, _)| *id == 0x4365)
        .expect("answered");
    assert_ne!(body, vec![0; 4], "refused by default");

    w.set_room_rules(RoomRules {
        match_time_from_anyone: true,
        ..Default::default()
    });
    let out = w.apply(parse(&p, guest, 0x4364, &[9]).unwrap());
    assert!(wire(&p, &out.effects, guest).contains(&(0x4365, vec![0; 4])));
    assert!(
        ids_of(&wire(&p, &out.effects, owner)).contains(&0x4306),
        "the room record goes out"
    );
}

// --- 32. Duplicate room names option ---------------------------------------------

#[test]
fn a_duplicate_room_name_is_refused_or_allowed_as_configured() {
    use pes_world::world::RoomRules;
    let p = Pes6Profile::new();
    let create = |rules: RoomRules| {
        let mut w = world_for(Title::Pes6);
        w.set_room_rules(rules);
        let a = arrive(&mut w, Title::Pes6, 1);
        let b = arrive(&mut w, Title::Pes6, 2);
        w.apply(Command::CreateRoom {
            conn: a,
            name: "same".into(),
            password: None,
            capacity: None,
        });
        let out = w.apply(Command::CreateRoom {
            conn: b,
            name: "same".into(),
            password: None,
            capacity: None,
        });
        // An accepted create is answered through the parked request as
        // `RoomJoined`; a refusal on `0x4311` directly.
        let joined = to(&out.effects, b)
            .iter()
            .any(|m| matches!(m, Message::RoomJoined { .. }));
        (
            joined,
            wire(&p, &out.effects, b)
                .into_iter()
                .find(|(id, _)| *id == 0x4311)
                .map(|(_, b)| b),
        )
    };
    assert_eq!(
        create(RoomRules::default()),
        (true, None),
        "PES6 allows it by default"
    );
    assert_eq!(
        create(RoomRules {
            unique_names: Some(true),
            ..Default::default()
        }),
        (false, Some(vec![0xff, 0xff, 0xff, 0x10]))
    );
    // PES5's own rule refuses, and the option can allow it.
    let mut w = world_for(Title::Pes5);
    w.set_room_rules(RoomRules {
        unique_names: Some(false),
        ..Default::default()
    });
    let a = arrive(&mut w, Title::Pes5, 1);
    let b = arrive(&mut w, Title::Pes5, 2);
    w.apply(Command::CreateRoom {
        conn: a,
        name: "same".into(),
        password: None,
        capacity: None,
    });
    let out = w.apply(Command::CreateRoom {
        conn: b,
        name: "same".into(),
        password: None,
        capacity: None,
    });
    assert!(wire(&Pes5Profile::new(), &out.effects, b).contains(&(0x4311, vec![0; 4])));
}

// --- 33. `0x434c` on an implicit owner change -----------------------------------

#[test]
fn the_room_hears_its_new_owner_when_the_owner_leaves() {
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    let a = arrive(&mut w, Title::Pes6, 1);
    let b = arrive(&mut w, Title::Pes6, 2);
    let c = arrive(&mut w, Title::Pes6, 3);
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });
    w.apply(Command::JoinRoom {
        conn: c,
        room: RoomId(1),
        password: None,
    });
    let out = w.apply(Command::Disconnected { conn: a });
    for conn in [b, c] {
        assert!(
            wire(&p, &out.effects, conn).contains(&(0x434c, 2i32.to_be_bytes().to_vec())),
            "slot 0 is player 2"
        );
    }
    // A guest leaving moves nothing.
    let out = w.apply(Command::LeaveRoom { conn: c });
    assert!(!ids_of(&wire(&p, &out.effects, b)).contains(&0x434c));
}

// --- 34. `0x4345` replays stored settings ----------------------------------------

#[test]
fn asking_for_the_room_again_mid_match_replays_the_settings() {
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    let a = arrive(&mut w, Title::Pes6, 1);
    let b = arrive(&mut w, Title::Pes6, 2);
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });
    let settings: Vec<u8> = (1..=12).collect();
    w.apply(parse(&p, a, 0x436c, &settings).expect("0x436c parses"));

    // Idle: the address run alone.
    let idle = ids_of(&wire(
        &p,
        &w.apply(parse(&p, b, 0x4345, &[]).unwrap()).effects,
        b,
    ));
    assert!(!idle.contains(&0x436e), "{idle:x?}");

    w.apply(parse(&p, a, 0x4363, &[1]).unwrap());
    w.apply(parse(&p, b, 0x4363, &[1]).unwrap());
    w.apply(Command::StartMatch { conn: a });
    let got = wire(&p, &w.apply(parse(&p, b, 0x4345, &[]).unwrap()).effects, b);
    let ids = ids_of(&got);
    let end = ids
        .iter()
        .position(|id| *id == 0x4348)
        .expect("the address run");
    assert_eq!(got[end + 1], (0x436e, settings));
}

// --- 35. `0x4369` captains by slot -----------------------------------------------

fn sides_body(slots: [(i32, u8); 4]) -> Vec<u8> {
    let mut body = vec![0u8; 32];
    for (i, (profile, side)) in slots.iter().enumerate() {
        body[i * 8..i * 8 + 4].copy_from_slice(&profile.to_be_bytes());
        body[i * 8 + 4] = *side;
    }
    body
}

fn captains_after(slots: [(i32, u8); 4]) -> (Option<String>, Option<String>) {
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    let a = arrive(&mut w, Title::Pes6, 1);
    for n in 2..=4 {
        let c = arrive(&mut w, Title::Pes6, n);
        if n == 2 {
            w.apply(Command::CreateRoom {
                conn: a,
                name: "r".into(),
                password: None,
                capacity: None,
            });
        }
        w.apply(Command::JoinRoom {
            conn: c,
            room: RoomId(1),
            password: None,
        });
    }
    for conn in [ConnId(1), ConnId(2), ConnId(3), ConnId(4)] {
        w.apply(parse(&p, conn, 0x4363, &[1]).unwrap());
    }
    w.apply(Command::StartMatch { conn: a });
    w.apply(parse(&p, a, 0x4369, &sides_body(slots)).expect("0x4369 parses"));
    w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    let board = w.public_board();
    let room = &board[0].rooms[0];
    let game = room.game.as_ref().expect("a match is being set up");
    (game.home.first().cloned(), game.away.first().cloned())
}

#[test]
fn the_captains_are_slots_zero_and_one_by_position() {
    let named = |a: &str, b: &str| (Some(a.to_string()), Some(b.to_string()));
    assert_eq!(
        captains_after([(1, 0), (2, 1), (3, 0), (4, 1)]),
        named("player1", "player2")
    );
    // Both say home: the second is away.
    assert_eq!(
        captains_after([(1, 0), (2, 0), (3, 0), (4, 1)]),
        named("player1", "player2")
    );
    // An empty slot 0 does not promote slot 2 to captain: player 3 plays at
    // home, and the match has no home captain to record it under.
    let (home, away) = captains_after([(0, 0xff), (2, 1), (3, 0), (4, 1)]);
    assert_eq!(
        (home.as_deref(), away.as_deref()),
        (Some("player3"), Some("player2"))
    );
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    let a = arrive(&mut w, Title::Pes6, 1);
    let b = arrive(&mut w, Title::Pes6, 2);
    let c = arrive(&mut w, Title::Pes6, 3);
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });
    w.apply(Command::JoinRoom {
        conn: c,
        room: RoomId(1),
        password: None,
    });
    for conn in [a, b, c] {
        w.apply(parse(&p, conn, 0x4363, &[1]).unwrap());
    }
    w.apply(Command::StartMatch { conn: a });
    w.apply(
        parse(
            &p,
            a,
            0x4369,
            &sides_body([(0, 0xff), (2, 1), (3, 0), (0, 0xff)]),
        )
        .unwrap(),
    );
    w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    let out = w.apply(Command::EndMatch { conn: b });
    assert!(
        !out.events.iter().any(|e| matches!(e, pes_world::command::Event::MatchCompleted { home, .. } if *home == ProfileId(3))),
        "slot 2 was not made the home captain"
    );
}

// --- 36. `0x4203` lobby-full body ------------------------------------------------

#[test]
fn a_full_pes6_lobby_is_refused_with_fffffe09() {
    let p = Pes6Profile::new();
    let mut w = World::new(vec![LobbyConfig {
        id: LobbyId(1),
        name: "Lobby".into(),
        capacity: 1,
        max_rooms: 8,
        type_code: LOBBY_TYPE_DEFAULT,
        title: Title::Pes6,
    }]);
    arrive(&mut w, Title::Pes6, 1);
    let conn = ConnId(2);
    w.apply(Command::Connected {
        conn,
        title: Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(2),
            display_name: Name::new("u2"),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![player(2)],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(2),
    });
    let out = w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    assert!(wire(&p, &out.effects, conn).contains(&(0x4203, vec![0xff, 0xff, 0xfe, 0x09, 0x01])));
}

// --- 38. Friend list sync --------------------------------------------------------

#[test]
fn an_accepted_friend_is_pushed_on_0x4524_and_a_removed_one_on_0x4525() {
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    let a = arrive(&mut w, Title::Pes6, 1);
    let b = arrive(&mut w, Title::Pes6, 2);
    w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(2),
    });
    let out = w.apply(Command::RespondToFriendRequest {
        conn: b,
        accept: true,
    });
    let to_a = wire(&p, &out.effects, a);
    let (_, row) = to_a
        .iter()
        .find(|(id, _)| *id == 0x4524)
        .expect("0x4524 to the asker");
    assert_eq!(row.len(), 53);
    assert_eq!(&row[..5], &[0, 0, 0, 2, 0], "player 2, a friend");
    assert_eq!(&row[5..12], b"player2");
    assert!(
        ids_of(&wire(&p, &out.effects, b)).contains(&0x4524),
        "and to the one who accepted"
    );

    let out = w.apply(Command::RemoveFriend {
        conn: a,
        profile: ProfileId(2),
    });
    assert!(wire(&p, &out.effects, b).contains(&(0x4525, 1i32.to_be_bytes().to_vec())));
}

// --- 39. Lobby chat to players in a match ----------------------------------------

#[test]
fn a_quiet_lobby_keeps_lobby_chat_from_players_in_a_match() {
    use pes_world::model::Side;
    let p = Pes5Profile::new();
    for quiet in [false, true] {
        let (mut w, owner, guest) = pes5_room();
        w.set_lobby_flags(
            LobbyId(1),
            pes_world::world::LobbyFlags {
                quiet_in_match: quiet,
                ..Default::default()
            },
        );
        let other = arrive(&mut w, Title::Pes5, 3);
        pick_and_ready(&mut w, owner, guest);
        let out = w.apply(Command::Chat {
            conn: other,
            text: "hello".into(),
        });
        assert_eq!(
            !to(&out.effects, owner).is_empty(),
            !quiet,
            "quiet = {quiet}"
        );
        assert!(
            !to(&out.effects, other).is_empty(),
            "the sender still hears it"
        );
        // Their own room's record still reaches them.
        let out = w.apply(Command::ReportGoal {
            conn: owner,
            side: Side::Home,
        });
        assert!(
            ids_of(&wire(&p, &out.effects, guest)).contains(&0x4306),
            "quiet = {quiet}"
        );
    }
}

// --- 40. Whisper by name ---------------------------------------------------------

#[test]
fn a_private_line_with_no_target_whispers_by_name() {
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    let a = arrive(&mut w, Title::Pes6, 1);
    let b = arrive(&mut w, Title::Pes6, 2);
    let c = arrive(&mut w, Title::Pes6, 3);
    let mut body = vec![0, 2, 0, 0, 0, 0, 0, 0, 0, 0];
    body.extend_from_slice(b"/Player2 meet me in room 1\0");
    let out = w.apply(parse(&p, a, 0x4400, &body).unwrap());
    assert_eq!(
        chat_texts(&wire(&p, &out.effects, b)),
        vec!["meet me in room 1"]
    );
    assert_eq!(
        chat_texts(&wire(&p, &out.effects, a)),
        vec!["meet me in room 1"],
        "echoed"
    );
    assert!(wire(&p, &out.effects, c).is_empty());
}

// --- 41. Lag-out PIN arbitration -------------------------------------------------

fn pin_match() -> (World, ConnId, ConnId) {
    use pes_world::world::{LagPolicy, RoomRules};
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    w.set_now(5000);
    w.set_room_rules(RoomRules {
        lag_policy: LagPolicy::Pin,
        ..Default::default()
    });
    let a = arrive(&mut w, Title::Pes6, 1);
    let b = arrive(&mut w, Title::Pes6, 2);
    w.apply(Command::Tick);
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });
    for c in [a, b] {
        w.apply(parse(&p, c, 0x4363, &[1]).unwrap());
    }
    w.apply(Command::StartMatch { conn: a });
    w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    (w, a, b)
}

/// With `ignore_goals_between_periods`, a goal reported at half time is
/// answered and not counted; one in the second half counts.
#[test]
fn a_goal_between_periods_is_dropped_when_the_rule_asks() {
    use pes_world::world::RoomRules;
    let (mut w, a, _) = pin_match();
    w.set_room_rules(RoomRules {
        ignore_goals_between_periods: true,
        ..Default::default()
    });
    let score = |w: &World| w.room_board().first().map(|r| r.score.home);
    for (state, counted) in [(2, 0), (3, 1)] {
        w.apply(Command::ReportMatchState {
            conn: a,
            playing: true,
            state,
        });
        w.apply(Command::ReportGoal {
            conn: a,
            side: pes_world::model::Side::Home,
        });
        assert_eq!(score(&w), Some(counted), "state {state}");
    }
}

/// Send a lag-out from `conn` and read back the code it is given.
fn lag_and_read_pin(w: &mut World, conn: ConnId) -> String {
    let p = Pes6Profile::new();
    let out = w.apply(parse(&p, conn, 0x437b, &[]).expect("0x437b parses"));
    let lines = chat_texts(&wire(&p, &out.effects, conn));
    assert_eq!(lines[0], "Someone lagged out from the game!");
    assert!(
        lines[2].starts_with("If you want to validate the match please type !verify "),
        "{lines:?}"
    );
    lines[1]
        .strip_prefix("Your pin code: ")
        .expect("the code")
        .to_string()
}

fn room_line(w: &mut World, conn: ConnId, text: &str) -> Vec<String> {
    let p = Pes6Profile::new();
    let mut body = vec![0x01, 0x08, 0, 0, 0, 0, 0, 0, 0, 0];
    body.extend_from_slice(text.as_bytes());
    body.push(0);
    let out = w.apply(parse(&p, conn, 0x4400, &body).unwrap());
    chat_texts(&wire(&p, &out.effects, conn))
}

#[test]
fn one_verified_side_wins_three_nil_after_a_minute() {
    use pes_world::command::Event;
    let (mut w, a, b) = pin_match();
    let pin_a = lag_and_read_pin(&mut w, a);
    lag_and_read_pin(&mut w, b);
    assert_eq!(
        room_line(&mut w, a, "!verify 0000"),
        vec!["Incorrect pincode, read your priv msg again and retry."]
    );
    assert_eq!(
        room_line(&mut w, a, &format!("!verify {pin_a}")),
        vec!["Pincode correct, please wait..."]
    );
    assert_eq!(
        room_line(&mut w, a, &format!("!verify {pin_a}")),
        vec!["You already sent your verification pincode, no need to do that again."]
    );
    w.set_now(5059);
    assert!(!w
        .apply(Command::Tick)
        .events
        .iter()
        .any(|e| matches!(e, Event::MatchCompleted { .. })));
    w.set_now(5060);
    let out = w.apply(Command::Tick);
    let score = out.events.iter().find_map(|e| match e {
        Event::MatchCompleted { home, score, .. } => Some((*home, *score)),
        _ => None,
    });
    let (home, score) = score.expect("recorded");
    let a_won = if home == ProfileId(1) {
        score == (3, 0)
    } else {
        score == (0, 3)
    };
    assert!(a_won, "{score:?}");
    let p = Pes6Profile::new();
    assert!(chat_texts(&wire(&p, &out.effects, a))
        .contains(&"The opponents didn't verify the match, you won by 3 - 0.".to_string()));
    assert!(chat_texts(&wire(&p, &out.effects, b))
        .contains(&"You failed to verify the match, the opponent team won by 3 - 0.".to_string()));
}

#[test]
fn both_or_neither_verified_is_not_counted_and_a_dropout_counts_for_the_other_side() {
    use pes_world::command::Event;
    let (mut w, a, b) = pin_match();
    let (pa, pb) = (lag_and_read_pin(&mut w, a), lag_and_read_pin(&mut w, b));
    room_line(&mut w, a, &format!("!verify {pa}"));
    room_line(&mut w, b, &format!("!verify {pb}"));
    w.set_now(5060);
    let out = w.apply(Command::Tick);
    assert!(!out
        .events
        .iter()
        .any(|e| matches!(e, Event::MatchCompleted { .. })));
    assert!(chat_texts(&wire(&Pes6Profile::new(), &out.effects, a))
        .contains(&"Every team replied!, the lagged match will not count at all.".to_string()));

    // Nobody verifies, but B drops out: A wins.
    let (mut w, a, b) = pin_match();
    lag_and_read_pin(&mut w, a);
    lag_and_read_pin(&mut w, b);
    let out = w.apply(Command::Disconnected { conn: b });
    assert!(
        !out.events
            .iter()
            .any(|e| matches!(e, Event::MatchCompleted { .. })),
        "settled by the codes"
    );
    w.set_now(5060);
    let out = w.apply(Command::Tick);
    assert!(
        out.events
            .iter()
            .any(|e| matches!(e, Event::MatchAbandoned { by, .. } if *by == ProfileId(2))),
        "{:?}",
        out.events
    );

    // Outside a check, `!verify` is answered and never relayed.
    let (mut w, a, _) = pin_match();
    assert_eq!(
        room_line(&mut w, a, "!verify 1234"),
        vec!["The room is not checking pincodes at the moment."]
    );
}

// --- 42. Walkout arbitration -----------------------------------------------------

#[test]
fn the_walkout_rule_charges_only_a_trailing_leaver_of_a_suspect_match() {
    use pes_world::model::{walkout_charged, Score, Side};
    let s = |home, away| Score { home, away };
    // Two goals down after kickoff: suspect.
    assert!(walkout_charged(s(0, 2), 1, Side::Home));
    assert!(
        !walkout_charged(s(0, 2), 0, Side::Home),
        "not before kickoff"
    );
    // One goal down early: not suspect.
    assert!(!walkout_charged(s(0, 1), 10, Side::Home));
    // From the fifteenth minute any score is suspect, but never for the leader.
    assert!(walkout_charged(s(0, 1), 15, Side::Home));
    assert!(!walkout_charged(s(0, 1), 15, Side::Away));
    // A draw: away counts as leading.
    assert!(walkout_charged(s(1, 1), 20, Side::Home));
    assert!(!walkout_charged(s(1, 1), 20, Side::Away));
}

#[test]
fn an_arbitrated_walkout_is_recorded_or_dropped_through_the_world() {
    use pes_world::command::Event;
    use pes_world::model::{DisconnectPolicy, Side};
    let run = |leaver: i32| {
        let p = Pes6Profile::new();
        let mut w = world_for(Title::Pes6);
        w.set_disconnect_policy(DisconnectPolicy::Arbitrated);
        let a = arrive(&mut w, Title::Pes6, 1);
        let b = arrive(&mut w, Title::Pes6, 2);
        w.apply(Command::CreateRoom {
            conn: a,
            name: "r".into(),
            password: None,
            capacity: None,
        });
        w.apply(Command::JoinRoom {
            conn: b,
            room: RoomId(1),
            password: None,
        });
        for c in [a, b] {
            w.apply(parse(&p, c, 0x4363, &[1]).unwrap());
        }
        w.apply(Command::StartMatch { conn: a });
        w.apply(Command::ReportMatchState {
            conn: a,
            playing: true,
            state: 1,
        });
        w.apply(Command::ReportClock { conn: a, clock: 20 });
        w.apply(Command::ReportGoal {
            conn: a,
            side: Side::Home,
        });
        w.apply(Command::Disconnected {
            conn: ConnId(leaver as u64),
        })
        .events
    };
    // Player 1 owns the room and plays at home, 1-0 up after 20 minutes.
    let trailing = run(2);
    assert!(
        trailing
            .iter()
            .any(|e| matches!(e, Event::MatchCompleted { .. })),
        "{trailing:?}"
    );
    assert!(trailing
        .iter()
        .any(|e| matches!(e, Event::MatchAbandoned { by, .. } if *by == ProfileId(2))));
    let leading = run(1);
    assert!(
        !leading.iter().any(|e| matches!(
            e,
            Event::MatchCompleted { .. } | Event::MatchAbandoned { .. }
        )),
        "{leading:?}"
    );
}

// --- 43. Automatic sanctions: the World's part -----------------------------------

#[test]
fn a_banned_word_names_its_senders_account() {
    use pes_world::command::Event;
    let mut w = world_for(Title::Pes6);
    w.set_chat_filter(vec!["rude".into()], "removed".into());
    let a = arrive(&mut w, Title::Pes6, 1);
    let out = lobby_line(&mut w, a, "you are rude");
    assert!(out.events.contains(&Event::BannedWordUsed {
        account: UserId(1),
        line: "you are rude".into()
    }));
    let out = lobby_line(&mut w, a, "you are kind");
    assert!(!out
        .events
        .iter()
        .any(|e| matches!(e, Event::BannedWordUsed { .. })));
}

// --- 44. Login access log -------------------------------------------------------

#[test]
fn a_login_is_recorded_with_its_address_and_title() {
    use pes_world::command::Event;
    let mut w = world_for(Title::Pes6);
    w.set_now(777);
    let conn = ConnId(9);
    w.apply(Command::Connected {
        conn,
        title: Title::Pes6,
    });
    w.apply(Command::PeerAddress {
        conn,
        address: "198.51.100.9".parse().unwrap(),
        continent: None,
    });
    let out = w.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(9),
            display_name: Name::new("u9"),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![player(9)],
    });
    assert!(out.events.contains(&Event::LoginRecorded {
        account: UserId(9),
        address: "198.51.100.9".into(),
        title: "pes6".into(),
        at: 777
    }));
}

// --- 45. Richer match record ------------------------------------------------------

#[test]
fn a_room_match_record_carries_where_and_how_it_was_played() {
    use pes_world::command::Event;
    use pes_world::model::Side;
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    let a = arrive_with_roster(&mut w, 1, [0xab; 16]);
    let b = arrive_with_roster(&mut w, 2, [0xab; 16]);
    w.apply(Command::CreateRoom {
        conn: a,
        name: "Final".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });
    let settings: Vec<u8> = (1..=12).collect();
    w.apply(parse(&p, a, 0x436c, &settings).unwrap());
    for c in [a, b] {
        w.apply(parse(&p, c, 0x4363, &[1]).unwrap());
    }
    w.apply(Command::StartMatch { conn: a });
    w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    w.apply(Command::ReportGoal {
        conn: a,
        side: Side::Home,
    });
    w.apply(Command::ReportClock { conn: a, clock: 88 });
    let board = w.room_board();
    assert_eq!((board[0].clock, board[0].state), (88, 1), "the live row");
    let out = w.apply(Command::EndMatch { conn: a });
    let record = out
        .events
        .iter()
        .find_map(|e| match e {
            Event::MatchCompleted { record, .. } => record.clone(),
            _ => None,
        })
        .expect("recorded");
    let extra = record.extra.expect("a room match carries its extra record");
    assert_eq!(
        (extra.lobby.as_str(), extra.room.as_str()),
        ("Lobby", "Final")
    );
    assert_eq!(extra.settings, settings);
    assert_eq!((extra.clock, extra.participants), (88, 2));
    assert_eq!(extra.home_roster.as_deref(), Some("ab".repeat(16).as_str()));
    let total = extra.regular_time.0 + extra.regular_time.1;
    assert_eq!(total, 1);
    assert_eq!(extra.after.len(), 2);
    assert!(
        extra.after.iter().any(|a| a.points_diff > 0),
        "the winner's points rose: {:?}",
        extra.after
    );
}

#[test]
fn a_login_with_a_roster_hash_keeps_it_for_the_account() {
    use pes_world::command::Event;
    let mut w = world_for(Title::Pes6);
    let conn = ConnId(3);
    w.apply(Command::Connected {
        conn,
        title: Title::Pes6,
    });
    let out = w.apply(Command::AuthenticatedWithRoster {
        conn,
        account: Account {
            id: UserId(3),
            display_name: Name::new("u3"),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        roster: [0x01; 16],
    });
    assert!(out.events.contains(&Event::RosterHashSeen {
        account: UserId(3),
        roster: "01".repeat(16)
    }));
}

// --- 46. Run-time switches -------------------------------------------------------

#[test]
fn the_roster_comparison_is_switched_off_and_on_at_run_time() {
    let p = Pes6Profile::new();
    let (mut w, _host, guest) = roster_room(true);
    w.apply(Command::AdminSetSwitches {
        store_settings: None,
        compare_roster: Some(false),
    });
    let out = w.apply(parse(&p, guest, 0x4363, &[1]).unwrap());
    let (_, ack) = wire(&p, &out.effects, guest)
        .into_iter()
        .find(|(id, _)| *id == 0x4364)
        .unwrap();
    assert_eq!(&ack[..4], &[0; 4], "switched off: accepted");
    w.apply(parse(&p, guest, 0x4363, &[0]).unwrap());
    w.apply(Command::AdminSetSwitches {
        store_settings: None,
        compare_roster: Some(true),
    });
    let out = w.apply(parse(&p, guest, 0x4363, &[1]).unwrap());
    assert!(
        wire(&p, &out.effects, guest).contains(&(0x4364, vec![0, 0, 0, 1, 1, 0xff])),
        "on again: refused"
    );
}

// --- 48. Lobbies edited at run time ----------------------------------------------

#[test]
fn an_edited_lobby_list_is_listed_and_chosen_by_place() {
    use pes_world::command::Event;
    use pes_world::world::LobbyEdit;
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    let a = arrive(&mut w, Title::Pes6, 1);
    let edit = |id: Option<u16>, name: &str| LobbyEdit {
        id: id.map(LobbyId),
        name: name.into(),
        capacity: 50,
        max_rooms: 10,
        type_code: None,
        flags: Default::default(),
    };
    // A new lobby first, the occupied one renamed second.
    let out = w.apply(Command::AdminEditLobbies {
        title: Title::Pes6,
        lobbies: vec![edit(None, "Fresh"), edit(Some(1), "Renamed")],
    });
    assert!(out.events.iter().any(|e| matches!(e, Event::LobbiesSaved { title, lobbies } if title == "pes6" && lobbies.len() == 2)));
    let names: Vec<String> = w.lobby_board().into_iter().map(|l| l.name).collect();
    assert_eq!(names, vec!["Fresh", "Renamed"]);

    // A new player picking place 0 lands in the new lobby.
    let conn = ConnId(5);
    w.apply(Command::Connected {
        conn,
        title: Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(5),
            display_name: Name::new("u5"),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![player(5)],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(5),
    });
    let mut body = vec![0u8];
    body.extend_from_slice(&[0; 40]);
    w.apply(parse(&p, conn, 0x4202, &body).expect("0x4202 parses"));
    let board = w.lobby_board();
    assert_eq!(
        (board[0].occupants, board[1].occupants),
        (1, 1),
        "{board:?}"
    );

    // Leaving the occupied lobby out keeps it.
    w.apply(Command::AdminEditLobbies {
        title: Title::Pes6,
        lobbies: vec![edit(Some(2), "Fresh")],
    });
    let names: Vec<String> = w.lobby_board().into_iter().map(|l| l.name).collect();
    assert_eq!(
        names,
        vec!["Fresh", "Renamed"],
        "player 1 is still in Renamed"
    );
    let _ = a;
}

// --- 51. Admin system mail -------------------------------------------------------

#[test]
fn the_server_mails_a_player_by_name_with_no_sender() {
    use pes_world::command::Event;
    let mut w = world_for(Title::Pes6);
    let a = arrive(&mut w, Title::Pes6, 1);
    let out = w.apply(Command::AdminSendMail {
        to: "PLAYER1".into(),
        subject: "s".repeat(80),
        body: "b".repeat(600),
        sent_at: 5,
    });
    let sent = out.events.iter().find_map(|e| match e {
        Event::MailSent {
            from,
            to,
            subject,
            body,
            ..
        } => Some((*from, *to, subject.len(), body.len())),
        _ => None,
    });
    assert_eq!(sent, Some((ProfileId(0), ProfileId(1), 64, 512)));
    let received = to(&out.effects, a).into_iter().find_map(|m| match m {
        Message::MailReceived(mail) => Some(mail),
        _ => None,
    });
    assert_eq!(received.expect("delivered now").from_name.as_str(), "");
    assert!(w
        .apply(Command::AdminSendMail {
            to: "nobody".into(),
            subject: "x".into(),
            body: "y".into(),
            sent_at: 5
        })
        .events
        .is_empty());
}

// --- 52. Edit or delete a recorded match; rename a profile -----------------------

fn played_pes5_match(
    w: &mut World,
    owner: ConnId,
    guest: ConnId,
) -> pes_world::records::MatchRecord {
    use pes_world::command::Event;
    use pes_world::model::Side;
    pick_and_ready(w, owner, guest);
    w.apply(Command::ReportGoal {
        conn: owner,
        side: Side::Home,
    });
    w.apply(Command::ReportMatchExit {
        conn: owner,
        abnormal: false,
    });
    let out = w.apply(Command::ReportMatchExit {
        conn: guest,
        abnormal: false,
    });
    out.events
        .iter()
        .find_map(|e| match e {
            Event::MatchCompleted {
                record: Some(r), ..
            } => Some((**r).clone()),
            _ => None,
        })
        .expect("recorded")
}

#[test]
fn a_training_lobby_records_its_matches_and_ranks_none() {
    let (mut w, owner, guest) = pes5_room();
    w.set_lobby_flags(
        LobbyId(1),
        pes_world::world::LobbyFlags {
            ranked: false,
            ..Default::default()
        },
    );
    let record = played_pes5_match(&mut w, owner, guest);
    assert!(!record.ranked);
    assert_eq!(w.records_mut().stats(record.home.profile).won, 0);
    assert_eq!(w.records_mut().stats(record.away.profile).lost, 0);
}

#[test]
fn an_edited_score_recounts_both_players_and_a_deleted_match_counts_for_nobody() {
    use pes_world::command::Event;
    use pes_world::world::MatchEdit;
    let (mut w, owner, guest) = pes5_room();
    let record = played_pes5_match(&mut w, owner, guest);
    let (home, away) = (record.home.profile, record.away.profile);
    assert_eq!(w.records_mut().stats(home).won, 1);
    let rating_before_edit = w.records_mut().stats(home).rating;

    let out = w.apply(Command::AdminEditMatch {
        edit: MatchEdit::Score {
            match_id: record.match_id,
            home: 0,
            away: 2,
            regular: None,
        },
        history: vec![record.clone()],
    });
    assert!(out
        .events
        .iter()
        .any(|e| matches!(e, Event::MatchEdited { record: Some(r), .. } if r.away.total() == 2)));
    let (h, a) = (w.records_mut().stats(home), w.records_mut().stats(away));
    assert_eq!((h.won, h.lost, h.goals_for, h.goals_against), (0, 1, 0, 2));
    assert_eq!((a.won, a.lost, a.win_streak), (1, 0, 1));
    assert!(
        h.rating < rating_before_edit || rating_before_edit == 0,
        "the home rating fell"
    );

    let edited = pes_world::world::rescored(&record, 0, 2, &Default::default());
    w.apply(Command::AdminEditMatch {
        edit: MatchEdit::Delete {
            match_id: record.match_id,
        },
        history: vec![edited],
    });
    let (h, a) = (w.records_mut().stats(home), w.records_mut().stats(away));
    assert_eq!((h.played, a.played, a.won), (0, 0, 0));
}

#[test]
fn a_profile_is_renamed_only_when_offline_and_to_a_free_name() {
    use pes_world::command::Event;
    let mut w = world_for(Title::Pes6);
    w.restore_account_profiles([(UserId(7), ProfileId(70), "Old".to_string(), 0)]);
    let online = arrive(&mut w, Title::Pes6, 1);
    let _ = online;
    // Taken by the online player: nothing.
    assert!(w
        .apply(Command::AdminRenameProfile {
            profile: ProfileId(70),
            name: "player1".into()
        })
        .events
        .is_empty());
    // An online profile: nothing.
    assert!(w
        .apply(Command::AdminRenameProfile {
            profile: ProfileId(1),
            name: "Fresh".into()
        })
        .events
        .is_empty());
    let out = w.apply(Command::AdminRenameProfile {
        profile: ProfileId(70),
        name: "New".into(),
    });
    assert!(out.events.contains(&Event::ProfileRenamed {
        profile: ProfileId(70),
        name: "New".into()
    }));
    assert!(w.name_taken("new") && !w.name_taken("old"));
}

// --- 53. Continent lobbies ---------------------------------------------------------

#[test]
fn a_continent_lobby_refuses_a_player_from_elsewhere_as_full() {
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    let eu = pes_world::world::continent_bit("EU").unwrap();
    w.set_lobby_flags(
        LobbyId(1),
        pes_world::world::LobbyFlags {
            continents: eu,
            ..Default::default()
        },
    );
    let join = |w: &mut World, n: i32, continent: Option<&str>| {
        let conn = ConnId(n as u64);
        w.apply(Command::Connected {
            conn,
            title: Title::Pes6,
        });
        w.apply(Command::PeerAddress {
            conn,
            address: "198.51.100.1".parse().unwrap(),
            continent: continent.map(String::from),
        });
        w.apply(Command::Authenticated {
            conn,
            account: Account {
                id: UserId(n as u32),
                display_name: Name::new("u"),
                external_id: None,
                relay: RelayPolicy::Direct,
            },
            profiles: vec![player(n)],
        });
        w.apply(Command::SelectProfile {
            conn,
            profile: ProfileId(n),
        });
        let out = w.apply(Command::JoinLobby {
            conn,
            lobby: LobbyId(1),
        });
        wire(&p, &out.effects, conn)
            .into_iter()
            .find(|(id, _)| *id == 0x4203)
            .map(|(_, b)| b)
    };
    assert_eq!(
        join(&mut w, 1, Some("NA")),
        Some(vec![0xff, 0xff, 0xfe, 0x09, 0x01])
    );
    assert_ne!(
        join(&mut w, 2, Some("EU")),
        Some(vec![0xff, 0xff, 0xfe, 0x09, 0x01])
    );
    assert_ne!(
        join(&mut w, 3, None),
        Some(vec![0xff, 0xff, 0xfe, 0x09, 0x01]),
        "an unknown continent is let in"
    );
    w.apply(Command::SetAdmins {
        accounts: vec![UserId(4)],
    });
    assert_ne!(
        join(&mut w, 4, Some("NA")),
        Some(vec![0xff, 0xff, 0xfe, 0x09, 0x01]),
        "an admin is let in from anywhere"
    );
}

#[test]
fn an_empty_comment_takes_the_default_when_one_is_set() {
    use pes_world::texts::ServerTexts;
    let mut w = world_for(Title::Pes6);
    w.set_texts(ServerTexts {
        default_comment: "Rust rules!".into(),
        ..Default::default()
    });
    let a = arrive(&mut w, Title::Pes6, 1);
    w.apply(Command::SetComment {
        conn: a,
        comment: " ".into(),
    });
    let out = w.apply(Command::SelectProfileSlot { conn: a, slot: 0 });
    let comment = to(&out.effects, a).into_iter().find_map(|m| match m {
        Message::LobbyProfileSelected(p) => Some(p.comment),
        _ => None,
    });
    assert_eq!(comment.as_deref(), Some("Rust rules!"));
}

// --- 53. Server lines in the operator's words -------------------------------------

#[test]
fn the_server_lines_take_the_operators_words() {
    use pes_world::texts::ServerTexts;
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    w.set_texts(ServerTexts {
        date: "Datum:".into(),
        ..Default::default()
    });
    w.set_now(1000);
    let a = arrive(&mut w, Title::Pes6, 1);
    let out = w.apply(Command::Tick);
    assert!(chat_texts(&wire(&p, &out.effects, a))[0].starts_with("Datum: "));

    let (mut w, _, guest) = roster_room(true);
    w.set_texts(ServerTexts {
        roster_mismatch: "{player} spielt mit anderen Daten als {host}".into(),
        ..Default::default()
    });
    let out = w.apply(parse(&p, guest, 0x4363, &[1]).unwrap());
    assert!(chat_texts(&wire(&p, &out.effects, guest))
        .contains(&"player2 spielt mit anderen Daten als player1".to_string()));
}

// --- Needs a client read: PES6 `0x4331` player-left --------------------------------

#[test]
fn the_room_hears_a_pes6_player_leave_on_0x4331_before_the_room_record() {
    let p = Pes6Profile::new();
    let mut w = world_for(Title::Pes6);
    let a = arrive(&mut w, Title::Pes6, 1);
    let b = arrive(&mut w, Title::Pes6, 2);
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });
    let out = w.apply(Command::LeaveRoom { conn: b });
    let got = wire(&p, &out.effects, a);
    let ids = ids_of(&got);
    let left = ids.iter().position(|id| *id == 0x4331).expect("0x4331");
    assert_eq!(
        got[left].1,
        vec![0, 0, 0, 0, 0, 0, 0, 2, 0],
        "status, the leaver, a byte"
    );
    let record = ids.iter().position(|id| *id == 0x4306).expect("0x4306");
    assert!(left < record, "{ids:x?}");
}

// --- PES5 notices read from the client: `0x4327` and `0x4375` -----------------------

#[test]
fn the_owner_hears_a_dropped_challenger_on_0x4327() {
    let p = Pes5Profile::new();
    let mut w = world_for(Title::Pes5);
    let owner = arrive(&mut w, Title::Pes5, 1);
    let challenger = arrive(&mut w, Title::Pes5, 2);
    w.apply(Command::CreateRoom {
        conn: owner,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::Challenge {
        conn: challenger,
        room: RoomId(1),
        ping: 0,
        password: None,
    });
    let out = w.apply(Command::Disconnected { conn: challenger });
    assert!(
        wire(&p, &out.effects, owner).contains(&(0x4327, vec![0; 4])),
        "{:x?}",
        ids_of(&wire(&p, &out.effects, owner))
    );
    // A withdrawal is still `0x4324`.
    let challenger = arrive(&mut w, Title::Pes5, 3);
    w.apply(Command::Challenge {
        conn: challenger,
        room: RoomId(1),
        ping: 0,
        password: None,
    });
    let out = w.apply(parse(&p, challenger, 0x4325, &[0; 4]).unwrap());
    let to_owner = ids_of(&wire(&p, &out.effects, owner));
    assert!(to_owner.contains(&0x4324) && !to_owner.contains(&0x4327));
}

#[test]
fn the_player_left_in_a_pes5_match_hears_0x4375_when_the_other_drops() {
    let p = Pes5Profile::new();
    let (mut w, owner, guest) = pes5_room();
    pick_and_ready(&mut w, owner, guest);
    let out = w.apply(Command::Disconnected { conn: guest });
    let got = wire(&p, &out.effects, owner);
    assert!(got.contains(&(0x4375, vec![])), "{:x?}", ids_of(&got));
    // Not when nobody is playing.
    let (mut w, owner, guest) = pes5_room();
    let out = w.apply(Command::Disconnected { conn: guest });
    assert!(!ids_of(&wire(&p, &out.effects, owner)).contains(&0x4375));
}

// --- PES5 full-time exit through 0x432a ------------------------------------------

fn completed_reason(out: &pes_world::Outcome) -> Option<pes_world::command::MatchEndReason> {
    use pes_world::command::Event;
    out.events.iter().find_map(|e| match e {
        Event::MatchCompleted {
            record: Some(r), ..
        } => Some(r.reason),
        _ => None,
    })
}

fn abandoned_by(out: &pes_world::Outcome) -> Vec<ProfileId> {
    use pes_world::command::Event;
    out.events
        .iter()
        .filter_map(|e| match e {
            Event::MatchAbandoned { by, .. } => Some(*by),
            _ => None,
        })
        .collect()
}

/// A started room match between two connections of `title`, kicked off at
/// time 1000; the world, the owner and the guest.
fn started_match(title: Title, minutes: u8) -> (World, ConnId, ConnId) {
    let mut w = world_for(title);
    w.set_now(1000);
    let owner = arrive(&mut w, title, 1);
    let guest = arrive(&mut w, title, 2);
    w.apply(Command::CreateRoom {
        conn: owner,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: guest,
        room: RoomId(1),
        password: None,
    });
    w.apply(Command::SetMatchTime {
        conn: owner,
        minutes,
    });
    pick_and_ready(&mut w, owner, guest);
    (w, owner, guest)
}

/// With `match_time_always_ok`, a guest's match time is answered as a
/// success and changes nothing; off, it is refused.
#[test]
fn a_refused_match_time_is_answered_ok_when_the_rule_asks() {
    use pes_world::world::RoomRules;
    let (mut w, _owner, guest) = started_match(Title::Pes5, 10);
    let refused = |out: &pes_world::Outcome| {
        to(&out.effects, guest)
            .iter()
            .any(|m| matches!(m, Message::Rejected { .. }))
    };
    let out = w.apply(Command::SetMatchTime {
        conn: guest,
        minutes: 30,
    });
    assert!(refused(&out));
    w.set_room_rules(RoomRules {
        match_time_always_ok: true,
        ..Default::default()
    });
    let out = w.apply(Command::SetMatchTime {
        conn: guest,
        minutes: 30,
    });
    assert!(!refused(&out));
    assert!(to(&out.effects, guest)
        .iter()
        .any(|m| matches!(m, Message::MatchTimeSet { .. })));
}

fn leave(w: &mut World, conn: ConnId) -> pes_world::Outcome {
    w.apply(parse(&Pes5Profile::new(), conn, 0x432a, &[]).unwrap())
}

fn forfeit_by(out: &pes_world::Outcome) -> Option<ProfileId> {
    use pes_world::command::Event;
    out.events.iter().find_map(|e| match e {
        Event::MatchCompleted {
            record: Some(r), ..
        } => r.abandoned_by,
        _ => None,
    })
}

#[test]
fn pes5_players_both_leaving_complete_the_match_after_any_duration() {
    use pes_world::command::MatchEndReason;
    for at in [30, 1125] {
        let (mut w, owner, guest) = started_match(Title::Pes5, 10);
        w.set_now(1000 + at);
        let first = leave(&mut w, owner);
        assert!(completed_reason(&first).is_none(), "held, not decided");
        assert!(abandoned_by(&first).is_empty());
        w.set_now(1000 + at + 8);
        let second = leave(&mut w, guest);
        assert_eq!(completed_reason(&second), Some(MatchEndReason::Normal));
        assert!(forfeit_by(&second).is_none());
        assert!(abandoned_by(&second).is_empty());
    }
}

#[test]
fn a_pes5_exit_followed_by_an_abnormal_report_is_the_first_leavers_walkout() {
    use pes_world::command::MatchEndReason;
    let (mut w, owner, guest) = started_match(Title::Pes5, 10);
    w.set_now(1080);
    leave(&mut w, owner);
    w.set_now(1098);
    let out = w.apply(Command::ReportMatchExit {
        conn: guest,
        abnormal: true,
    });
    assert_eq!(completed_reason(&out), Some(MatchEndReason::Forfeited));
    assert_eq!(forfeit_by(&out), Some(ProfileId(1)));
    let after = leave(&mut w, guest);
    assert!(completed_reason(&after).is_none(), "recorded once");
}

#[test]
fn a_pes5_exit_nobody_follows_is_a_walkout_when_the_clock_is_short() {
    use pes_world::command::MatchEndReason;
    let (mut w, owner, _guest) = started_match(Title::Pes5, 10);
    w.set_now(1300);
    leave(&mut w, owner);
    w.set_now(1359);
    assert!(
        completed_reason(&w.apply(Command::Tick)).is_none(),
        "in grace"
    );
    w.set_now(1360);
    let out = w.apply(Command::Tick);
    assert_eq!(completed_reason(&out), Some(MatchEndReason::Forfeited));
    assert_eq!(forfeit_by(&out), Some(ProfileId(1)));
}

#[test]
fn a_pes5_exit_nobody_follows_is_completed_when_the_clock_is_long() {
    use pes_world::command::MatchEndReason;
    let (mut w, owner, _guest) = started_match(Title::Pes5, 10);
    w.set_now(1000 + 900);
    leave(&mut w, owner);
    w.set_now(1000 + 960);
    let out = w.apply(Command::Tick);
    assert_eq!(completed_reason(&out), Some(MatchEndReason::Normal));
    assert!(abandoned_by(&out).is_empty());
}

#[test]
fn a_pes5_exit_is_a_walkout_when_the_first_leavers_connection_drops() {
    use pes_world::command::MatchEndReason;
    let (mut w, owner, _guest) = started_match(Title::Pes5, 10);
    w.set_now(1100);
    leave(&mut w, owner);
    w.set_now(1110);
    let out = w.apply(Command::Disconnected { conn: owner });
    assert_eq!(completed_reason(&out), Some(MatchEndReason::Forfeited));
    assert_eq!(forfeit_by(&out), Some(ProfileId(1)));
}

#[test]
fn a_dropped_pes5_connection_mid_match_is_a_walkout_at_once() {
    use pes_world::command::MatchEndReason;
    let (mut w, owner, _guest) = started_match(Title::Pes5, 10);
    w.set_now(1080);
    let out = w.apply(Command::Disconnected { conn: owner });
    assert_eq!(completed_reason(&out), Some(MatchEndReason::Forfeited));
    assert_eq!(forfeit_by(&out), Some(ProfileId(1)));
}

#[test]
fn a_pes6_exit_ends_the_match_at_once_as_before() {
    use pes_world::command::MatchEndReason;
    let (mut w, owner, _guest) = started_match(Title::Pes6, 10);
    w.set_now(1000);
    w.apply(Command::StartMatch { conn: owner });
    w.apply(Command::ReportMatchState {
        conn: owner,
        playing: true,
        state: 1,
    });
    w.set_now(1080);
    let out = w.apply(Command::LeaveRoom { conn: owner });
    assert_eq!(completed_reason(&out), Some(MatchEndReason::Forfeited));
}

#[test]
fn the_pes5_exit_grace_can_be_turned_off() {
    use pes_world::command::MatchEndReason;
    use pes_world::world::RoomRules;
    let (mut w, owner, _guest) = started_match(Title::Pes5, 10);
    w.set_room_rules(RoomRules {
        exit_grace_secs: 0,
        ..Default::default()
    });
    w.set_now(1080);
    let out = leave(&mut w, owner);
    assert_eq!(completed_reason(&out), Some(MatchEndReason::Forfeited));
}

#[test]
fn the_full_time_clock_fallback_can_be_turned_off() {
    use pes_world::command::MatchEndReason;
    use pes_world::world::RoomRules;
    let (mut w, owner, _guest) = started_match(Title::Pes5, 10);
    w.set_room_rules(RoomRules {
        full_time_secs_per_minute: 0,
        ..Default::default()
    });
    w.set_now(5000);
    leave(&mut w, owner);
    w.set_now(5100);
    let out = w.apply(Command::Tick);
    assert_eq!(completed_reason(&out), Some(MatchEndReason::Forfeited));
}

#[test]
fn an_edited_score_can_set_regular_time_apart_from_extra_time() {
    use pes_world::command::Event;
    use pes_world::world::MatchEdit;
    let (mut w, owner, guest) = pes5_room();
    let record = played_pes5_match(&mut w, owner, guest);
    let out = w.apply(Command::AdminEditMatch {
        edit: MatchEdit::Score {
            match_id: record.match_id,
            home: 3,
            away: 2,
            regular: Some((2, 2)),
        },
        history: vec![record.clone()],
    });
    let edited = out
        .events
        .iter()
        .find_map(|e| match e {
            Event::MatchEdited {
                record: Some(r), ..
            } => Some(r.clone()),
            _ => None,
        })
        .expect("an edited record");
    assert_eq!((edited.home.total(), edited.away.total()), (3, 2));
    assert_eq!((edited.home.goals[0], edited.home.goals[2]), (2, 1));
    assert_eq!(edited.away.goals[2], 0);
    assert_eq!(edited.winner, Some(pes_world::model::Side::Home));
    if let Some(extra) = &edited.extra {
        assert_eq!(extra.regular_time, (2, 2));
    }
}
