//! PES5's friends, mail and profile-selection refusal through the real World,
//! on the packets its own client builds and reads.
//!
//! Every layout here is READ from `pes5.exe` (not packed; addresses are
//! virtual addresses in it) and listed in
//! `corpus/pes5/reference/message-table.txt`. Requests are parsed from the
//! bytes the client's senders write, applied to the World, and what reaches
//! each player is rendered through the PES5 profile.

use pes_era_fixedbinary::profile_pes5::{
    Pes5Profile, FRIEND_ENTRY_ADDED, FRIEND_ENTRY_REMOVED, FRIEND_OFFER_NOTICE,
    FRIEND_OFFER_RESULT, FRIEND_OFFER_WITHDRAWN, FRIEND_REMOVED, PROFILE_SELECT_REPLY,
};
use pes_era_fixedbinary::{ids, mail};
use pes_proto::Packet;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Command, Effect, Message, Operation, Reject};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{LobbyConfig, Outcome, World};

fn world() -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes5,
    }])
}

fn seated(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(u64::from(n));
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes5,
    });
    w.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(n),
            display_name: Name::new(format!("user{n}")),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(
            ProfileId(n as i32),
            UserId(n),
            Name::new(format!("p{n}")),
        )],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n as i32),
    });
    w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    conn
}

