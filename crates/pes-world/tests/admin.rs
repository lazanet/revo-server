//! Admin actions issued by the web panel rather than a client: kicking a
//! connection or account, muting chat, closing a room and ending a match
//! with no contest.

use pes_world::command::{ChatScope, Effect, Event, Message, Reject};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, LobbyConfig, Outcome, World};

fn world() -> World {
    world_for(pes_proto::Title::Pes2021)
}

fn world_for(title: pes_proto::Title) -> World {
    World::new((1..=1).map(move |i| LobbyConfig {
        id: LobbyId(i),
        name: format!("Lobby {i}"),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title,
    }))
}

fn player(w: &mut World, n: u32) -> ConnId {
    player_on(w, n, pes_proto::Title::Pes2021)
}

fn player_on(w: &mut World, n: u32, title: pes_proto::Title) -> ConnId {
    let conn = ConnId(u64::from(n));
    w.apply(Command::Connected { conn, title });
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
    conn
}

fn disconnects(outcome: &Outcome) -> Vec<ConnId> {
    outcome
        .effects
        .iter()
        .filter_map(|e| match e {
            Effect::Disconnect { conn } => Some(*conn),
            _ => None,
        })
        .collect()
}

fn messages_to(outcome: &Outcome, target: ConnId) -> Vec<Message> {
    outcome
        .effects
        .iter()
        .flat_map(|e| match e {
            Effect::Send { conn, message } if *conn == target => vec![message.clone()],
            Effect::Broadcast { conns, message } if conns.contains(&target) => {
                vec![message.clone()]
            }
            _ => vec![],
        })
        .collect()
}

#[test]
fn disconnecting_an_account_closes_every_connection_it_has_open() {
    let mut w = world();
    let a = player(&mut w, 1);
    // A second connection on the same account, as a crashed client
    // reconnecting without the first one dropping yet would leave behind.
    let a2 = ConnId(101);
    w.apply(Command::Connected {
        conn: a2,
        title: pes_proto::Title::Pes2021,
    });
    w.apply(Command::Authenticated {
        conn: a2,
        account: Account {
            id: UserId(1),
            display_name: Name::new("user1"),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![],
    });
    let b = player(&mut w, 2);

    let outcome = w.apply(Command::AdminDisconnectAccount { account: UserId(1) });
    let mut closed = disconnects(&outcome);
    closed.sort();
    assert_eq!(
        closed,
        vec![a, a2],
        "only the banned account's connections close"
    );
    assert!(disconnects(&outcome).iter().all(|c| *c != b));
}

#[test]
fn admin_disconnect_of_an_account_with_nobody_online_is_a_no_op() {
    let mut w = world();
    let outcome = w.apply(Command::AdminDisconnectAccount {
        account: UserId(999),
    });
    assert!(outcome.is_empty());
}

#[test]
fn kicking_one_connection_closes_only_that_one() {
    let mut w = world();
    let a = player(&mut w, 1);
    let b = player(&mut w, 2);
    let outcome = w.apply(Command::AdminKickConn { conn: a });
    assert_eq!(disconnects(&outcome), vec![a]);
    assert!(disconnects(&outcome).iter().all(|c| *c != b));
}

#[test]
fn a_muted_account_is_refused_lobby_room_and_private_chat() {
    let mut w = world();
    let a = player(&mut w, 1);
    let b = player(&mut w, 2);
    w.apply(Command::EnterLobby {
        conn: a,
        lobby: LobbyId(1),
    });
    w.apply(Command::EnterLobby {
        conn: b,
        lobby: LobbyId(1),
    });
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });

    w.apply(Command::AdminMuteAccount {
        account: UserId(1),
        until: 1_000,
    });
    w.set_now(500);

    let lobby_chat = w.apply(Command::Chat {
        conn: a,
        text: "hi".into(),
    });
    assert!(matches!(
        messages_to(&lobby_chat, a).as_slice(),
        [Message::Rejected {
            reason: Reject::Muted,
            ..
        }]
    ));

    let private = w.apply(Command::PrivateChat {
        conn: a,
        to: ProfileId(2),
        text: "hi".into(),
    });
    assert!(matches!(
        messages_to(&private, a).as_slice(),
        [Message::Rejected {
            reason: Reject::Muted,
            ..
        }]
    ));

    // Past its expiry the mute no longer applies.
    w.set_now(1_001);
    let after = w.apply(Command::Chat {
        conn: a,
        text: "hi again".into(),
    });
    assert!(!matches!(
        messages_to(&after, a).as_slice(),
        [Message::Rejected {
            reason: Reject::Muted,
            ..
        }]
    ));
}

#[test]
fn unmuting_lifts_the_restriction_before_it_expires() {
    let mut w = world();
    let a = player(&mut w, 1);
    w.apply(Command::EnterLobby {
        conn: a,
        lobby: LobbyId(1),
    });
    w.apply(Command::AdminMuteAccount {
        account: UserId(1),
        until: 1_000_000,
    });
    w.apply(Command::AdminUnmuteAccount { account: UserId(1) });

    let outcome = w.apply(Command::Chat {
        conn: a,
        text: "hi".into(),
    });
    assert!(!matches!(
        messages_to(&outcome, a).as_slice(),
        [Message::Rejected {
            reason: Reject::Muted,
            ..
        }]
    ));
}

#[test]
fn admin_mute_and_unmute_emit_durable_events() {
    let mut w = world();
    let muted = w.apply(Command::AdminMuteAccount {
        account: UserId(1),
        until: 1_000,
    });
    assert!(
        muted.events.iter().any(|e| matches!(
            e,
            Event::AccountMuted {
                account: UserId(1),
                until: 1_000
            }
        )),
        "{:?}",
        muted.events
    );
    let unmuted = w.apply(Command::AdminUnmuteAccount { account: UserId(1) });
    assert!(unmuted
        .events
        .iter()
        .any(|e| matches!(e, Event::AccountUnmuted { account: UserId(1) })));
}

