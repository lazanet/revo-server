//! Behavioural tests for the World.
//!
//! These need no sockets, no client and no capture, which is the point of keeping
//! the domain layer free of wire concepts. The peer-address tests matter most: that
//! exchange is what makes peer-to-peer play work at all, and getting it half right
//! produces a room where two players simply cannot reach each other.

use pes_world::command::{Effect, Message, ReadyState, Reject, SideAssignment};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{
    Account, Name, NtlAddresses, Participation, PeerAddresses, Profile, RelayPolicy, SocketAddrPair,
};
use pes_world::{Command, Event, LobbyConfig, World};

fn world() -> World {
    World::new([
        LobbyConfig {
            id: LobbyId(1),
            name: "England".into(),
            capacity: 4,
            max_rooms: 2,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: pes_proto::Title::Pes6,
        },
        LobbyConfig {
            id: LobbyId(2),
            name: "Italy".into(),
            capacity: 100,
            max_rooms: 50,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: pes_proto::Title::Pes6,
        },
    ])
}

fn account(n: u32) -> Account {
    Account {
        id: UserId(n),
        display_name: Name::new(format!("user{n}")),
        external_id: None,
        relay: RelayPolicy::Direct,
    }
}

/// An account an operator has turned relaying on for.
fn relayed_account(n: u32) -> Account {
    Account {
        relay: RelayPolicy::Relayed,
        ..account(n)
    }
}

fn profile(n: u32) -> Profile {
    Profile::new(
        ProfileId(n as i32),
        UserId(n),
        Name::new(format!("player{n}")),
    )
}

fn addresses(n: u32) -> PeerAddresses {
    PeerAddresses {
        primary: SocketAddrPair {
            addr: format!("192.168.1.{n}"),
            port: 5730,
        },
        secondary: SocketAddrPair {
            addr: format!("10.0.0.{n}"),
            port: 5731,
        },
        ntl: None,
    }
}

/// Bring a connection all the way to "in a lobby, ready to act".
fn seated(w: &mut World, n: u32, lobby: LobbyId) -> ConnId {
    let conn = ConnId(n as u64);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn,
        account: account(n),
        profiles: vec![profile(n)],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n as i32),
    });
    w.apply(Command::ReportAddresses {
        conn,
        addresses: addresses(n),
    });
    w.apply(Command::JoinLobby { conn, lobby });
    conn
}

fn sent_to(effects: &[Effect], target: ConnId) -> Vec<Message> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Send { conn, message } if *conn == target => Some(message.clone()),
            Effect::Broadcast { conns, message } if conns.contains(&target) => {
                Some(message.clone())
            }
            _ => None,
        })
        .collect()
}

/// The reason a connection's command was refused, if it was.
fn rejected(effects: &[Effect], target: ConnId) -> Option<Reject> {
    sent_to(effects, target).into_iter().find_map(|m| match m {
        Message::Rejected { reason, .. } => Some(reason),
        _ => None,
    })
}

fn peer_sets(messages: &[Message]) -> Vec<Vec<ProfileId>> {
    messages
        .iter()
        .filter_map(|m| match m {
            Message::PeerAddresses { peers, .. } => Some(peers.iter().map(|p| p.profile).collect()),
            _ => None,
        })
        .collect()
}

// --- Gating ---------------------------------------------------------------

#[test]
fn lobby_actions_require_authentication() {
    let mut w = world();
    let conn = ConnId(1);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
    });

    let out = w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    assert_eq!(rejected(&out.effects, conn), Some(Reject::NotAuthenticated));
}

#[test]
fn joining_a_lobby_requires_a_selected_profile() {
    // Everyone in the lobby is about to be told who arrived, so that answer must
    // exist before the join is allowed.
    let mut w = world();
    let conn = ConnId(1);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn,
        account: account(1),
        profiles: vec![profile(1)],
    });

    let out = w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    assert_eq!(
        rejected(&out.effects, conn),
        Some(Reject::NoProfileSelected)
    );
}

#[test]
fn a_profile_belonging_to_another_account_is_refused() {
    let mut w = world();
    let conn = ConnId(1);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn,
        account: account(1),
        profiles: vec![profile(1)],
    });

    let out = w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(999),
    });
    assert!(matches!(
        sent_to(&out.effects, conn).as_slice(),
        [Message::Rejected { .. }]
    ));
}

#[test]
fn lobby_capacity_is_enforced() {
    let mut w = world();
    for n in 1..=4 {
        seated(&mut w, n, LobbyId(1));
    }
    let conn = ConnId(5);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn,
        account: account(5),
        profiles: vec![profile(5)],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(5),
    });

    let out = w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    assert_eq!(rejected(&out.effects, conn), Some(Reject::LobbyFull));
}

// --- Presence -------------------------------------------------------------

#[test]
fn existing_occupants_learn_about_an_arrival() {
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(2));
    let out = {
        let conn = ConnId(2);
        w.apply(Command::Connected {
            conn,
            title: pes_proto::Title::Pes6,
        });
        w.apply(Command::Authenticated {
            conn,
            account: account(2),
            profiles: vec![profile(2)],
        });
        w.apply(Command::SelectProfile {
            conn,
            profile: ProfileId(2),
        });
        w.apply(Command::JoinLobby {
            conn,
            lobby: LobbyId(2),
        })
    };

    let to_a = sent_to(&out.effects, a);
    assert!(
        to_a.iter().any(
            |m| matches!(m, Message::LobbyOccupantArrived { profile } if profile.id == ProfileId(2))
        ),
        "existing occupant was not told about the arrival: {to_a:?}"
    );
}

#[test]
fn a_fixed_binary_arrival_is_sent_its_own_record_after_the_join() {
    // Both captured fixed-binary sessions answer the join and then send the
    // arriving player its own record (`0x4203`, then `0x4220`).
    let mut w = world();
    seated(&mut w, 1, LobbyId(2));
    let conn = ConnId(2);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn,
        account: account(2),
        profiles: vec![profile(2)],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(2),
    });
    let out = w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(2),
    });

    let to_self = sent_to(&out.effects, conn);
    let joined = to_self
        .iter()
        .position(|m| matches!(m, Message::LobbyJoined { .. }));
    let own = to_self.iter().position(
        |m| matches!(m, Message::LobbyOccupantArrived { profile } if profile.id == ProfileId(2)),
    );
    assert!(
        joined.is_some() && own.is_some() && joined < own,
        "{to_self:?}"
    );
}

#[test]
fn a_key_value_arrival_is_not_echoed_to_the_arriving_player() {
    let mut w = World::new(vec![LobbyConfig {
        id: LobbyId(1),
        name: "Lobby".into(),
        capacity: 10,
        max_rooms: 2,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes2013,
    }]);
    let conn = ConnId(2);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes2013,
    });
    w.apply(Command::Authenticated {
        conn,
        account: account(2),
        profiles: vec![profile(2)],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(2),
    });
    let out = w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });

    let to_self = sent_to(&out.effects, conn);
    assert!(!to_self
        .iter()
        .any(|m| matches!(m, Message::LobbyOccupantArrived { .. })));
    assert!(to_self
        .iter()
        .any(|m| matches!(m, Message::LobbyJoined { .. })));
}

// --- Chat -----------------------------------------------------------------

#[test]
fn chat_reaches_everyone_including_the_sender() {
    // The sender's view should be the server's view rather than a local echo, so
    // ordering is consistent for everyone.
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(2));
    let b = seated(&mut w, 2, LobbyId(2));

    let out = w.apply(Command::Chat {
        conn: a,
        text: "hello".into(),
    });
    for target in [a, b] {
        assert!(
            sent_to(&out.effects, target)
                .iter()
                .any(|m| matches!(m, Message::ChatPosted(c) if c.text == "hello")),
            "chat did not reach {target}"
        );
    }
}

#[test]
fn chat_scrollback_is_bounded() {
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(2));
    for i in 0..(pes_world::world::CHAT_SCROLLBACK * 3) {
        w.apply(Command::Chat {
            conn: a,
            text: format!("msg{i}"),
        });
    }

    // A newcomer receives the scrollback, which is where the bound is observable.
    let conn = ConnId(3);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn,
        account: account(3),
        profiles: vec![profile(3)],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(3),
    });
    let out = w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(2),
    });

    let scrollback = sent_to(&out.effects, conn)
        .into_iter()
        .find_map(|m| match m {
            Message::LobbyJoined { scrollback, .. } => Some(scrollback),
            _ => None,
        })
        .expect("join should carry scrollback");
    assert_eq!(scrollback.len(), pes_world::world::CHAT_SCROLLBACK);
    // The retained window must be the most recent one.
    assert_eq!(scrollback.last().unwrap().text, "msg149");
}

#[test]
fn overlong_chat_is_refused_rather_than_truncated() {
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(2));
    let out = w.apply(Command::Chat {
        conn: a,
        text: "x".repeat(1000),
    });
    assert!(matches!(
        sent_to(&out.effects, a).as_slice(),
        [Message::Rejected { .. }]
    ));
}

// --- Rooms and the peer address exchange ----------------------------------

