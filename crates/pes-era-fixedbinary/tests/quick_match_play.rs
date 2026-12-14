//! A PES6 quick match from team selection to the result screen, on the wire.
//!
//! The request bodies are the ones two retail clients sent (observed,
//! 2026-10-01); the replies are checked against the order the client reads
//! them in (`0xb6dd00` for `0x60d1`, `0xb6fb10` and its siblings for the
//! acknowledgements).

use pes_era_fixedbinary::{ids, Pes6Profile};
use pes_proto::Packet;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Command, Effect};
use pes_world::ids::{ConnId, LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, QuickMatchCriteria, RelayPolicy};
use pes_world::{Event, LobbyConfig, World};

fn seated(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(u64::from(n));
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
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

/// Send one packet as `conn` would: parse it, apply the command, render every
/// message addressed to `conn`. Returns the replies and the events.
fn send(
    w: &mut World,
    profile: &Pes6Profile,
    conn: ConnId,
    id: u16,
    body: &[u8],
) -> (Vec<(u16, Vec<u8>)>, Vec<Event>) {
    let Parsed::Command(command) = profile.parse(conn, &Packet::new(id, 1, body.to_vec())) else {
        panic!("{id:#06x} did not parse");
    };
    let outcome = w.apply(command);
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
    (
        out.iter().map(|(id, body)| (id, body.to_vec())).collect(),
        outcome.events,
    )
}

fn be32(b: &[u8], at: usize) -> i32 {
    i32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn be16(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

/// The `0x60d1` body as `0xb6dd00` reads it: a status, then four entries of
/// u32, u16, u32, u16 x4, u16, u16, then two of u32, u16, u32. Returns each
/// of the four entries' profile id, points added, points total, rating after
/// and rating before.
fn read_points_table(body: &[u8]) -> Vec<(i32, u16, i32, u16, u16)> {
    assert_eq!(body.len(), 112, "4 + 4 x 22 + 2 x 10");
    assert_eq!(
        be32(body, 0),
        0,
        "a status of zero is what lets the client read the rest"
    );
    (0..4)
        .map(|i| {
            let at = 4 + i * 22;
            (
                be32(body, at),
                be16(body, at + 4),
                be32(body, at + 6),
                be16(body, at + 18),
                be16(body, at + 20),
            )
        })
        .collect()
}

#[test]
fn a_played_quick_match_fills_the_result_screen() {
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }]);
    let profile = Pes6Profile::new();
    let (home, away) = (seated(&mut w, 3), seated(&mut w, 4));
    let criteria = QuickMatchCriteria {
        minutes: 10,
        similar_rating: false,
        chat: true,
        mode: 0,
        unranked: false,
    };
    w.apply(Command::QuickMatch {
        conn: home,
        criteria,
    });
    w.apply(Command::QuickMatch {
        conn: away,
        criteria,
    });

    // Bodies as captured.
    let zero = [0u8; 4];
    let (r, events) = send(&mut w, &profile, home, 0x6060, &[0x00, 0x00, 0xff, 0xff]);
    assert_eq!(r, vec![(0x6061, zero.to_vec())]);
    assert!(events
        .iter()
        .any(|e| matches!(e, Event::MatchStarted { .. })));
    let (r, _) = send(&mut w, &profile, away, 0x6060, &[0x00, 0x01, 0xff, 0xff]);
    assert_eq!(r, vec![(0x6061, zero.to_vec())]);
    let (r, _) = send(&mut w, &profile, home, 0x6070, &[0x01]);
    assert_eq!(r, vec![(0x6071, zero.to_vec())]);
    let (r, _) = send(&mut w, &profile, away, 0x6070, &[0x01]);
    assert_eq!(r, vec![(0x6071, zero.to_vec())]);
    let (r, _) = send(&mut w, &profile, home, 0x6090, &[0x00]);
    assert_eq!(r, vec![(0x6091, zero.to_vec())]);

    let (r, events) = send(&mut w, &profile, home, 0x60d0, &[]);
    assert!(events
        .iter()
        .any(|e| matches!(e, Event::MatchCompleted { score: (1, 0), .. })));
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].0, 0x60d1);
    let table = read_points_table(&r[0].1);
    assert_eq!(table[0].0, 3, "the home player first");
    assert_eq!(table[1].0, 4);
    assert!(table[0].1 > 0, "the winner is shown points gained");
    assert!(
        table[0].3 > table[0].4,
        "rating after is above rating before for the winner"
    );
    assert!(table[1].3 < table[1].4, "and below it for the loser");
    assert_eq!((table[2].0, table[3].0), (0, 0), "unused entries are empty");

    // The other player is shown the same table and nothing is recorded twice.
    let (r2, events) = send(&mut w, &profile, away, 0x60d0, &[]);
    assert!(!events
        .iter()
        .any(|e| matches!(e, Event::MatchCompleted { .. })));
    // The lobby is also told the search room is gone, on other ids.
    let table2: Vec<_> = r2.into_iter().filter(|(id, _)| *id == 0x60d1).collect();
    assert_eq!(table2, r);
}