/// Owner 1 and guest 2 in one room.
fn roommates() -> (World, ConnId, ConnId) {
    let mut w = world();
    let (owner, guest) = (seated(&mut w, 1), seated(&mut w, 2));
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

fn parse(conn: ConnId, id: u16, body: &[u8]) -> Command {
    match Pes5Profile::new().parse(conn, &Packet::new(id, 1, body.to_vec())) {
        Parsed::Command(command) => command,
        other => panic!("{id:#06x} did not parse: {other:?}"),
    }
}

/// What reaches `conn` from `outcome`, on the wire.
fn to(outcome: &Outcome, conn: ConnId) -> Vec<(u16, Vec<u8>)> {
    let profile = Pes5Profile::new();
    let mut out = PacketBuf::new();
    for effect in &outcome.effects {
        match effect {
            Effect::Send { conn: c, message } if *c == conn => profile.render(message, &mut out),
            Effect::Broadcast { conns, message } if conns.contains(&conn) => {
                profile.render(message, &mut out)
            }
            _ => {}
        }
    }
    out.iter().map(|(id, body)| (id, body.to_vec())).collect()
}

fn on(packets: &[(u16, Vec<u8>)], id: u16) -> Vec<Vec<u8>> {
    packets
        .iter()
        .filter(|(i, _)| *i == id)
        .map(|(_, b)| b.clone())
        .collect()
}

fn be32(b: &[u8], at: usize) -> i32 {
    i32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn cstr(b: &[u8]) -> &str {
    std::str::from_utf8(b.split(|c| *c == 0).next().unwrap()).unwrap()
}

#[test]
fn the_friend_requests_parse_from_the_clients_bodies() {
    let c = ConnId(1);
    // `0x83b130` writes no body.
    assert_eq!(
        parse(c, 0x4504, &[]),
        Command::AddRoomOpponentAsFriend { conn: c }
    );
    // One byte, `0x83b210`.
    assert_eq!(
        parse(c, 0x4508, &[1]),
        Command::RespondToFriendRequest {
            conn: c,
            accept: true
        }
    );
    assert_eq!(
        parse(c, 0x4508, &[0]),
        Command::RespondToFriendRequest {
            conn: c,
            accept: false
        }
    );
    // No body, `0x83b310`.
    assert_eq!(
        parse(c, 0x450b, &[]),
        Command::CancelFriendRequest { conn: c }
    );
    // A u32 profile id each: `0x83b400`, `0x83b4e0`, `0x83b590`.
    assert_eq!(
        parse(c, 0x4510, &7i32.to_be_bytes()),
        Command::RemoveFriend {
            conn: c,
            profile: ProfileId(7)
        }
    );
    assert_eq!(
        parse(c, 0x4520, &7i32.to_be_bytes()),
        Command::BlockPlayer {
            conn: c,
            profile: ProfileId(7)
        }
    );
    assert_eq!(
        parse(c, 0x4522, &7i32.to_be_bytes()),
        Command::UnblockPlayer {
            conn: c,
            profile: ProfileId(7)
        }
    );
    // A u16 favourite team, `0x83c750`; a short body is malformed, not unknown.
    assert!(matches!(
        Pes5Profile::new().parse(c, &Packet::new(0x4110, 1, vec![1])),
        Parsed::Malformed
    ));
}

#[test]
fn an_offer_in_a_room_reaches_the_other_player_and_ends_on_0x4506() {
    let (mut w, owner, guest) = roommates();

    let out = w.apply(parse(guest, 0x4504, &[]));
    assert!(
        to(&out, guest).is_empty(),
        "the client routes no 0x4505; the asker waits for 0x4506"
    );
    assert_eq!(
        to(&out, owner),
        vec![(FRIEND_OFFER_NOTICE, vec![])],
        "0x4507 has no body (0x83b1d0)"
    );

    let out = w.apply(parse(owner, 0x4508, &[1]));
    let (o, g) = (to(&out, owner), to(&out, guest));
    assert_eq!(
        on(&o, ids::FRIEND_RESPOND_REPLY),
        vec![vec![0; 4]],
        "0x4509, a u32 status"
    );
    assert_eq!(
        on(&g, FRIEND_OFFER_RESULT),
        vec![vec![0; 4]],
        "0 is accepted (0x486fe5)"
    );

    // One 0x4524 entry each way: i32 profile, u8 flag, 16-byte name (0x83afd0).
    let entry = &on(&o, FRIEND_ENTRY_ADDED)[0];
    assert_eq!(entry.len(), 4 + 1 + 16);
    assert_eq!(be32(entry, 0), 2);
    assert_eq!(entry[4], 0, "a friend, not a blocked player");
    assert_eq!(cstr(&entry[5..]), "p2");
    assert_eq!(be32(&on(&g, FRIEND_ENTRY_ADDED)[0], 0), 1);
    // The entry lands before the answer: the client rebuilds the lists its
    // screens show on 0x4506 and 0x4509 (READ, 0x493590 called at 0x49a02c
    // and 0x49a09d), so an entry after the answer stayed off the Friend List
    // screen (seen on two retail clients, 2026-10-06).
    let first = |p: &[(u16, Vec<u8>)], id: u16| p.iter().position(|(i, _)| *i == id).unwrap();
    assert!(
        first(&o, FRIEND_ENTRY_ADDED) < first(&o, ids::FRIEND_RESPOND_REPLY),
        "{o:?}"
    );
    assert!(
        first(&g, FRIEND_ENTRY_ADDED) < first(&g, FRIEND_OFFER_RESULT),
        "{g:?}"
    );

    // Removing: the remover hears the id on 0x4512 (0x83b460 deletes the
    // matching entry), the other side 0x4525.
    let out = w.apply(parse(owner, 0x4510, &2i32.to_be_bytes()));
    assert_eq!(
        on(&to(&out, owner), FRIEND_REMOVED),
        vec![2i32.to_be_bytes().to_vec()]
    );
    assert_eq!(
        on(&to(&out, guest), FRIEND_ENTRY_REMOVED),
        vec![1i32.to_be_bytes().to_vec()]
    );
}

#[test]
fn a_refused_or_declined_offer_ends_on_a_non_zero_0x4506() {
    let mut w = world();
    let alone = seated(&mut w, 1);
    let out = w.apply(parse(alone, 0x4504, &[]));
    let refusal = on(&to(&out, alone), FRIEND_OFFER_RESULT);
    assert_eq!(refusal.len(), 1, "a refusal reaches the waiting asker");
    assert_ne!(be32(&refusal[0], 0), 0);

    let (mut w, owner, guest) = roommates();
    w.apply(parse(guest, 0x4504, &[]));
    let out = w.apply(parse(owner, 0x4508, &[0]));
    let declined = on(&to(&out, guest), FRIEND_OFFER_RESULT);
    assert_eq!(declined.len(), 1);
    assert_ne!(be32(&declined[0], 0), 0);
}

#[test]
fn a_withdrawn_offer_closes_the_other_players_dialog_on_0x450d() {
    let (mut w, owner, guest) = roommates();
    w.apply(parse(guest, 0x4504, &[]));
    let out = w.apply(parse(guest, 0x450b, &[]));
    assert_eq!(
        on(&to(&out, guest), ids::FRIEND_CANCEL_REPLY),
        vec![vec![0; 4]]
    );
    let target = to(&out, owner);
    assert_eq!(target.len(), 1);
    assert_eq!(target[0].0, FRIEND_OFFER_WITHDRAWN);
    assert_eq!(target[0].1.len(), 4, "0x83b3b0 reads one u32");
}

#[test]
fn blocking_and_unblocking_move_one_entry() {
    let (mut w, owner, guest) = roommates();
    let out = w.apply(parse(owner, 0x4520, &2i32.to_be_bytes()));
    let o = to(&out, owner);
    assert_eq!(
        on(&o, ids::PLAYER_BLOCK_REPLY),
        vec![vec![0; 4]],
        "0x4521, a u32 status"
    );
    let entry = &on(&o, FRIEND_ENTRY_ADDED)[0];
    assert_eq!((be32(entry, 0), entry[4]), (2, 1), "flagged blocked");
    assert!(to(&out, guest).is_empty(), "the blocked player is not told");

    let out = w.apply(parse(owner, 0x4522, &2i32.to_be_bytes()));
    let o = to(&out, owner);
    assert_eq!(on(&o, ids::PLAYER_UNBLOCK_REPLY), vec![vec![0; 4]]);
    assert_eq!(
        on(&o, FRIEND_ENTRY_REMOVED),
        vec![2i32.to_be_bytes().to_vec()]
    );
}

/// A `0x4700` body as `0x83aad0` writes it: u32, 512 bytes, i32.
fn mail_body(to: i32, text: &str) -> Vec<u8> {
    let mut body = to.to_be_bytes().to_vec();
    let mut padded = text.as_bytes().to_vec();
    padded.resize(mail::TEXT_LEN, 0);
    body.extend_from_slice(&padded);
    body.extend_from_slice(&0i32.to_be_bytes());
    body
}

/// `0x4780` as the runtime runs it: the request's command, then the
/// profile's side effect (the sent half), both rendered.
fn list_mail(w: &mut World, conn: ConnId) -> Vec<(u16, Vec<u8>)> {
    let packet = Packet::new(0x4780, 1, vec![]);
    let mut got = to(&w.apply(parse(conn, 0x4780, &[])), conn);
    let second = Pes5Profile::new()
        .side_effect(conn, &packet)
        .expect("the sent half");
    got.extend(to(&w.apply(second), conn));
    got
}

#[test]
fn a_mail_is_answered_on_0x4702_and_listed_on_the_clients_ids() {
    let mut w = world();
    let (alice, bob) = (seated(&mut w, 3), seated(&mut w, 4));
    let out = w.apply(parse(alice, 0x4700, &mail_body(4, "hello")));
    assert_eq!(to(&out, alice), vec![(ids::MAIL_SEND_REPLY, vec![0; 4])]);

    let got = list_mail(&mut w, bob);
    let ids_seen: Vec<u16> = got.iter().map(|(id, _)| *id).collect();
    assert_eq!(
        ids_seen,
        vec![0x4782, 0x4784, 0x4786],
        "not 0x4781/0x4783, which the client drops"
    );
    assert_eq!(got[0].1, vec![0; 4], "0x83ac00 reads a u32 status");
    // 0x83ac60: i32 mail id, i32 sender, 16-byte name, 512 text, 19 date,
    // u32, u8, i32.
    let record = &got[1].1;
    assert_eq!(record.len(), mail::pes5::RECORD_LEN);
    assert_eq!(record.len(), 564);
    assert_eq!(be32(record, 4), 3, "the sender");
    assert_eq!(cstr(&record[8..24]), "p3");
    assert_eq!(cstr(&record[24..24 + 512]), "hello");
    assert!(got[2].1.is_empty(), "0x4786 has no parser");
    let flag_at = 8 + 16 + 512 + 19 + 4;
    assert_eq!(record[flag_at], 0, "unread");

    // Opened (READ, 0x83ad80: mail id and the u8 1): answered on 0x4791,
    // stored, and listed read from then on.
    let mut opened = be32(record, 0).to_be_bytes().to_vec();
    opened.push(1);
    let out = w.apply(parse(bob, 0x4790, &opened));
    assert_eq!(to(&out, bob), vec![(0x4791, vec![0; 4])]);
    assert_eq!(
        out.events,
        vec![pes_world::Event::MailRead {
            mail: pes_world::ids::MailId(be32(record, 0))
        }]
    );
    let again = list_mail(&mut w, bob);
    assert_eq!(again[1].1[flag_at], 1, "read");
    let out = w.apply(parse(bob, 0x4790, &opened));
    assert!(out.events.is_empty(), "read already");
    // Somebody else's mail is refused on the same id.
    let out = w.apply(parse(alice, 0x4790, &opened));
    let refused = to(&out, alice);
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].0, 0x4791);
    assert_ne!(be32(&refused[0].1, 0), 0);

    // Delete from the inbox (READ, 0x83ae40: mail id, 1 from the inbox
    // screen, the sender): answered on 0x47a1 and gone from the next listing.
    let id = be32(record, 0);
    let mut delete = id.to_be_bytes().to_vec();
    delete.push(1);
    delete.extend_from_slice(&3i32.to_be_bytes());
    let out = w.apply(parse(bob, 0x47a0, &delete));
    assert_eq!(to(&out, bob), vec![(0x47a1, vec![0; 4])]);
    assert!(
        on(&list_mail(&mut w, bob), 0x4784).is_empty(),
        "deleted for good"
    );

    // The sender's own listing files the mail in the outbox: bit 0x400 of
    // the u32 after the date (READ, 0x4a8858), naming the recipient.
    let sent = list_mail(&mut w, alice);
    assert_eq!(
        sent.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![0x4782, 0x4784, 0x4786]
    );
    let r = &sent[1].1;
    assert_eq!(be32(r, 4), 4, "the recipient");
    assert_eq!(cstr(&r[8..24]), "p4");
    assert_eq!(be32(r, 8 + 16 + 512 + 19), 0x400);
    // A second delete of the same mail is refused on the same id.
    let out = w.apply(parse(bob, 0x47a0, &delete));
    let again = to(&out, bob);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].0, 0x47a1);
    assert_ne!(be32(&again[0].1, 0), 0);
}