#[test]
fn room_password_is_enforced() {
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(2));
    let b = seated(&mut w, 2, LobbyId(2));
    w.apply(Command::CreateRoom {
        conn: a,
        name: "private".into(),
        password: Some("pw".into()),
        capacity: None,
    });

    let out = w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: Some("wrong".into()),
    });
    assert_eq!(rejected(&out.effects, b), Some(Reject::WrongPassword));

    let out = w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: Some("pw".into()),
    });
    assert!(sent_to(&out.effects, b)
        .iter()
        .any(|m| matches!(m, Message::RoomJoined { .. })));
}

#[test]
fn joining_a_room_exchanges_addresses_in_both_directions() {
    // The central guarantee. The joiner needs everyone already present, and
    // everyone present needs the joiner. Getting only one direction produces a room
    // where the two players cannot dial each other.
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(2));
    let b = seated(&mut w, 2, LobbyId(2));
    w.apply(Command::CreateRoom {
        conn: a,
        name: "room".into(),
        password: None,
        capacity: None,
    });

    let out = w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });

    // Each is sent the other's address. A PES6 joiner's own record is left
    // out of its run, as the captured join does (`TitleSpec::joiner_in_own_run`).
    for (target, label, other) in [
        (a, "existing occupant", ProfileId(2)),
        (b, "joiner", ProfileId(1)),
    ] {
        let sets = peer_sets(&sent_to(&out.effects, target));
        assert!(!sets.is_empty(), "{label} received no peer addresses");
        let last = sets.last().unwrap();
        assert!(last.contains(&other), "{label} missing {other:?}: {last:?}");
    }
}

#[test]
fn the_players_already_in_a_room_are_told_who_arrived() {
    // PES6 renders this as one `0x4330` naming the joiner; the joiner's own copy
    // names nobody, so it gets the whole run.
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(2));
    let b = seated(&mut w, 2, LobbyId(2));
    w.apply(Command::CreateRoom {
        conn: a,
        name: "room".into(),
        password: None,
        capacity: None,
    });

    let out = w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });

    let arrived = |conn| {
        sent_to(&out.effects, conn)
            .into_iter()
            .find_map(|m| match m {
                Message::PeerAddresses { arrived, .. } => Some(arrived),
                _ => None,
            })
    };
    assert_eq!(arrived(a), Some(Some(ProfileId(2))));
    assert_eq!(arrived(b), Some(None));
}

#[test]
fn peer_records_carry_the_addresses_the_client_reported() {
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(2));
    w.apply(Command::CreateRoom {
        conn: a,
        name: "room".into(),
        password: None,
        capacity: None,
    });

    let out = w.apply(Command::RequestPeerAddresses { conn: a });
    let msg = sent_to(&out.effects, a)
        .into_iter()
        .next()
        .expect("a reply");
    let Message::PeerAddresses { peers, .. } = msg else {
        panic!("expected addresses")
    };

    assert_eq!(peers.len(), 1);
    assert_eq!(peers[0].addresses, addresses(1));
    // Neither player has toggled participation, so the slot is absent.
    assert_eq!(peers[0].participant_slot, None);
}

#[test]
fn leaving_a_room_refreshes_the_survivors_address_set() {
    // A stale record would leave the remaining player dialling someone who has gone.
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(2));
    let b = seated(&mut w, 2, LobbyId(2));
    w.apply(Command::CreateRoom {
        conn: a,
        name: "room".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });

    let out = w.apply(Command::LeaveRoom { conn: b });
    let sets = peer_sets(&sent_to(&out.effects, a));
    let last = sets.last().expect("survivor should get a refreshed set");
    assert_eq!(
        last,
        &vec![ProfileId(1)],
        "departed peer still present: {last:?}"
    );
}

#[test]
fn a_room_closes_when_its_last_occupant_leaves() {
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(2));
    w.apply(Command::CreateRoom {
        conn: a,
        name: "room".into(),
        password: None,
        capacity: None,
    });

    let out = w.apply(Command::LeaveRoom { conn: a });
    assert!(out.events.contains(&Event::RoomClosed { room: RoomId(1) }));

    let out = w.apply(Command::ListRooms { conn: a });
    assert_eq!(sent_to(&out.effects, a), vec![Message::RoomList(vec![])]);
}

#[test]
fn room_capacity_is_enforced() {
    let mut w = world();
    let host = seated(&mut w, 1, LobbyId(2));
    w.apply(Command::CreateRoom {
        conn: host,
        name: "room".into(),
        password: None,
        capacity: None,
    });
    for n in 2..=4 {
        let c = seated(&mut w, n, LobbyId(2));
        w.apply(Command::JoinRoom {
            conn: c,
            room: RoomId(1),
            password: None,
        });
    }

    let late = seated(&mut w, 5, LobbyId(2));
    let out = w.apply(Command::JoinRoom {
        conn: late,
        room: RoomId(1),
        password: None,
    });
    assert_eq!(rejected(&out.effects, late), Some(Reject::RoomFull));
}

// --- Disconnect cleanup ---------------------------------------------------

#[test]
fn disconnecting_cleans_up_room_and_lobby_and_emits_offline() {
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(2));
    let b = seated(&mut w, 2, LobbyId(2));
    w.apply(Command::CreateRoom {
        conn: a,
        name: "room".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });

    let out = w.apply(Command::Disconnected { conn: b });

    assert!(out.events.contains(&Event::PlayerOffline {
        profile: ProfileId(2)
    }));

    let to_a = sent_to(&out.effects, a);
    assert!(to_a
        .iter()
        .any(|m| matches!(m, Message::RoomOccupantLeft { .. })));
    assert!(to_a
        .iter()
        .any(|m| matches!(m, Message::LobbyOccupantLeft { .. })));

    // The dropped player must not linger in anyone's address set.
    let sets = peer_sets(&to_a);
    assert_eq!(sets.last().unwrap(), &vec![ProfileId(1)]);
    assert_eq!(w.connection_count(), 1);
}

#[test]
fn disconnecting_an_unknown_connection_is_harmless() {
    let mut w = world();
    assert!(w
        .apply(Command::Disconnected { conn: ConnId(404) })
        .is_empty());
}

#[test]
fn leaving_a_lobby_also_leaves_its_room() {
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(2));
    let b = seated(&mut w, 2, LobbyId(2));
    w.apply(Command::CreateRoom {
        conn: a,
        name: "room".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });

    let out = w.apply(Command::LeaveLobby { conn: b });
    let to_b = sent_to(&out.effects, b);
    assert!(
        to_b.iter().any(|m| matches!(m, Message::RoomLeft { .. })),
        "{to_b:?}"
    );
    assert!(
        to_b.iter().any(|m| matches!(m, Message::LobbyLeft { .. })),
        "{to_b:?}"
    );

    // And b is genuinely gone from a's room, not merely told it left.
    let out = w.apply(Command::RequestPeerAddresses { conn: a });
    let sets = peer_sets(&sent_to(&out.effects, a));
    assert_eq!(sets.last().unwrap(), &vec![ProfileId(1)]);
}

#[test]
fn broadcasts_stay_grouped_rather_than_expanding_into_sends() {
    // The runtime serializes a broadcast body once and shares it. If the World
    // flattened these into individual sends, that optimization would be lost with
    // no visible symptom beyond throughput.
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(2));
    for n in 2..=5 {
        seated(&mut w, n, LobbyId(2));
    }

    let out = w.apply(Command::Chat {
        conn: a,
        text: "hi".into(),
    });
    let broadcasts: Vec<_> = out
        .effects
        .iter()
        .filter(|e| matches!(e, Effect::Broadcast { .. }))
        .collect();
    assert_eq!(
        broadcasts.len(),
        1,
        "chat should be one broadcast: {:?}",
        out.effects
    );
    match broadcasts[0] {
        Effect::Broadcast { conns, .. } => assert_eq!(conns.len(), 5),
        _ => unreachable!(),
    }
}

// --- Match lifecycle ------------------------------------------------------
//
// Clients drive a PES6 match and the server observes: it is told the score, the
// clock and the phase, and cannot verify any of it. That is inherent to
// peer-to-peer play. What the server can do is refuse updates that make no sense
// for the current phase, and make sure a result is recorded exactly once.

use pes_world::model::{MatchPhase, Side};

/// Two seated players in a shared room, host first.
fn paired(w: &mut World) -> (ConnId, ConnId) {
    let a = seated(w, 1, LobbyId(2));
    let b = seated(w, 2, LobbyId(2));
    w.apply(Command::CreateRoom {
        conn: a,
        name: "room".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });
    (a, b)
}

/// Pull the match state out of an outcome.
///
/// Every command that changes match state broadcasts the new state, so reading it
/// from the outcome under test avoids issuing an extra command. An earlier version
/// of this helper probed with `ReportClock`, which is refused outside play and,
/// when accepted, overwrites the clock it was trying to read.
fn match_state_from(out: &pes_world::Outcome) -> pes_world::model::MatchState {
    out.effects
        .iter()
        .find_map(|e| match e {
            Effect::Broadcast {
                message: Message::RoomUpdated(detail),
                ..
            }
            | Effect::Send {
                message: Message::RoomUpdated(detail),
                ..
            } => Some(detail.match_state.clone()),
            _ => None,
        })
        .expect("a match update in this outcome")
}