#[test]
fn a_goal_for_the_second_seat_is_reported_by_the_first_and_counts_for_away() {
    // READ (0xa64250): only the client in participant slot 0, the first seat,
    // sends goals, and its byte is 1 when the other side scores. So the away
    // player's goal arrives from the home client as 1.
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }]);
    let profile = Pes6Profile::new();
    let (home, away) = (seated(&mut w, 3), seated(&mut w, 4));
    let criteria = QuickMatchCriteria {
        minutes: 10,
        similar_rating: false,
        chat: true,
        mode: 0,
        unranked: false,
    };
    w.apply(Command::QuickMatch {
        conn: home,
        criteria,
    });
    w.apply(Command::QuickMatch {
        conn: away,
        criteria,
    });
    send(&mut w, &profile, home, 0x6060, &[0x00, 0x00, 0xff, 0xff]);
    send(&mut w, &profile, away, 0x6060, &[0x00, 0x01, 0xff, 0xff]);
    send(&mut w, &profile, home, 0x6070, &[0x01]);
    send(&mut w, &profile, away, 0x6070, &[0x01]);
    send(&mut w, &profile, home, 0x6090, &[0x01]);
    let (_, events) = send(&mut w, &profile, home, 0x60d0, &[]);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::MatchCompleted { score: (0, 1), .. })),
        "{events:?}"
    );
}

#[test]
fn the_state_and_link_reports_parse_and_are_acknowledged_on_their_own_ids() {
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }]);
    let profile = Pes6Profile::new();
    let a = seated(&mut w, 3);
    for (request, body) in [
        (ids::QUICK_MATCH_STATE, vec![1u8]),
        (ids::QUICK_MATCH_LINK_LOST, vec![]),
    ] {
        let (r, _) = send(&mut w, &profile, a, request, &body);
        assert_eq!(r, vec![(request + 1, vec![0; 4])], "{request:#06x}");
    }
}

#[test]
fn a_team_report_without_its_team_is_malformed() {
    let profile = Pes6Profile::new();
    let parsed = profile.parse(ConnId(1), &Packet::new(ids::QUICK_MATCH_TEAM, 1, vec![0]));
    assert!(matches!(parsed, Parsed::Malformed));
}

fn paired_world() -> (World, Pes6Profile, ConnId, ConnId) {
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }]);
    let (home, away) = (seated(&mut w, 3), seated(&mut w, 4));
    let criteria = QuickMatchCriteria {
        minutes: 10,
        similar_rating: false,
        chat: true,
        mode: 0,
        unranked: false,
    };
    w.apply(Command::QuickMatch {
        conn: home,
        criteria,
    });
    w.apply(Command::QuickMatch {
        conn: away,
        criteria,
    });
    (w, Pes6Profile::new(), home, away)
}

/// What `watcher` is sent when `from` sends one packet (or, with `id` 0,
/// when `from`'s connection closes): every packet rendered for `watcher`.
fn seen_by(
    w: &mut World,
    profile: &Pes6Profile,
    from: ConnId,
    id: u16,
    body: &[u8],
    watcher: ConnId,
) -> Vec<(u16, Vec<u8>)> {
    let command = if id == 0 {
        Command::Disconnected { conn: from }
    } else {
        let Parsed::Command(command) = profile.parse(from, &Packet::new(id, 1, body.to_vec()))
        else {
            panic!("{id:#06x} did not parse");
        };
        command
    };
    let outcome = w.apply(command);
    let mut out = PacketBuf::new();
    for effect in &outcome.effects {
        match effect {
            Effect::Send { conn: c, message } if *c == watcher => profile.render(message, &mut out),
            Effect::Broadcast { conns, message } if conns.contains(&watcher) => {
                profile.render(message, &mut out)
            }
            _ => {}
        }
    }
    out.iter().map(|(id, body)| (id, body.to_vec())).collect()
}