#[test]
fn a_refused_profile_selection_is_0x3042_with_the_code_in_front() {
    let profile = Pes5Profile::new();
    let mut out = PacketBuf::new();
    profile.render(
        &Message::Rejected {
            operation: Operation::SelectProfile,
            reason: Reject::NotAuthenticated,
        },
        &mut out,
    );
    let got: Vec<(u16, Vec<u8>)> = out.iter().map(|(id, b)| (id, b.to_vec())).collect();
    assert_eq!(got.len(), 1);
    assert_eq!(
        got[0].0, PROFILE_SELECT_REPLY,
        "the client routes 0x3042, not 0x3041"
    );
    assert_eq!(
        got[0].1.len(),
        pes_era_fixedbinary::PROFILE_SELECTED_LEN,
        "the record the parser reads after the status"
    );
    assert_ne!(be32(&got[0].1, 0), 0);
    assert!(got[0].1[4..].iter().all(|b| *b == 0));

    // Through the World: selecting a profile that is not the account's.
    let mut w = world();
    let conn = seated(&mut w, 1);
    let out = w.apply(parse(conn, ids::PROFILE_SELECT, &99i32.to_be_bytes()));
    let got = to(&out, conn);
    assert!(
        !got.is_empty() && got.iter().all(|(id, _)| *id == PROFILE_SELECT_REPLY),
        "{got:?}"
    );
}