#[test]
fn readiness_is_broadcast_to_the_rest_of_the_room() {
    // PES6 tells the other occupants and answers the sender on its own
    // packet: the captured session never sends `0x4371` to the player who
    // readied.
    let mut w = world();
    let (a, b) = paired(&mut w);

    let out = w.apply(Command::SetReady {
        conn: a,
        state: ReadyState::Ready,
    });
    let told = |target| {
        sent_to(&out.effects, target).iter().any(|m| {
            matches!(m, Message::ReadyChanged { profile, ready, code: 1 }
                         if *profile == ProfileId(1) && *ready)
        })
    };
    assert!(told(b), "{b} did not learn about readiness");
    assert!(!told(a), "{a} was told of its own readiness");
    assert!(sent_to(&out.effects, a)
        .iter()
        .any(|m| matches!(m, Message::ReadyAcknowledged)));
}

#[test]
fn a_match_needs_two_participants() {
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(2));
    w.apply(Command::CreateRoom {
        conn: a,
        name: "room".into(),
        password: None,
        capacity: None,
    });

    let out = w.apply(Command::StartMatch { conn: a });
    assert_eq!(rejected(&out.effects, a), Some(Reject::WrongPhase));
    assert!(out.events.is_empty(), "no match should have started");
}

#[test]
fn the_starter_alone_is_told_its_start_was_taken() {
    let mut w = world();
    let (a, b) = paired(&mut w);

    let out = w.apply(Command::StartMatch { conn: a });

    let acked = |conn| {
        sent_to(&out.effects, conn)
            .iter()
            .any(|m| matches!(m, Message::MatchStartAcknowledged))
    };
    assert!(acked(a), "the starter was not acknowledged");
    assert!(!acked(b), "{b} was acknowledged a start it did not make");
}

#[test]
fn starting_a_match_assigns_captains_and_emits_an_event() {
    let mut w = world();
    let (a, _b) = paired(&mut w);

    let out = w.apply(Command::StartMatch { conn: a });

    let started = out
        .events
        .iter()
        .find_map(|e| match e {
            Event::MatchStarted {
                match_id,
                home,
                away,
                ..
            } => Some((*match_id, *home, *away)),
            _ => None,
        })
        .expect("a MatchStarted event");
    assert_eq!(started.1, ProfileId(1), "host is home");
    assert_eq!(started.2, ProfileId(2), "joiner is away");

    assert_eq!(match_state_from(&out).phase, MatchPhase::TeamSelect);
}

#[test]
fn participation_does_not_gate_starting_a_match() {
    // Participation is a separate toggle from playing. A captured match from the
    // recorded session ran with the participant list empty, and sides came from
    // the player-settings command instead. An earlier version of this test
    // asserted the opposite and was wrong.
    let mut w = world();
    let (a, b) = paired(&mut w);
    w.apply(Command::SetParticipation {
        conn: b,
        participation: Participation::Spectating,
    });

    let out = w.apply(Command::StartMatch { conn: a });
    assert_eq!(
        rejected(&out.effects, a),
        None,
        "the match should still start"
    );
    assert!(out
        .events
        .iter()
        .any(|e| matches!(e, Event::MatchStarted { .. })));
}

#[test]
fn nobody_participates_until_they_say_so() {
    // The wire carries an absent value until an occupant toggles participation,
    // so the domain defaults the same way.
    let mut w = world();
    let (a, _b) = paired(&mut w);

    let out = w.apply(Command::RequestPeerAddresses { conn: a });
    let peers = sent_to(&out.effects, a)
        .into_iter()
        .find_map(|m| match m {
            Message::PeerAddresses { peers, .. } => Some(peers),
            _ => None,
        })
        .expect("addresses");
    assert!(peers.iter().all(|p| p.participant_slot.is_none()));
}

#[test]
fn toggling_participation_assigns_slots_in_order() {
    let mut w = world();
    let (a, b) = paired(&mut w);
    w.apply(Command::SetParticipation {
        conn: a,
        participation: Participation::Playing,
    });
    w.apply(Command::SetParticipation {
        conn: b,
        participation: Participation::Playing,
    });

    let out = w.apply(Command::RequestPeerAddresses { conn: a });
    let peers = sent_to(&out.effects, a)
        .into_iter()
        .find_map(|m| match m {
            Message::PeerAddresses { peers, .. } => Some(peers),
            _ => None,
        })
        .expect("addresses");
    assert_eq!(
        peers[0].participant_slot,
        Some(0),
        "first to participate is slot 0"
    );
    assert_eq!(peers[1].participant_slot, Some(1), "second is slot 1");
}

#[test]
fn the_side_assignment_decides_the_captains_and_the_extras() {
    let mut w = world();
    let (a, b) = paired(&mut w);
    let c = seated(&mut w, 3, LobbyId(2));
    w.apply(Command::JoinRoom {
        conn: c,
        room: RoomId(1),
        password: None,
    });
    w.apply(Command::StartMatch { conn: a });
    // The joiner is sent home and the owner away, with the third player on
    // the joiner's side.
    let slots = vec![
        SideAssignment {
            profile: ProfileId(2),
            side: Side::Home,
            leader: false,
        },
        SideAssignment {
            profile: ProfileId(1),
            side: Side::Away,
            leader: false,
        },
        SideAssignment {
            profile: ProfileId(3),
            side: Side::Home,
            leader: false,
        },
    ];
    let out = w.apply(Command::AssignSides {
        conn: a,
        slots,
        request: vec![0; 32],
    });
    let state = match_state_from(&out);
    assert_eq!(
        (state.home, state.away),
        (Some(ProfileId(2)), Some(ProfileId(1)))
    );
    assert_eq!(state.side_of(ProfileId(3)), Some(Side::Home));

    // The third player's pick does not replace its captain's.
    w.apply(Command::SelectTeam { conn: b, team: 7 });
    w.apply(Command::SelectTeam { conn: c, team: 99 });
    let out = w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    assert_eq!(match_state_from(&out).home_team, Some(7));
}

#[test]
fn a_team_line_reaches_only_its_side() {
    use pes_world::command::ChatRoute;
    let mut w = world();
    let (a, b) = paired(&mut w);
    let c = seated(&mut w, 3, LobbyId(2));
    w.apply(Command::JoinRoom {
        conn: c,
        room: RoomId(1),
        password: None,
    });
    w.apply(Command::StartMatch { conn: a });
    let slots = vec![
        SideAssignment {
            profile: ProfileId(1),
            side: Side::Home,
            leader: false,
        },
        SideAssignment {
            profile: ProfileId(2),
            side: Side::Away,
            leader: false,
        },
        SideAssignment {
            profile: ProfileId(3),
            side: Side::Home,
            leader: false,
        },
    ];
    w.apply(Command::AssignSides {
        conn: a,
        slots,
        request: vec![0; 32],
    });
    let out = w.apply(Command::ScopedChat {
        conn: c,
        route: ChatRoute::Team,
        echo: [0; 6],
        text: "hi".into(),
    });
    let heard = |conn| {
        out.effects.iter().any(|e| match e {
            Effect::Broadcast {
                conns,
                message: Message::ChatPosted(_),
            } => conns.contains(&conn),
            Effect::Send {
                conn: to,
                message: Message::ChatPosted(_),
            } => *to == conn,
            _ => false,
        })
    };
    assert!(heard(a) && heard(c), "the home side hears its line");
    assert!(!heard(b), "the away side does not");
}

#[test]
fn only_captains_choose_teams() {
    let mut w = world();
    let (a, b) = paired(&mut w);
    let c = seated(&mut w, 3, LobbyId(2));
    w.apply(Command::JoinRoom {
        conn: c,
        room: RoomId(1),
        password: None,
    });
    w.apply(Command::StartMatch { conn: a });

    w.apply(Command::SelectTeam { conn: a, team: 11 });
    w.apply(Command::SelectTeam { conn: b, team: 22 });
    // A third occupant is not a captain and must not overwrite a choice. On
    // PES6 it is answered as though its pick were taken: every team pick is
    // answered (inferred).
    let out = w.apply(Command::SelectTeam { conn: c, team: 99 });
    assert_eq!(rejected(&out.effects, c), None);
    let out = w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    let state = match_state_from(&out);
    assert_eq!(state.home_team, Some(11));
    assert_eq!(state.away_team, Some(22));
}

#[test]
fn goals_and_clock_before_play_starts_count_for_nothing_but_are_answered() {
    // Every goal and clock report is answered with zeros (inferred); before
    // kickoff nothing is counted.
    let mut w = world();
    let (a, _b) = paired(&mut w);
    w.apply(Command::StartMatch { conn: a });

    for cmd in [
        Command::ReportGoal {
            conn: a,
            side: Side::Home,
        },
        Command::ReportClock { conn: a, clock: 45 },
    ] {
        let out = w.apply(cmd);
        assert_eq!(rejected(&out.effects, a), None);
        assert!(!sent_to(&out.effects, a).is_empty(), "answered");
    }
    let out = w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    let state = match_state_from(&out);
    assert_eq!(
        (state.score().home, state.clock),
        (0, 0),
        "nothing counted before kickoff"
    );
}