fn opponent_left(packets: &[(u16, Vec<u8>)]) -> bool {
    packets
        .iter()
        .any(|(id, _)| *id == ids::QUICK_MATCH_LINK_LOST)
}

#[test]
fn the_match_settings_are_relayed_to_the_other_player() {
    // READ: one sender (0xa55a00) sends 0x6040 or the room's 0x4350, and a
    // received 0x6040 takes 0x4350's handler; the room relays 0x4350.
    let (mut w, profile, home, away) = paired_world();
    let mut settings = vec![0, 0, 0, 1, 0, 0, 0, 2];
    settings.extend((0..64).map(|i| i as u8));
    let to_away = seen_by(
        &mut w,
        &profile,
        home,
        ids::QUICK_MATCH_SETTINGS,
        &settings,
        away,
    );
    assert_eq!(to_away, vec![(ids::QUICK_MATCH_SETTINGS, settings.clone())]);
    let to_home = seen_by(
        &mut w,
        &profile,
        home,
        ids::QUICK_MATCH_SETTINGS,
        &settings,
        home,
    );
    assert_eq!(
        to_home,
        vec![(ids::QUICK_MATCH_SETTINGS + 1, vec![0; 4])],
        "the sender's own u32 status"
    );
}

#[test]
fn backing_out_of_the_setup_tells_the_player_who_stayed() {
    // Observed 2026-10-04: one player went back to the lobby from team
    // selection and the other stayed at "Kit selection [1/4]" for good.
    let (mut w, profile, home, away) = paired_world();
    seen_by(
        &mut w,
        &profile,
        home,
        ids::QUICK_MATCH_SETTINGS,
        &[0; 72],
        away,
    );
    seen_by(
        &mut w,
        &profile,
        home,
        ids::QUICK_MATCH_TEAM,
        &[0, 0, 0xff, 0xff],
        away,
    );
    // The leaver asks what the match did, as a client back at its menu does.
    let to_away = seen_by(&mut w, &profile, home, ids::QUICK_MATCH_END, &[], away);
    assert_eq!(
        to_away,
        vec![(ids::QUICK_MATCH_LINK_LOST, vec![])],
        "0xb6fd50 reads no body"
    );
    // The leaver is not told about itself, and the one who stayed, coming back
    // in turn, starts no new match and tells the leaver nothing.
    let back = seen_by(&mut w, &profile, away, ids::QUICK_MATCH_END, &[], home);
    assert!(!opponent_left(&back), "{back:?}");
}

#[test]
fn a_dropped_connection_during_the_setup_tells_the_player_who_stayed() {
    let (mut w, profile, home, away) = paired_world();
    seen_by(
        &mut w,
        &profile,
        away,
        ids::QUICK_MATCH_TEAM,
        &[0, 1, 0xff, 0xff],
        home,
    );
    let to_home = seen_by(&mut w, &profile, away, 0, &[], home);
    assert!(opponent_left(&to_home), "{to_home:?}");
}

#[test]
fn a_lost_link_during_the_setup_is_told_to_the_other_player_once() {
    let (mut w, profile, home, away) = paired_world();
    seen_by(
        &mut w,
        &profile,
        home,
        ids::QUICK_MATCH_TEAM,
        &[0, 0, 0xff, 0xff],
        away,
    );
    let to_away = seen_by(
        &mut w,
        &profile,
        home,
        ids::QUICK_MATCH_LINK_LOST,
        &[],
        away,
    );
    assert!(opponent_left(&to_away), "{to_away:?}");
    let again = seen_by(&mut w, &profile, home, 0, &[], away);
    assert!(
        !opponent_left(&again),
        "the setup was already left: {again:?}"
    );
}