#[test]
fn a_closed_room_is_told_to_the_lobby_on_0x4305() {
    // 0x83c3b0 reads one i32 room id and clears the room-list entry holding it.
    let mut w = world();
    let (owner, watcher) = (seated(&mut w, 1), seated(&mut w, 2));
    w.apply(Command::CreateRoom {
        conn: owner,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    let out = w.apply(parse(owner, ids::ROOM_EXIT, &[]));
    assert_eq!(
        on(&to(&out, watcher), ids::ROOM_CLOSED),
        vec![1i32.to_be_bytes().to_vec()]
    );
}

#[test]
fn the_friend_list_carries_a_status_row_per_friend_on_0x4582() {
    let (mut w, owner, guest) = roommates();
    w.apply(parse(guest, 0x4504, &[]));
    w.apply(parse(owner, 0x4508, &[1]));

    let out = w.apply(parse(owner, 0x4580, &[]));
    let got = to(&out, owner);
    assert_eq!(got.first().map(|(id, _)| *id), Some(0x4581));
    assert_eq!(got.last().map(|(id, _)| *id), Some(0x4583));
    let rows = on(&got, 0x4582);
    assert_eq!(rows.len(), 1);
    // READ, 0x83b6f0: i32, u16, u8, 32-byte string, 32-byte string, u8, u8.
    let row = &rows[0];
    assert_eq!(row.len(), pes_era_fixedbinary::pes5::FRIEND_ROW_LEN);
    assert_eq!(row.len(), 73);
    assert_eq!(
        be32(row, 0),
        2,
        "the friend's profile id, which the client matches on (0x4a8a18)"
    );
    assert_eq!(
        cstr(&row[7..39]),
        "Open",
        "the lobby, shown when the state is 2 (0x4a6f90)"
    );
    assert_eq!(cstr(&row[39..71]), "r", "the room");
    // READ, 0x4795c0: a server id of 0 is "Logout" whatever the state (seen
    // on a retail client, 2026-10-06); 2 is the main entry's id.
    assert_eq!(&row[4..6], &2u16.to_be_bytes(), "the server id");
    // Seated in a room reads as in the lobby, "Match Lobby" over its name
    // (state 2, seen on a retail client 2026-10-06); 4 would read
    // "Competition".
    assert_eq!(row[71], 2, "shown in its lobby");

    // Once the room's match kicks off (both readies, PES5's start), the
    // friend reads "Competition" (state 4, seen on a retail client
    // 2026-10-06), and back in the lobby state once it is over.
    let status = |w: &mut World| on(&to(&w.apply(parse(owner, 0x4580, &[])), owner), 0x4582)[0][71];
    w.apply(Command::SelectTeam {
        conn: owner,
        team: 10,
    });
    w.apply(Command::SelectTeam {
        conn: guest,
        team: 20,
    });
    w.apply(Command::SetReady {
        conn: guest,
        state: pes_world::command::ReadyState::from_code(1),
    });
    w.apply(Command::SetReady {
        conn: owner,
        state: pes_world::command::ReadyState::from_code(1),
    });
    assert_eq!(status(&mut w), 4, "Competition");
    w.apply(Command::ReportMatchExit {
        conn: owner,
        abnormal: false,
    });
    w.apply(Command::ReportMatchExit {
        conn: guest,
        abnormal: false,
    });
    assert_eq!(status(&mut w), 2, "the match is over");

    w.apply(Command::LeaveRoom { conn: guest });
    let out = w.apply(parse(owner, 0x4580, &[]));
    let row = &on(&to(&out, owner), 0x4582)[0];
    assert_eq!((row[71], cstr(&row[39..71])), (2, ""));
}

#[test]
fn an_offline_friend_s_row_is_blank_and_rows_split_at_fourteen() {
    use pes_era_fixedbinary::pes5::{friend_status_row, FRIEND_ROWS_PER_PACKET};
    use pes_world::model::{PlayerLocation, SocialEntry};
    let offline = SocialEntry {
        profile: ProfileId(9),
        name: Name::new("gone"),
        blocked: false,
        online: false,
        location: Some(PlayerLocation {
            lobby: "Open".into(),
            lobby_index: 0,
            room: None,
            room_id: 0,
            in_match: false,
        }),
    };
    let row = friend_status_row(&offline);
    assert_eq!(be32(&row, 0), 9);
    assert!(
        row[4..].iter().all(|b| *b == 0),
        "nothing shown for an offline friend"
    );
    // Online in no lobby: the network menu (state 3, seen on a retail client
    // as "Network menu"), on the main server's id.
    let menu = friend_status_row(&SocialEntry {
        online: true,
        location: None,
        ..offline.clone()
    });
    assert_eq!((&menu[4..6], menu[71]), (&2u16.to_be_bytes()[..], 3));

    let many: Vec<SocialEntry> = (0..60)
        .map(|n| SocialEntry {
            profile: ProfileId(n),
            name: Name::new(format!("f{n}")),
            blocked: false,
            online: false,
            location: None,
        })
        .collect();
    let mut out = PacketBuf::new();
    Pes5Profile::new().render(&Message::FriendList(many), &mut out);
    let sizes: Vec<usize> = out
        .iter()
        .filter(|(id, _)| *id == 0x4582)
        .map(|(_, b)| b.len() / 73)
        .collect();
    assert_eq!(
        sizes,
        vec![FRIEND_ROWS_PER_PACKET, 14, 14, 8],
        "fifty rows at most (0x83b6f0)"
    );
}

#[test]
fn the_login_friend_list_carries_friends_and_blocks_on_0x3084() {
    let (mut w, owner, guest) = roommates();
    w.apply(parse(guest, 0x4504, &[]));
    w.apply(parse(owner, 0x4508, &[1]));
    let third = seated(&mut w, 3);
    w.apply(parse(owner, 0x4520, &3i32.to_be_bytes()));
    let _ = third;

    // `0x83af20` sends a u32; the answer is the account's own list.
    let ask = parse(owner, ids::MENU_FRIENDS, &0i32.to_be_bytes());
    assert_eq!(ask, Command::ListMenuFriends { conn: owner });
    let out = w.apply(ask);
    let got = to(&out, owner);
    let ids_seen: Vec<u16> = got.iter().map(|(id, _)| *id).collect();
    assert_eq!(
        ids_seen,
        vec![0x3082, 0x3084, 0x3086],
        "0x3082 empties the list, 0x3084 fills it"
    );
    assert_eq!(got[0].1, vec![0; 4]);
    // Rows of i32, u8, name[16] (READ, 0x83e0b0): 0 a friend, 1 a block.
    let rows = &got[1].1;
    assert_eq!(rows.len(), 2 * 21);
    let mut seen: Vec<(i32, u8, String)> = rows
        .chunks(21)
        .map(|r| (be32(r, 0), r[4], cstr(&r[5..]).to_string()))
        .collect();
    seen.sort();
    assert_eq!(
        seen,
        vec![(2, 0, "p2".to_string()), (3, 1, "p3".to_string())]
    );
}