#[test]
fn a_played_match_accumulates_a_score() {
    let mut w = world();
    let (a, b) = paired(&mut w);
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
    w.apply(Command::ReportGoal {
        conn: b,
        side: Side::Away,
    });
    w.apply(Command::ReportGoal {
        conn: a,
        side: Side::Home,
    });
    let out = w.apply(Command::ReportClock { conn: a, clock: 90 });

    let state = match_state_from(&out);
    assert_eq!(state.score().home, 2);
    assert_eq!(state.score().away, 1);
    assert_eq!(
        state.home_goals.0[0], 2,
        "both home goals fell in the first half"
    );
    assert_eq!(state.clock, 90);
}

#[test]
fn ending_a_match_records_the_result_once() {
    let mut w = world();
    let (a, _b) = paired(&mut w);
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

    let out = w.apply(Command::EndMatch { conn: a });
    let completed: Vec<_> = out
        .events
        .iter()
        .filter(|e| matches!(e, Event::MatchCompleted { .. }))
        .collect();
    assert_eq!(completed.len(), 1, "exactly one result");
    assert!(matches!(
        completed[0],
        Event::MatchCompleted { home, away, score: (1, 0), .. }
            if *home == ProfileId(1) && *away == ProfileId(2)
    ));

    // A second end must not record another result.
    let again = w.apply(Command::EndMatch { conn: a });
    assert!(
        !again
            .events
            .iter()
            .any(|e| matches!(e, Event::MatchCompleted { .. })),
        "result recorded twice"
    );
}

#[test]
fn every_match_of_a_series_is_recorded_and_leaving_the_results_ends_it() {
    let mut w = world();
    let (a, b) = paired(&mut w);
    for c in [a, b] {
        w.apply(Command::SetParticipation {
            conn: c,
            participation: pes_world::model::Participation::Playing,
        });
    }
    let completed = |out: &pes_world::Outcome| {
        out.events
            .iter()
            .filter(|e| matches!(e, Event::MatchCompleted { .. }))
            .count()
    };
    w.apply(Command::StartMatch { conn: a });
    w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    assert_eq!(
        completed(&w.apply(Command::ReportMatchState {
            conn: a,
            playing: false,
            state: 10
        })),
        1
    );

    for code in [3, 4] {
        // Play again, with new teams and then with the same ones.
        w.apply(Command::SetReady {
            conn: a,
            state: ReadyState::from_code(code),
        });
        w.apply(Command::ReportMatchState {
            conn: a,
            playing: true,
            state: 1,
        });
        let out = w.apply(Command::ReportMatchState {
            conn: a,
            playing: false,
            state: 10,
        });
        assert_eq!(
            completed(&out),
            1,
            "the match after play-again {code} is recorded"
        );
    }

    // One player leaves the results: the series is ending. Both: idle again.
    let out = w.apply(Command::SetReady {
        conn: b,
        state: ReadyState::from_code(0),
    });
    assert_eq!(match_state_from(&out).phase, MatchPhase::SeriesEnding);
    let out = w.apply(Command::SetReady {
        conn: a,
        state: ReadyState::from_code(0),
    });
    assert_eq!(match_state_from(&out).phase, MatchPhase::Idle);
}

#[test]
fn backing_out_before_kickoff_records_nothing() {
    let mut w = world();
    let (a, _b) = paired(&mut w);
    w.apply(Command::StartMatch { conn: a });
    let out = w.apply(Command::EndMatch { conn: a });
    assert!(
        !out.events
            .iter()
            .any(|e| matches!(e, Event::MatchCompleted { .. })),
        "a match nobody played was recorded"
    );
}

#[test]
fn the_final_whistle_records_the_result_and_halftime_does_not() {
    // PES6 reports halftime (2) and the second half (3) as match states and
    // the end as 10; its return to the menu comes after the end is recorded.
    let mut w = world();
    let (a, _b) = paired(&mut w);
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
    let completed = |out: &pes_world::Outcome| {
        out.events
            .iter()
            .filter(|e| matches!(e, Event::MatchCompleted { .. }))
            .count()
    };

    let half = w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 2,
    });
    assert_eq!(completed(&half), 0, "halftime is not the end");
    assert!(sent_to(&half.effects, a)
        .iter()
        .any(|m| matches!(m, Message::MatchStateAcknowledged)));

    let end = w.apply(Command::ReportMatchState {
        conn: a,
        playing: false,
        state: 10,
    });
    assert_eq!(completed(&end), 1, "the end records the result");

    let menu = w.apply(Command::EndMatch { conn: a });
    assert_eq!(
        completed(&menu),
        0,
        "the return to the menu does not record it again"
    );
}

#[test]
fn leaving_mid_match_records_an_abandonment_and_a_result() {
    // The player who walks out is named, because it counts against them, and the
    // match still produces a result so the opponent's record is not lost.
    let mut w = world();
    let (a, b) = paired(&mut w);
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

    let out = w.apply(Command::Disconnected { conn: b });

    assert!(
        out.events
            .iter()
            .any(|e| matches!(e, Event::MatchAbandoned { by, .. }
                                           if *by == ProfileId(2))),
        "abandonment should name the leaver: {:?}",
        out.events
    );
    assert!(
        out.events
            .iter()
            .any(|e| matches!(e, Event::MatchCompleted { score: (1, 0), .. })),
        "result should still be recorded: {:?}",
        out.events
    );
}

#[test]
fn leaving_a_room_with_no_match_records_nothing() {
    let mut w = world();
    let (_a, b) = paired(&mut w);
    let out = w.apply(Command::Disconnected { conn: b });
    assert!(!out.events.iter().any(|e| matches!(
        e,
        Event::MatchAbandoned { .. } | Event::MatchCompleted { .. }
    )));
}

#[test]
fn match_commands_from_outside_a_room_are_refused() {
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(2));
    for cmd in [
        Command::SetReady {
            conn: a,
            state: ReadyState::Ready,
        },
        Command::StartMatch { conn: a },
        Command::SelectTeam { conn: a, team: 1 },
        Command::ReportGoal {
            conn: a,
            side: Side::Home,
        },
        Command::EndMatch { conn: a },
    ] {
        let out = w.apply(cmd);
        assert!(
            matches!(
                sent_to(&out.effects, a).as_slice(),
                [Message::Rejected { .. }]
            ),
            "expected refusal"
        );
    }
}

// --- Title scoping --------------------------------------------------------
//
// Players of different titles cannot play each other: different binaries,
// different netcode. So a lobby belongs to one title, and a player must never be
// shown a lobby that joining could only fail on.

use pes_proto::Title;

/// A World hosting two titles at once, as a polyglot deployment would.
fn polyglot() -> World {
    World::new([
        LobbyConfig {
            id: LobbyId(1),
            name: "PES6 England".into(),
            capacity: 50,
            max_rooms: 10,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: Title::Pes6,
        },
        LobbyConfig {
            id: LobbyId(2),
            name: "WE2007 Japan".into(),
            capacity: 50,
            max_rooms: 10,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: Title::We2007,
        },
    ])
}

/// Seat a connection that speaks `title`.
fn seated_as(w: &mut World, n: u32, title: Title) -> ConnId {
    let conn = ConnId(n as u64);
    w.apply(Command::Connected { conn, title });
    w.apply(Command::Authenticated {
        conn,
        account: account(n),
        profiles: vec![profile(n)],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n as i32),
    });
    conn
}

fn listed_lobbies(w: &mut World, conn: ConnId) -> Vec<String> {
    let out = w.apply(Command::ListLobbies { conn });
    sent_to(&out.effects, conn)
        .into_iter()
        .find_map(|m| match m {
            Message::LobbyList(l) => Some(l.into_iter().map(|s| s.name).collect()),
            _ => None,
        })
        .expect("a lobby list")
}

#[test]
fn a_player_sees_only_lobbies_for_their_own_title() {
    let mut w = polyglot();
    let pes6 = seated_as(&mut w, 1, Title::Pes6);
    let we = seated_as(&mut w, 2, Title::We2007);

    assert_eq!(listed_lobbies(&mut w, pes6), vec!["PES6 England"]);
    assert_eq!(listed_lobbies(&mut w, we), vec!["WE2007 Japan"]);
}

#[test]
fn joining_another_titles_lobby_is_refused() {
    // Reported as absent rather than forbidden: from this client's side, a lobby
    // belonging to another game does not exist.
    let mut w = polyglot();
    let pes6 = seated_as(&mut w, 1, Title::Pes6);

    let out = w.apply(Command::JoinLobby {
        conn: pes6,
        lobby: LobbyId(2),
    });
    assert_eq!(rejected(&out.effects, pes6), Some(Reject::NoSuchLobby));
}