#[test]
fn a_played_match_ends_with_no_notice() {
    let (mut w, profile, home, away) = paired_world();
    seen_by(
        &mut w,
        &profile,
        home,
        ids::QUICK_MATCH_TEAM,
        &[0, 0, 0xff, 0xff],
        away,
    );
    seen_by(
        &mut w,
        &profile,
        away,
        ids::QUICK_MATCH_TEAM,
        &[0, 1, 0xff, 0xff],
        home,
    );
    seen_by(&mut w, &profile, home, ids::QUICK_MATCH_READY, &[1], away);
    seen_by(&mut w, &profile, away, ids::QUICK_MATCH_READY, &[1], home);
    let to_away = seen_by(&mut w, &profile, home, ids::QUICK_MATCH_END, &[], away);
    assert!(!opponent_left(&to_away), "{to_away:?}");
    let to_home = seen_by(&mut w, &profile, away, ids::QUICK_MATCH_END, &[], home);
    assert!(!opponent_left(&to_home), "{to_home:?}");
}

#[test]
fn the_sides_options_and_ready_byte_are_relayed_to_the_other_player() {
    // READ: 0x60a2's parser (0xb6f2c0) reads a u8 and then the two entries
    // 0x60a0 carries; 0x60b2's (0xb6f640) the sixteen bytes 0x60b0 carries;
    // 0x6072's (0xb6f8e0) a u32 profile id and the ready byte.
    let (mut w, profile, home, away) = paired_world();
    let sides: Vec<u8> = [
        &3i32.to_be_bytes()[..],
        &[0, 1, 0, 0],
        &4i32.to_be_bytes()[..],
        &[1, 1, 0, 0],
    ]
    .concat();
    let to_away = seen_by(&mut w, &profile, home, ids::QUICK_MATCH_SIDES, &sides, away);
    assert_eq!(
        to_away,
        vec![(ids::QUICK_MATCH_SIDES_RELAY, [&[0u8][..], &sides].concat())]
    );
    let to_home = seen_by(&mut w, &profile, home, ids::QUICK_MATCH_SIDES, &sides, home);
    assert_eq!(to_home, vec![(ids::QUICK_MATCH_SIDES + 1, vec![0; 4])]);

    let options: Vec<u8> = (1..=16).collect();
    let to_away = seen_by(
        &mut w,
        &profile,
        away,
        ids::QUICK_MATCH_OPTIONS,
        &options,
        home,
    );
    assert_eq!(
        to_away,
        vec![(ids::QUICK_MATCH_OPTIONS_RELAY, options.clone())]
    );

    let to_away = seen_by(&mut w, &profile, home, ids::QUICK_MATCH_READY, &[1], away);
    assert_eq!(
        to_away,
        vec![(
            ids::QUICK_MATCH_READY_NOTICE,
            [&3i32.to_be_bytes()[..], &[1]].concat()
        )]
    );
    let to_home = seen_by(&mut w, &profile, home, ids::QUICK_MATCH_READY, &[1], home);
    assert_eq!(
        to_home,
        vec![(ids::QUICK_MATCH_READY + 1, vec![0; 4])],
        "the sender hears only its status"
    );
}

#[test]
fn a_pes6_player_who_drops_after_full_time_is_still_charged() {
    // The full-time exit rule belongs to the PES5 family, whose clients send
    // no end report; PES6 reports its end with `0x60d0`.
    let (mut w, profile, home, away) = paired_world();
    w.set_now(1000);
    for (conn, side) in [(home, 0u8), (away, 1)] {
        send(
            &mut w,
            &profile,
            conn,
            ids::QUICK_MATCH_TEAM,
            &[0, side, 0xff, 0xff],
        );
    }
    for conn in [home, away] {
        send(&mut w, &profile, conn, ids::QUICK_MATCH_READY, &[1]);
    }
    w.set_now(1000 + 3600);
    let out = w.apply(Command::Disconnected { conn: home });
    let normal = out.events.iter().any(|e| {
        matches!(e, Event::MatchCompleted { record: Some(r), .. }
            if r.reason == pes_world::command::MatchEndReason::Normal)
    });
    assert!(!normal, "{:?}", out.events);
    assert!(
        out.events.iter().any(|e| matches!(
            e,
            Event::MatchCompleted { .. } | Event::MatchAbandoned { .. }
        )),
        "the drop is charged: {:?}",
        out.events
    );
}