#[test]
fn restoring_mutes_drops_ones_already_expired_by_now() {
    let mut w = world();
    // Restored "now" is 500: account 1's mute (until 1000) is still ahead of
    // it and should apply; account 2's (until 400) has already passed and
    // should not come back.
    w.restore_mutes(500, vec![(UserId(1), 1_000), (UserId(2), 400)]);

    let a = player(&mut w, 1);
    let b = player(&mut w, 2);
    w.apply(Command::EnterLobby {
        conn: a,
        lobby: LobbyId(1),
    });
    w.apply(Command::EnterLobby {
        conn: b,
        lobby: LobbyId(1),
    });
    w.set_now(500);

    let from_a = w.apply(Command::Chat {
        conn: a,
        text: "hi".into(),
    });
    assert!(matches!(
        messages_to(&from_a, a).as_slice(),
        [Message::Rejected {
            reason: Reject::Muted,
            ..
        }]
    ));

    let from_b = w.apply(Command::Chat {
        conn: b,
        text: "hi".into(),
    });
    assert!(!matches!(
        messages_to(&from_b, b).as_slice(),
        [Message::Rejected {
            reason: Reject::Muted,
            ..
        }]
    ));
}

#[test]
fn chat_is_logged_with_its_scope() {
    let mut w = world();
    let a = player(&mut w, 1);
    w.apply(Command::EnterLobby {
        conn: a,
        lobby: LobbyId(1),
    });
    let outcome = w.apply(Command::Chat {
        conn: a,
        text: "hello".into(),
    });
    assert!(outcome.events.iter().any(|e| matches!(
        e,
        Event::ChatLogged { scope: ChatScope::Lobby, from: ProfileId(1), text, .. } if text == "hello"
    )));
}

#[test]
fn closing_a_room_sends_every_occupant_back_to_the_lobby() {
    let mut w = world();
    let a = player(&mut w, 1);
    let b = player(&mut w, 2);
    w.apply(Command::EnterLobby {
        conn: a,
        lobby: LobbyId(1),
    });
    w.apply(Command::EnterLobby {
        conn: b,
        lobby: LobbyId(1),
    });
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

    let outcome = w.apply(Command::AdminCloseRoom {
        lobby: LobbyId(1),
        room: RoomId(1),
    });
    assert!(outcome
        .events
        .iter()
        .any(|e| matches!(e, Event::RoomClosed { room: RoomId(1) })));
    assert!(messages_to(&outcome, a)
        .iter()
        .any(|m| matches!(m, Message::RoomLeft { room: RoomId(1) })));
    assert!(messages_to(&outcome, b)
        .iter()
        .any(|m| matches!(m, Message::RoomLeft { room: RoomId(1) })));

    // Both connections are still open: closing a room is not kicking anyone.
    assert!(disconnects(&outcome).is_empty());
}

#[test]
fn ending_a_match_records_no_result_and_charges_nobody() {
    let mut w = world();
    let a = player(&mut w, 1);
    let b = player(&mut w, 2);
    w.apply(Command::EnterLobby {
        conn: a,
        lobby: LobbyId(1),
    });
    w.apply(Command::EnterLobby {
        conn: b,
        lobby: LobbyId(1),
    });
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
    w.apply(Command::SetParticipation {
        conn: a,
        participation: pes_world::model::Participation::Playing,
    });
    w.apply(Command::SetParticipation {
        conn: b,
        participation: pes_world::model::Participation::Playing,
    });
    w.apply(Command::AssignSides {
        conn: a,
        slots: vec![],
        request: vec![],
    });
    w.apply(Command::StartMatch { conn: a });

    let outcome = w.apply(Command::AdminEndMatch {
        lobby: LobbyId(1),
        room: RoomId(1),
    });
    assert!(
        !outcome.events.iter().any(|e| matches!(
            e,
            Event::MatchAbandoned { .. } | Event::MatchCompleted { .. }
        )),
        "no contest: nothing is recorded, got {:?}",
        outcome.events
    );
}

#[test]
fn ending_a_match_on_an_idle_room_is_a_no_op() {
    let mut w = world();
    let a = player(&mut w, 1);
    w.apply(Command::EnterLobby {
        conn: a,
        lobby: LobbyId(1),
    });
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    let outcome = w.apply(Command::AdminEndMatch {
        lobby: LobbyId(1),
        room: RoomId(1),
    });
    assert!(outcome.is_empty());
}

/// A PES6 client cannot be taken out of a room it did not ask to leave
/// (observed: sent the leave reply, it stayed on the room screen), so closing
/// a fixed-binary room disconnects its occupants.
#[test]
fn closing_a_pes6_room_disconnects_its_occupants() {
    let mut w = world_for(pes_proto::Title::Pes6);
    let a = player_on(&mut w, 1, pes_proto::Title::Pes6);
    let b = player_on(&mut w, 2, pes_proto::Title::Pes6);
    w.apply(Command::EnterLobby {
        conn: a,
        lobby: LobbyId(1),
    });
    w.apply(Command::EnterLobby {
        conn: b,
        lobby: LobbyId(1),
    });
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
    let outcome = w.apply(Command::AdminCloseRoom {
        lobby: LobbyId(1),
        room: RoomId(1),
    });
    let mut gone = disconnects(&outcome);
    gone.sort();
    assert_eq!(gone, vec![a, b]);
}