#[test]
fn two_titles_coexist_without_seeing_each_other() {
    let mut w = polyglot();
    let pes6 = seated_as(&mut w, 1, Title::Pes6);
    let we = seated_as(&mut w, 2, Title::We2007);

    let joined = w.apply(Command::JoinLobby {
        conn: pes6,
        lobby: LobbyId(1),
    });
    assert!(sent_to(&joined.effects, pes6)
        .iter()
        .any(|m| matches!(m, Message::LobbyJoined { .. })));
    // The other title's player learns nothing about an arrival they cannot play.
    assert!(sent_to(&joined.effects, we).is_empty());

    let joined = w.apply(Command::JoinLobby {
        conn: we,
        lobby: LobbyId(2),
    });
    assert!(sent_to(&joined.effects, we)
        .iter()
        .any(|m| matches!(m, Message::LobbyJoined { .. })));
    assert!(sent_to(&joined.effects, pes6).is_empty());
}

#[test]
fn chat_does_not_cross_titles() {
    let mut w = polyglot();
    let pes6 = seated_as(&mut w, 1, Title::Pes6);
    let we = seated_as(&mut w, 2, Title::We2007);
    w.apply(Command::JoinLobby {
        conn: pes6,
        lobby: LobbyId(1),
    });
    w.apply(Command::JoinLobby {
        conn: we,
        lobby: LobbyId(2),
    });

    let out = w.apply(Command::Chat {
        conn: pes6,
        text: "hello".into(),
    });
    assert!(sent_to(&out.effects, pes6)
        .iter()
        .any(|m| matches!(m, Message::ChatPosted(_))));
    assert!(
        sent_to(&out.effects, we).is_empty(),
        "chat reached a player of another title"
    );
}

// --- Relay policy -----------------------------------------------------------

/// Bring a connection into a lobby under a chosen account.
fn seated_with_account(w: &mut World, n: u32, lobby: LobbyId, acct: Account) -> ConnId {
    let conn = ConnId(n as u64);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn,
        account: acct,
        profiles: vec![profile(n)],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n as i32),
    });
    w.apply(Command::ReportAddresses {
        conn,
        addresses: addresses(n),
    });
    w.apply(Command::JoinLobby { conn, lobby });
    conn
}

fn relayed_flag(out: &pes_world::command::Outcome) -> Option<bool> {
    out.effects.iter().find_map(|e| match e {
        Effect::Send {
            message: Message::PeerAddresses { relay, .. },
            ..
        }
        | Effect::Broadcast {
            message: Message::PeerAddresses { relay, .. },
            ..
        } => Some(relay.is_some()),
        _ => None,
    })
}

/// Two ordinary players connect directly, which is what every deployment gets
/// until an operator changes something.
#[test]
fn a_room_of_direct_players_is_not_relayed() {
    let mut w = world();
    let host = seated_with_account(&mut w, 1, LobbyId(2), account(1));
    w.apply(Command::CreateRoom {
        conn: host,
        name: "room".into(),
        password: None,
        capacity: None,
    });
    let joiner = seated_with_account(&mut w, 2, LobbyId(2), account(2));
    let out = w.apply(Command::JoinRoom {
        conn: joiner,
        room: RoomId(1),
        password: None,
    });
    assert_eq!(relayed_flag(&out), Some(false));
    assert!(!w.room_is_relayed(LobbyId(2), RoomId(1)));
}

/// The rule the feature turns on: one affected player relays the whole match,
/// because the pair cannot connect directly whatever the other end looks like.
#[test]
fn one_relayed_player_relays_the_room() {
    let mut w = world();
    let host = seated_with_account(&mut w, 1, LobbyId(2), account(1));
    w.apply(Command::CreateRoom {
        conn: host,
        name: "room".into(),
        password: None,
        capacity: None,
    });
    let joiner = seated_with_account(&mut w, 2, LobbyId(2), relayed_account(2));
    let out = w.apply(Command::JoinRoom {
        conn: joiner,
        room: RoomId(1),
        password: None,
    });
    assert_eq!(
        relayed_flag(&out),
        Some(true),
        "the joiner cannot be reached directly"
    );
    assert!(w.room_is_relayed(LobbyId(2), RoomId(1)));
}

/// And it holds the other way round, since the host is just as likely to be the
/// one behind carrier-grade NAT.
#[test]
fn a_relayed_host_relays_the_room_too() {
    let mut w = world();
    let host = seated_with_account(&mut w, 1, LobbyId(2), relayed_account(1));
    w.apply(Command::CreateRoom {
        conn: host,
        name: "room".into(),
        password: None,
        capacity: None,
    });
    let joiner = seated_with_account(&mut w, 2, LobbyId(2), account(2));
    let out = w.apply(Command::JoinRoom {
        conn: joiner,
        room: RoomId(1),
        password: None,
    });
    assert_eq!(relayed_flag(&out), Some(true));
}

/// The decision follows who is actually in the room. A player leaving takes
/// their requirement with them, so the survivors stop paying for a relay they no
/// longer need.
#[test]
fn the_decision_follows_who_is_in_the_room() {
    let mut w = world();
    let host = seated_with_account(&mut w, 1, LobbyId(2), account(1));
    w.apply(Command::CreateRoom {
        conn: host,
        name: "room".into(),
        password: None,
        capacity: None,
    });
    let joiner = seated_with_account(&mut w, 2, LobbyId(2), relayed_account(2));
    w.apply(Command::JoinRoom {
        conn: joiner,
        room: RoomId(1),
        password: None,
    });
    assert!(w.room_is_relayed(LobbyId(2), RoomId(1)));

    w.apply(Command::LeaveRoom { conn: joiner });
    assert!(
        !w.room_is_relayed(LobbyId(2), RoomId(1)),
        "the requirement left with them"
    );
}

/// Off by default: a NAT type the client's own AddPeer would reject changes
/// nothing unless a deployment turns the rule on.
#[test]
fn nat_type_alone_does_not_relay_when_the_rule_is_off() {
    let mut w = world();
    let host = seated_with_account(&mut w, 1, LobbyId(2), account(1));
    w.apply(Command::CreateRoom {
        conn: host,
        name: "room".into(),
        password: None,
        capacity: None,
    });
    let joiner = seated_with_account(&mut w, 2, LobbyId(2), account(2));
    w.apply(Command::JoinRoom {
        conn: joiner,
        room: RoomId(1),
        password: None,
    });
    w.apply(Command::ReportAddresses {
        conn: joiner,
        addresses: PeerAddresses {
            ntl: Some(NtlAddresses {
                nat_type: 0,
                ..Default::default()
            }),
            ..Default::default()
        },
    });
    assert!(!w.room_is_relayed(LobbyId(2), RoomId(1)));
}

/// With the rule on, a participant whose own client would refuse the peer
/// (`nat_type & 0x10 == 0`, observed in PES 2013's `AddPeer`) relays the room
/// even with no account opted in by hand.
#[test]
fn nat_type_relays_the_room_when_the_rule_is_on() {
    let mut w = world();
    w.set_relay_auto_by_nat_type(true);
    let host = seated_with_account(&mut w, 1, LobbyId(2), account(1));
    w.apply(Command::CreateRoom {
        conn: host,
        name: "room".into(),
        password: None,
        capacity: None,
    });
    let joiner = seated_with_account(&mut w, 2, LobbyId(2), account(2));
    w.apply(Command::JoinRoom {
        conn: joiner,
        room: RoomId(1),
        password: None,
    });
    assert!(
        !w.room_is_relayed(LobbyId(2), RoomId(1)),
        "no NAT report yet"
    );

    w.apply(Command::ReportAddresses {
        conn: joiner,
        addresses: PeerAddresses {
            ntl: Some(NtlAddresses {
                nat_type: 0,
                ..Default::default()
            }),
            ..Default::default()
        },
    });
    assert!(
        w.room_is_relayed(LobbyId(2), RoomId(1)),
        "the joiner's own client would refuse this peer"
    );

    w.apply(Command::ReportAddresses {
        conn: joiner,
        addresses: PeerAddresses {
            ntl: Some(NtlAddresses {
                nat_type: 0x10,
                ..Default::default()
            }),
            ..Default::default()
        },
    });
    assert!(
        !w.room_is_relayed(LobbyId(2), RoomId(1)),
        "the bit that lets AddPeer accept a peer is set"
    );
}

/// The relayed peer list names the room's owner, because a relay leg runs between
/// two named ends and the runtime cannot build one from a bare flag. Record order
/// is not a substitute: nothing in the message guarantees it.
#[test]
fn the_relayed_peer_list_names_the_host() {
    let mut w = world();
    let host = seated_with_account(&mut w, 1, LobbyId(2), account(1));
    w.apply(Command::CreateRoom {
        conn: host,
        name: "room".into(),
        password: None,
        capacity: None,
    });
    let owner = w.active_profile(host).expect("the owner has a profile");
    let joiner = seated_with_account(&mut w, 2, LobbyId(2), relayed_account(2));
    let out = w.apply(Command::JoinRoom {
        conn: joiner,
        room: RoomId(1),
        password: None,
    });

    let named = out.effects.iter().find_map(|e| match e {
        Effect::Send {
            message: Message::PeerAddresses { relay, .. },
            ..
        }
        | Effect::Broadcast {
            message: Message::PeerAddresses { relay, .. },
            ..
        } => *relay,
        _ => None,
    });
    assert_eq!(named, Some(owner), "the host is the room owner");
    assert_eq!(w.relay_host(LobbyId(2), RoomId(1)), Some(owner));
}

