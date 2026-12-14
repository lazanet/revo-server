//! PES5's own quick match (`0x4a0x`), on the wire.
//!
//! The request ids and the reading of each reply come from `pes5.exe`
//! (docs/pes5-pes6-parity.md, "What the client does with a quick match"):
//! three empty requests, and replies of one u32 each except the `0x4a11`
//! opponent record.

use pes_era_fixedbinary::pes5::QUICK_OPPONENT_LEN;
use pes_era_fixedbinary::profile_pes5::Pes5Profile;
use pes_proto::Packet;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Command, Effect};
use pes_world::ids::{ConnId, LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::World;

/// Packets rendered per connection: (id, body) pairs.
type Rendered = Vec<(ConnId, Vec<(u16, Vec<u8>)>)>;

const SEARCH: u16 = 0x4a00;
const CANCEL: u16 = 0x4a02;
const OPPONENT: u16 = 0x4a10;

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

fn world() -> World {
    World::new([pes_world::LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes5,
    }])
}

/// Parse one request as `conn` sent it, apply it, and render everything the
/// World addressed to each of `watch`, in order.
fn send(w: &mut World, conn: ConnId, id: u16, watch: &[ConnId]) -> Rendered {
    send_body(w, conn, id, &[], watch)
}

fn send_body(
    w: &mut World,
    conn: ConnId,
    id: u16,
    packet_body: &[u8],
    watch: &[ConnId],
) -> Rendered {
    let profile = Pes5Profile::new();
    let Parsed::Command(command) = profile.parse(conn, &Packet::new(id, 1, packet_body.to_vec()))
    else {
        panic!("{id:#06x} did not parse into a command");
    };
    let outcome = w.apply(command);
    watch
        .iter()
        .map(|c| {
            let mut out = PacketBuf::new();
            for effect in &outcome.effects {
                match effect {
                    Effect::Send { conn: to, message } if to == c => {
                        profile.render(message, &mut out)
                    }
                    Effect::Broadcast { conns, message } if conns.contains(c) => {
                        profile.render(message, &mut out)
                    }
                    _ => {}
                }
            }
            (
                *c,
                out.iter().map(|(id, body)| (id, body.to_vec())).collect(),
            )
        })
        .collect()
}

fn ids_of(replies: &[(u16, Vec<u8>)]) -> Vec<u16> {
    replies.iter().map(|(id, _)| *id).collect()
}

fn body(replies: &[(u16, Vec<u8>)], id: u16) -> &[u8] {
    &replies
        .iter()
        .find(|(i, _)| *i == id)
        .unwrap_or_else(|| panic!("no {id:#06x} in {replies:?}"))
        .1
}

#[test]
fn a_lone_searcher_is_told_it_is_searching_and_a_cancel_ends_it() {
    let mut w = world();
    let a = seated(&mut w, 1);
    let r = send(&mut w, a, SEARCH, &[a]);
    assert_eq!(ids_of(&r[0].1), vec![0x4a01]);
    assert_eq!(
        body(&r[0].1, 0x4a01),
        &[0, 0, 0, 0],
        "0 is the accepted status"
    );

    let r = send(&mut w, a, CANCEL, &[a]);
    // The lobby is then told the search's room is gone (0x4306), which the
    // searcher, a lobby member, hears as well.
    assert_eq!(ids_of(&r[0].1)[0], 0x4a03, "the answer comes first");
    assert_eq!(
        body(&r[0].1, 0x4a03),
        &[0, 0, 0, 0],
        "the client waits for a 0 here"
    );
}

#[test]
fn a_cancel_with_no_search_is_still_answered() {
    let mut w = world();
    let a = seated(&mut w, 1);
    let r = send(&mut w, a, CANCEL, &[a]);
    assert_eq!(ids_of(&r[0].1), vec![0x4a03]);
}

#[test]
fn two_searchers_are_paired_and_each_gets_the_other() {
    let mut w = world();
    let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
    send(&mut w, a, SEARCH, &[a]);
    let r = send(&mut w, b, SEARCH, &[a, b]);
    let (to_a, to_b) = (&r[0].1, &r[1].1);
    assert_eq!(
        ids_of(to_a),
        vec![0x4a04],
        "the waiting player is told an opponent was found"
    );
    assert_eq!(body(to_a, 0x4a04), &[0, 0, 0, 0]);
    assert_eq!(
        ids_of(to_b),
        vec![0x4a01, 0x4a04],
        "the acknowledgement comes first"
    );

    let ra = send(&mut w, a, OPPONENT, &[a]);
    let rb = send(&mut w, b, OPPONENT, &[b]);
    let (ba, bb) = (body(&ra[0].1, 0x4a11), body(&rb[0].1, 0x4a11));
    assert_eq!(
        (ba.len(), bb.len()),
        (QUICK_OPPONENT_LEN, QUICK_OPPONENT_LEN)
    );
    assert_eq!(ba[0], 1, "the player who searched first is the host");
    assert_eq!(bb[0], 0);
    assert_eq!(
        i32::from_be_bytes([ba[1], ba[2], ba[3], ba[4]]),
        2,
        "a is shown b"
    );
    assert_eq!(&ba[5..7], b"p2");
    assert_eq!(
        i32::from_be_bytes([bb[1], bb[2], bb[3], bb[4]]),
        1,
        "b is shown a"
    );
    assert_eq!(
        ids_of(&ra[0].1),
        vec![0x4a11, 0x4330],
        "the opponent record is followed by the room member packet"
    );
    assert_eq!(ids_of(&rb[0].1), vec![0x4a11, 0x4330]);
}

#[test]
fn asking_for_an_opponent_with_nobody_paired_ends_the_search() {
    let mut w = world();
    let a = seated(&mut w, 1);
    send(&mut w, a, SEARCH, &[a]);
    let r = send(&mut w, a, OPPONENT, &[a]);
    assert_eq!(ids_of(&r[0].1), vec![0x4a03]);
    assert_eq!(
        body(&r[0].1, 0x4a03),
        &[0, 0, 0, 1],
        "not 0: the client takes it as the end"
    );
}

#[test]
fn a_partner_who_cancelled_after_pairing_leaves_no_opponent() {
    let mut w = world();
    let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
    send(&mut w, a, SEARCH, &[a]);
    send(&mut w, b, SEARCH, &[b]);
    send(&mut w, a, CANCEL, &[a]);
    let r = send(&mut w, b, OPPONENT, &[b]);
    assert_eq!(ids_of(&r[0].1), vec![0x4a03]);
    assert_eq!(body(&r[0].1, 0x4a03), &[0, 0, 0, 1]);
}

#[test]
fn a_searcher_who_is_in_no_lobby_is_refused_as_before() {
    let mut w = world();
    let conn = ConnId(9);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes5,
    });
    let r = send(&mut w, conn, SEARCH, &[conn]);
    assert_eq!(ids_of(&r[0].1), vec![0x4a01]);
    assert_eq!(
        body(&r[0].1, 0x4a01),
        &[0, 0, 0, 1],
        "the client's \"Could not find an opponent\""
    );
}

#[test]
fn the_hosts_settings_reach_the_guest_while_both_still_hold_the_reservation() {
    let mut w = world();
    let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
    send(&mut w, a, SEARCH, &[a]);
    send(&mut w, b, SEARCH, &[b]);
    let settings: Vec<u8> = (0..72).collect();
    let r = send_body(&mut w, a, 0x4350, &settings, &[a, b]);
    assert!(
        r[0].1.is_empty(),
        "the host is not sent its own settings back"
    );
    assert_eq!(r[1].1, vec![(0x4350, settings)], "the guest is");
}