/// A direct room names nobody, so the runtime has nothing to substitute and the
/// addresses go out as the clients reported them.
#[test]
fn a_direct_room_names_no_host() {
    let mut w = world();
    let host = seated_with_account(&mut w, 1, LobbyId(2), account(1));
    w.apply(Command::CreateRoom {
        conn: host,
        name: "room".into(),
        password: None,
        capacity: None,
    });
    assert_eq!(w.relay_host(LobbyId(2), RoomId(1)), None);
}

/// A room that does not exist is not relayed, rather than defaulting to on. The
/// expensive answer should never be the one a missing lookup produces.
#[test]
fn an_unknown_room_is_not_relayed() {
    let w = world();
    assert!(!w.room_is_relayed(LobbyId(2), RoomId(999)));
    assert!(!w.room_is_relayed(LobbyId(99), RoomId(1)));
}

/// Picking a team tells the room in the 2006 generation and nobody in the 2005
/// one, which is a difference in what the server does rather than in how a
/// message is spelled. Observed on both recorded sessions; see
/// `pes_proto::TitleSpec::publishes_team_selection`.
mod team_selection {
    use super::*;

    /// Two captains in a room, ready to pick.
    fn room_of_two(title: pes_proto::Title) -> (World, ConnId, ConnId) {
        let mut w = World::new([LobbyConfig {
            id: LobbyId(9),
            name: "Test".into(),
            capacity: 8,
            max_rooms: 4,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title,
        }]);
        let seat = |w: &mut World, n: u32| {
            let conn = ConnId(n as u64);
            w.apply(Command::Connected { conn, title });
            w.apply(Command::Authenticated {
                conn,
                account: account(n),
                profiles: vec![profile(n)],
            });
            w.apply(Command::SelectProfile {
                conn,
                profile: ProfileId(n as i32),
            });
            w.apply(Command::JoinLobby {
                conn,
                lobby: LobbyId(9),
            });
            conn
        };
        let host = seat(&mut w, 1);
        w.apply(Command::CreateRoom {
            conn: host,
            name: "room".into(),
            password: None,
            capacity: None,
        });
        let joiner = seat(&mut w, 2);
        w.apply(Command::JoinRoom {
            conn: joiner,
            room: RoomId(1),
            password: None,
        });
        // Captains are assigned when the match starts, and only a captain may
        // pick a team.
        w.apply(Command::StartMatch { conn: host });
        (w, host, joiner)
    }

    /// In both generations the acknowledgement goes to the picker alone.
    /// Broadcasting it would send a reply packet to a player who sent no
    /// request, and a reply id is what a client matches against something it is
    /// still waiting on.
    #[test]
    fn only_the_picker_is_acknowledged() {
        for title in [pes_proto::Title::Pes6, pes_proto::Title::Pes5] {
            let (mut w, host, joiner) = room_of_two(title);
            let out = w.apply(Command::SelectTeam {
                conn: host,
                team: 11,
            });
            assert!(
                sent_to(&out.effects, host)
                    .iter()
                    .any(|m| matches!(m, Message::TeamSelected { .. })),
                "{title}: the picker is answered",
            );
            assert!(
                !sent_to(&out.effects, joiner)
                    .iter()
                    .any(|m| matches!(m, Message::TeamSelected { .. })),
                "{title}: and nobody else is",
            );
        }
    }

    #[test]
    fn the_2006_generation_pushes_fresh_room_state_to_the_room() {
        let (mut w, host, joiner) = room_of_two(pes_proto::Title::Pes6);
        let out = w.apply(Command::SelectTeam {
            conn: host,
            team: 11,
        });
        assert!(
            sent_to(&out.effects, joiner)
                .iter()
                .any(|m| matches!(m, Message::RoomUpdated(_))),
            "the other captain sees the pick as it happens",
        );
        assert!(sent_to(&out.effects, host)
            .iter()
            .any(|m| matches!(m, Message::RoomUpdated(_))));
    }

    /// The 2005 generation keeps it private. The teams surface when the match
    /// starts.
    #[test]
    fn the_2005_generation_tells_nobody() {
        let (mut w, host, joiner) = room_of_two(pes_proto::Title::Pes5);
        let out = w.apply(Command::SelectTeam {
            conn: host,
            team: 11,
        });
        for conn in [host, joiner] {
            assert!(
                !sent_to(&out.effects, conn)
                    .iter()
                    .any(|m| matches!(m, Message::RoomUpdated(_))),
                "no room state push",
            );
        }
    }

    /// The pick still takes effect. A private change is not a discarded one.
    #[test]
    fn the_team_is_recorded_either_way() {
        for title in [pes_proto::Title::Pes6, pes_proto::Title::Pes5] {
            let (mut w, host, _) = room_of_two(title);
            let out = w.apply(Command::SelectTeam {
                conn: host,
                team: 11,
            });
            let recorded = sent_to(&out.effects, host)
                .into_iter()
                .find_map(|m| match m {
                    Message::TeamSelected { team, .. } => Some(team),
                    _ => None,
                });
            assert_eq!(recorded, Some(11), "{title}");
        }
    }
}

/// A process that resumes from storage numbers its matches after the highest
/// stored one, so a result keyed by id cannot land on an earlier match's row.
#[test]
fn a_restored_match_id_is_not_handed_out_again() {
    let mut w = world();
    w.restore_match_ids(41);
    let (a, _b) = paired(&mut w);

    let out = w.apply(Command::StartMatch { conn: a });
    let id = out
        .events
        .iter()
        .find_map(|e| match e {
            Event::MatchStarted { match_id, .. } => Some(*match_id),
            _ => None,
        })
        .expect("a MatchStarted event");
    assert_eq!(id.get(), 42);
}

#[test]
fn choosing_another_lobby_moves_a_fixed_binary_player() {
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(1));
    let out = w.apply(Command::JoinLobbyReportingAddresses {
        conn: a,
        lobby: LobbyId(2),
        addresses: addresses(1),
    });
    assert!(sent_to(&out.effects, a)
        .iter()
        .any(|m| matches!(m, Message::LobbyJoined { lobby, .. } if *lobby == LobbyId(2))));
    assert_eq!(rejected(&out.effects, a), None);
}

#[test]
fn a_player_entering_a_lobby_is_shown_its_chat_after_the_player_list() {
    let mut w = world();
    let a = seated(&mut w, 1, LobbyId(2));
    w.apply(Command::Chat {
        conn: a,
        text: "earlier".into(),
    });
    let b = seated(&mut w, 2, LobbyId(2));
    let out = w.apply(Command::ListLobbyUsers { conn: b });
    let lines: Vec<String> = sent_to(&out.effects, b)
        .into_iter()
        .filter_map(|m| match m {
            Message::ChatPosted(c) => Some(c.text),
            _ => None,
        })
        .collect();
    assert_eq!(lines, vec!["earlier".to_string()]);
    let again = w.apply(Command::ListLobbyUsers { conn: b });
    assert!(
        !sent_to(&again.effects, b)
            .iter()
            .any(|m| matches!(m, Message::ChatPosted(_))),
        "shown once"
    );
}

#[test]
fn a_match_is_dated_and_timed_and_the_profile_shows_it() {
    let mut w = world();
    let (a, _b) = paired(&mut w);
    w.set_now(1_000);
    w.apply(Command::StartMatch { conn: a });
    w.apply(Command::SelectTeam { conn: a, team: 42 });
    w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    w.set_now(1_600);
    let out = w.apply(Command::ReportMatchState {
        conn: a,
        playing: false,
        state: 10,
    });
    let record = out
        .events
        .iter()
        .find_map(|e| match e {
            Event::MatchCompleted {
                record: Some(r), ..
            } => Some(r.clone()),
            _ => None,
        })
        .expect("a record");
    assert_eq!((record.date, record.duration), (1_600, 600));
    assert_eq!(
        record.started_at, 1_000,
        "the real kickoff is on the record"
    );

    let out = w.apply(Command::GetProfileDetail {
        conn: a,
        profile: ProfileId(1),
    });
    let p = sent_to(&out.effects, a)
        .into_iter()
        .find_map(|m| match m {
            Message::ProfileDetail(p) => Some(p),
            _ => None,
        })
        .expect("a detail");
    assert_eq!(p.play_seconds, 600);
    assert_eq!(p.rank, 1, "a drawn match each: both share first place");
    assert_eq!(p.recent_teams, vec![42]);
}

#[test]
fn a_lag_out_before_kickoff_returns_the_room_to_idle_and_during_play_takes_the_player_out() {
    let mut w = world();
    let (a, b) = paired(&mut w);
    w.apply(Command::StartMatch { conn: a });
    let out = w.apply(Command::LagOut { conn: b });
    assert!(sent_to(&out.effects, b)
        .iter()
        .any(|m| matches!(m, Message::LagOutAcknowledged)));
    assert_eq!(match_state_from(&out).phase, MatchPhase::Idle);

    w.apply(Command::SetParticipation {
        conn: b,
        participation: pes_world::model::Participation::Playing,
    });
    w.apply(Command::StartMatch { conn: a });
    w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    let out = w.apply(Command::LagOut { conn: b });
    let slot = out.effects.iter().find_map(|e| match e {
        Effect::Broadcast {
            message: Message::ParticipationChanged { occupants },
            ..
        } => occupants
            .iter()
            .find(|o| o.profile == ProfileId(2))
            .map(|o| o.participant_slot),
        _ => None,
    });
    assert_eq!(slot, Some(None), "no longer taking part");
    assert_eq!(
        match_state_from(&out).phase,
        MatchPhase::Playing,
        "the match goes on"
    );
}

#[test]
fn kit_and_formation_wait_only_for_the_team_leaders() {
    let mut w = world();
    let (a, b) = paired(&mut w);
    let c = seated(&mut w, 3, LobbyId(2));
    w.apply(Command::JoinRoom {
        conn: c,
        room: RoomId(1),
        password: None,
    });
    for conn in [a, b, c] {
        w.apply(Command::SetParticipation {
            conn,
            participation: pes_world::model::Participation::Playing,
        });
    }
    w.apply(Command::StartMatch { conn: a });
    let slots = vec![
        SideAssignment {
            profile: ProfileId(1),
            side: Side::Home,
            leader: false,
        },
        SideAssignment {
            profile: ProfileId(2),
            side: Side::Away,
            leader: false,
        },
        SideAssignment {
            profile: ProfileId(3),
            side: Side::Home,
            leader: false,
        },
    ];
    w.apply(Command::AssignSides {
        conn: a,
        slots,
        request: vec![0; 32],
    });
    let everyone = |w: &mut World| {
        let mut last = None;
        for conn in [a, b, c] {
            last = Some(w.apply(Command::SetReady {
                conn,
                state: ReadyState::Ready,
            }));
        }
        match_state_from(&last.unwrap()).setup_step
    };
    assert_eq!(everyone(&mut w), 1, "side selection, everyone");
    assert_eq!(everyone(&mut w), 2, "match settings, everyone");
    w.apply(Command::SelectTeam { conn: a, team: 1 });
    w.apply(Command::SelectTeam { conn: b, team: 2 });
    assert_eq!(
        everyone(&mut w),
        3,
        "team selection, once both teams are chosen"
    );
    for step in [4, 5] {
        w.apply(Command::SetReady {
            conn: a,
            state: ReadyState::Ready,
        });
        let out = w.apply(Command::SetReady {
            conn: b,
            state: ReadyState::Ready,
        });
        assert_eq!(
            match_state_from(&out).setup_step,
            step,
            "the leaders alone move it on"
        );
    }
}

#[test]
fn a_second_player_on_a_side_is_counted_with_its_side() {
    let mut w = world();
    let (a, _b) = paired(&mut w);
    let c = seated(&mut w, 3, LobbyId(2));
    w.apply(Command::JoinRoom {
        conn: c,
        room: RoomId(1),
        password: None,
    });
    w.apply(Command::StartMatch { conn: a });
    let slots = vec![
        SideAssignment {
            profile: ProfileId(1),
            side: Side::Home,
            leader: false,
        },
        SideAssignment {
            profile: ProfileId(2),
            side: Side::Away,
            leader: false,
        },
        SideAssignment {
            profile: ProfileId(3),
            side: Side::Home,
            leader: false,
        },
    ];
    w.apply(Command::AssignSides {
        conn: a,
        slots,
        request: vec![0; 32],
    });
    w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    w.apply(Command::ReportGoal {
        conn: a,
        side: Side::Home,
    });
    let out = w.apply(Command::ReportMatchState {
        conn: a,
        playing: false,
        state: 10,
    });
    let record = out
        .events
        .iter()
        .find_map(|e| match e {
            Event::MatchCompleted {
                record: Some(r), ..
            } => Some(r.clone()),
            _ => None,
        })
        .expect("a record");
    assert_eq!(record.extras, vec![(ProfileId(3), Side::Home)]);
    let out = w.apply(Command::GetProfileDetail {
        conn: a,
        profile: ProfileId(3),
    });
    let p = sent_to(&out.effects, a)
        .into_iter()
        .find_map(|m| match m {
            Message::ProfileDetail(p) => Some(p),
            _ => None,
        })
        .expect("a detail");
    assert_eq!((p.stats.played, p.stats.won), (1, 1), "the home side won");
    assert_eq!(
        p.stats.rating, 0,
        "the captain's rating change is the captain's"
    );
}

fn left_mid_match(policy: pes_world::model::DisconnectPolicy) -> pes_world::Outcome {
    let mut w = world();
    w.set_disconnect_policy(policy);
    let (a, b) = paired(&mut w);
    w.apply(Command::StartMatch { conn: a });
    w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    w.apply(Command::ReportGoal {
        conn: b,
        side: Side::Away,
    });
    w.apply(Command::Disconnected { conn: a })
}

#[test]
fn a_disconnect_mid_match_follows_the_configured_policy() {
    use pes_world::model::DisconnectPolicy;
    let score = |out: &pes_world::Outcome| {
        out.events.iter().find_map(|e| match e {
            Event::MatchCompleted { score, .. } => Some(*score),
            _ => None,
        })
    };
    let abandoned = |out: &pes_world::Outcome| {
        out.events
            .iter()
            .any(|e| matches!(e, Event::MatchAbandoned { .. }))
    };
    let kept = left_mid_match(DisconnectPolicy::Score);
    assert_eq!(score(&kept), Some((0, 1)));
    let dropped = left_mid_match(DisconnectPolicy::Discard);
    assert_eq!(score(&dropped), None, "not recorded");
    assert!(abandoned(&dropped), "the disconnect still counts");
    let loss = left_mid_match(DisconnectPolicy::Loss {
        player: 0,
        opponent: 3,
    });
    assert_eq!(
        score(&loss),
        Some((0, 3)),
        "the home player left and loses 0-3"
    );
}

#[test]
fn a_no_stats_lobby_records_no_match_and_a_restricted_one_admits_its_divisions() {
    let mut w = World::new([
        LobbyConfig {
            id: LobbyId(1),
            name: "Training".into(),
            capacity: 10,
            max_rooms: 4,
            type_code: pes_world::model::LOBBY_TYPE_NO_STATS,
            title: pes_proto::Title::Pes6,
        },
        LobbyConfig {
            id: LobbyId(2),
            name: "Top".into(),
            capacity: 10,
            max_rooms: 4,
            type_code: 1 << 4,
            title: pes_proto::Title::Pes6,
        },
    ]);
    let a = seated(&mut w, 1, LobbyId(1));
    let b = seated(&mut w, 2, LobbyId(1));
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
    w.apply(Command::StartMatch { conn: a });
    w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    let out = w.apply(Command::ReportMatchState {
        conn: a,
        playing: false,
        state: 10,
    });
    assert!(
        !out.events
            .iter()
            .any(|e| matches!(e, Event::MatchCompleted { .. })),
        "not recorded"
    );

    // Division 1 only: a new player (division A) is kept out.
    let c = ConnId(3);
    w.apply(Command::Connected {
        conn: c,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn: c,
        account: pes_world::model::Account {
            id: UserId(3),
            display_name: Name::new("c"),
            external_id: None,
            relay: pes_world::model::RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(ProfileId(3), UserId(3), Name::new("c"))],
    });
    w.apply(Command::SelectProfile {
        conn: c,
        profile: ProfileId(3),
    });
    let out = w.apply(Command::JoinLobby {
        conn: c,
        lobby: LobbyId(2),
    });
    assert!(rejected(&out.effects, c).is_some());
}

#[test]
fn a_line_with_a_banned_word_is_replaced_with_the_warning() {
    let mut w = world();
    w.set_chat_filter(vec!["rude".into()], "removed".into());
    let a = seated(&mut w, 1, LobbyId(2));
    let out = w.apply(Command::Chat {
        conn: a,
        text: "a rude word".into(),
    });
    let text = sent_to(&out.effects, a).into_iter().find_map(|m| match m {
        Message::ChatPosted(c) => Some(c.text),
        _ => None,
    });
    assert_eq!(text.as_deref(), Some("[removed]"));
}

#[test]
fn hidden_stats_and_unstored_settings() {
    let mut w = world();
    w.set_hide_stats(true);
    w.set_store_settings(false);
    let (a, _b) = paired(&mut w);
    w.apply(Command::StartMatch { conn: a });
    w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    w.apply(Command::ReportMatchState {
        conn: a,
        playing: false,
        state: 10,
    });
    let out = w.apply(Command::GetProfileDetail {
        conn: a,
        profile: ProfileId(1),
    });
    let p = sent_to(&out.effects, a)
        .into_iter()
        .find_map(|m| match m {
            Message::ProfileDetail(p) => Some(p),
            _ => None,
        })
        .expect("a detail");
    assert_eq!(
        (p.stats.played, p.fixed_points()),
        (0, 0),
        "the record is not shown"
    );

    w.apply(Command::UploadSettings {
        conn: a,
        slot: 0,
        blob: vec![1],
    });
    w.apply(Command::UploadSettings {
        conn: a,
        slot: 1,
        blob: vec![2],
    });
    let out = w.apply(Command::RequestSettings { conn: a });
    let blobs = sent_to(&out.effects, a).into_iter().find_map(|m| match m {
        Message::Settings { blobs, .. } => Some(blobs),
        _ => None,
    });
    assert_eq!(blobs, Some(vec![]), "nothing stored");
}

#[test]
fn a_setup_that_loses_a_player_returns_the_room_to_idle() {
    let mut w = world();
    let (a, b) = paired(&mut w);
    for c in [a, b] {
        w.apply(Command::SetParticipation {
            conn: c,
            participation: pes_world::model::Participation::Playing,
        });
    }
    w.apply(Command::StartMatch { conn: a });
    let out = w.apply(Command::LeaveRoom { conn: b });
    assert_eq!(match_state_from(&out).phase, MatchPhase::Idle);
}

#[test]
fn a_profile_detail_naming_pid_zero_is_the_askers_own() {
    let mut w = world();
    let (a, _b) = paired(&mut w);
    let own = w.active_profile(a).expect("a selected profile");
    let out = w.apply(Command::GetProfileDetail {
        conn: a,
        profile: ProfileId(0),
    });
    let p = sent_to(&out.effects, a)
        .into_iter()
        .find_map(|m| match m {
            Message::ProfileDetail(p) => Some(p),
            _ => None,
        })
        .expect("answered, not refused");
    assert_eq!(p.id, own);
}

// --- Four participants -----------------------------------------------------

/// Four players in one room, all taking part, in join order a, b, c, d.
fn four_in_a_room(w: &mut World) -> [ConnId; 4] {
    let (a, b) = paired(w);
    let c = seated(w, 3, LobbyId(2));
    let d = seated(w, 4, LobbyId(2));
    for conn in [c, d] {
        w.apply(Command::JoinRoom {
            conn,
            room: RoomId(1),
            password: None,
        });
    }
    [a, b, c, d]
}

fn slot_of(profile: i32, side: Side, leader: bool) -> SideAssignment {
    SideAssignment {
        profile: ProfileId(profile),
        side,
        leader,
    }
}

#[test]
fn a_four_player_room_is_told_about_every_pair_and_names_all_four_at_the_start() {
    // READ (PES6 client): a match is a star around the first participant of
    // `0x4362`, and each other participant dials it with the seat it holds in
    // that list. The list is therefore every participant, in the order they
    // said they would play, and the first is the host.
    let mut w = world();
    let (a, b) = paired(&mut w);
    let c = seated(&mut w, 3, LobbyId(2));
    let d = seated(&mut w, 4, LobbyId(2));
    let join_c = w.apply(Command::JoinRoom {
        conn: c,
        room: RoomId(1),
        password: None,
    });
    let join_d = w.apply(Command::JoinRoom {
        conn: d,
        room: RoomId(1),
        password: None,
    });
    let arrivals = |out: &pes_world::Outcome, conn| {
        sent_to(&out.effects, conn)
            .into_iter()
            .filter_map(|m| match m {
                Message::PeerAddresses {
                    arrived: Some(who), ..
                } => Some(who),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // Everyone already present hears of each arrival (`0x4330`), which is what
    // puts the arrival in their link table; the arrival gets the run.
    assert_eq!(arrivals(&join_c, a), vec![ProfileId(3)]);
    assert_eq!(arrivals(&join_c, b), vec![ProfileId(3)]);
    for present in [a, b, c] {
        assert_eq!(arrivals(&join_d, present), vec![ProfileId(4)]);
    }
    let runs = peer_sets(&sent_to(&join_d.effects, d));
    assert_eq!(
        runs,
        vec![vec![ProfileId(1), ProfileId(2), ProfileId(3)]],
        "the last joiner is sent the three it joins"
    );

    // Toggling in the order c, a, d, b numbers the participants that way, and
    // that is the order of the start notice.
    for conn in [c, a, d, b] {
        w.apply(Command::SetParticipation {
            conn,
            participation: pes_world::model::Participation::Playing,
        });
    }
    let out = w.apply(Command::StartMatch { conn: a });
    for conn in [a, b, c, d] {
        let start = sent_to(&out.effects, conn)
            .into_iter()
            .find_map(|m| match m {
                Message::MatchStarting { participants } => Some(participants),
                _ => None,
            });
        assert_eq!(
            start,
            Some(vec![ProfileId(3), ProfileId(1), ProfileId(4), ProfileId(2)]),
            "every occupant hears the same four, host first"
        );
    }
}

#[test]
fn a_two_against_two_room_takes_its_captains_from_the_leader_flags() {
    // READ (PES6 client): the client flags the lowest-numbered eligible
    // participant of each side as its leader, and only a leader sends a team
    // pick. Slots 1 and 3 lead below, so the captains are players 1 and 3 and
    // not the first two slots.
    let mut w = world();
    let [a, b, c, d] = four_in_a_room(&mut w);
    for conn in [a, b, c, d] {
        w.apply(Command::SetParticipation {
            conn,
            participation: pes_world::model::Participation::Playing,
        });
    }
    w.apply(Command::StartMatch { conn: a });
    w.apply(Command::AssignSides {
        conn: a,
        slots: vec![
            slot_of(1, Side::Home, true),
            slot_of(2, Side::Home, false),
            slot_of(3, Side::Away, true),
            slot_of(4, Side::Away, false),
        ],
        request: vec![0; 32],
    });
    let everyone = |w: &mut World| {
        let mut last = None;
        for conn in [a, b, c, d] {
            last = Some(w.apply(Command::SetReady {
                conn,
                state: ReadyState::Ready,
            }));
        }
        match_state_from(&last.unwrap()).setup_step
    };
    assert_eq!(everyone(&mut w), 1, "side selection, everyone");
    assert_eq!(everyone(&mut w), 2, "match settings, everyone");
    let home_pick = w.apply(Command::SelectTeam { conn: a, team: 1 });
    assert_eq!(rejected(&home_pick.effects, a), None);
    let away_pick = w.apply(Command::SelectTeam { conn: c, team: 2 });
    assert_eq!(
        rejected(&away_pick.effects, c),
        None,
        "the away leader's pick is taken"
    );
    let state = match_state_from(&away_pick);
    assert_eq!(state.home, Some(ProfileId(1)));
    assert_eq!(state.away, Some(ProfileId(3)));
    assert_eq!(
        state.extras,
        vec![(ProfileId(2), Side::Home), (ProfileId(4), Side::Away)]
    );
    assert_eq!(
        everyone(&mut w),
        3,
        "team selection, once both leaders have chosen"
    );
    for step in [4, 5] {
        w.apply(Command::SetReady {
            conn: a,
            state: ReadyState::Ready,
        });
        let out = w.apply(Command::SetReady {
            conn: c,
            state: ReadyState::Ready,
        });
        assert_eq!(
            match_state_from(&out).setup_step,
            step,
            "the two leaders alone move kit and formation on"
        );
    }
}

#[test]
fn three_on_one_with_the_away_leader_last_still_picks_its_captains_by_flag() {
    // What a client's own balancing makes of four players nobody moved: all
    // on the home side, then the last one sent away as that side's leader
    // (READ, `0xa666f0`). Slot position would make player 2 the away captain.
    let mut w = world();
    let [a, b, c, d] = four_in_a_room(&mut w);
    for conn in [a, b, c, d] {
        w.apply(Command::SetParticipation {
            conn,
            participation: pes_world::model::Participation::Playing,
        });
    }
    w.apply(Command::StartMatch { conn: a });
    let out = w.apply(Command::AssignSides {
        conn: a,
        slots: vec![
            slot_of(1, Side::Home, true),
            slot_of(2, Side::Home, false),
            slot_of(3, Side::Home, false),
            slot_of(4, Side::Away, true),
        ],
        request: vec![0; 32],
    });
    let state = match_state_from(&out);
    assert_eq!(state.home, Some(ProfileId(1)));
    assert_eq!(state.away, Some(ProfileId(4)));
    let pick = w.apply(Command::SelectTeam { conn: d, team: 9 });
    assert_eq!(rejected(&pick.effects, d), None);
}

#[test]
fn a_request_that_flags_no_leader_keeps_the_first_two_slots_as_captains() {
    let mut w = world();
    let [a, b, c, d] = four_in_a_room(&mut w);
    for conn in [a, b, c, d] {
        w.apply(Command::SetParticipation {
            conn,
            participation: pes_world::model::Participation::Playing,
        });
    }
    w.apply(Command::StartMatch { conn: a });
    let out = w.apply(Command::AssignSides {
        conn: a,
        slots: vec![
            slot_of(2, Side::Away, false),
            slot_of(1, Side::Home, false),
            slot_of(3, Side::Home, false),
            slot_of(4, Side::Away, false),
        ],
        request: vec![0; 32],
    });
    let state = match_state_from(&out);
    assert_eq!(state.home, Some(ProfileId(1)));
    assert_eq!(state.away, Some(ProfileId(2)));
    assert_eq!(
        state.extras,
        vec![(ProfileId(3), Side::Home), (ProfileId(4), Side::Away)]
    );
}
