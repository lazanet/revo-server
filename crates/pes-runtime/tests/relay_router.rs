//! What each player is told to dial when a match has to be relayed.
//!
//! The property under test throughout: a relayed peer list must send the host
//! and each joiner to *opposite ends of the same leg*, and must never send a
//! joiner to another joiner's leg. Getting either wrong produces a match that
//! looks connected on the server and is silent on both clients.

use std::net::SocketAddr;

use pes_runtime::relay::{RelayAllocator, RelayLeg, RelayLegId, RelayRouter};
use pes_world::command::{Effect, Event, Message};
use pes_world::model::{PeerAddresses, PeerRecord, SocketAddrPair};
use pes_world::{ConnId, ProfileId, RoomId};

/// Hands out legs with predictable endpoints, so a test can name the address it
/// expects instead of reading it back from a socket. Binding real sockets would
/// test the relay datapath, which has its own tests; what is under test here is
/// which endpoint goes to whom.
struct FakeAllocator {
    next: u64,
    /// Legs never handed out, so a test can drive the exhausted path.
    remaining: usize,
    released: Vec<RelayLegId>,
    /// Legs the "relay" has reclaimed on its own, as its idle sweep does.
    reclaimed: std::rc::Rc<std::cell::RefCell<Vec<RelayLegId>>>,
}

impl FakeAllocator {
    fn with(remaining: usize) -> Self {
        Self {
            next: 1,
            remaining,
            released: Vec::new(),
            reclaimed: Default::default(),
        }
    }
}

impl RelayAllocator for FakeAllocator {
    fn take(&mut self) -> Option<RelayLeg> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        let n = self.next;
        self.next += 1;
        Some(RelayLeg {
            id: RelayLegId(n),
            joiner_endpoint: endpoint(100 + n as u16),
            host_endpoint: endpoint(200 + n as u16),
        })
    }

    fn release(&mut self, leg: RelayLegId) {
        self.released.push(leg);
    }

    fn is_live(&self, leg: RelayLegId) -> bool {
        !self.reclaimed.borrow().contains(&leg)
    }
}

fn endpoint(port: u16) -> SocketAddr {
    format!("203.0.113.7:{port}").parse().expect("literal")
}

/// A player's own reported addresses, distinct per profile so a substitution
/// that failed to happen is visible rather than coincidentally right.
fn reported(profile: i32) -> PeerAddresses {
    PeerAddresses {
        primary: SocketAddrPair {
            addr: format!("192.168.1.{profile}"),
            port: 5730,
        },
        secondary: SocketAddrPair {
            addr: format!("198.51.100.{profile}"),
            port: 5730,
        },
        ntl: None,
    }
}

fn record(profile: i32) -> PeerRecord {
    PeerRecord {
        profile: ProfileId(profile),
        addresses: reported(profile),
        participant_slot: Some(0),
    }
}

/// Profiles and connections are numbered alike, so `profile_of` is the identity.
fn profile_of(conn: ConnId) -> Option<ProfileId> {
    Some(ProfileId(conn.0 as i32))
}

const ROOM: RoomId = RoomId(1);
const HOST: ProfileId = ProfileId(1);

fn peer_list(to: u64, peers: Vec<PeerRecord>, relay: Option<ProfileId>) -> Effect {
    Effect::Send {
        conn: ConnId(to),
        message: Message::PeerAddresses {
            room: ROOM,
            peers,
            relay,
            arrived: None,
        },
    }
}

/// The peers as one recipient was told to dial them.
fn as_seen(effects: &[Effect], conn: u64) -> Vec<(i32, String, u16)> {
    effects
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                conn: c,
                message: Message::PeerAddresses { peers, .. },
            } if *c == ConnId(conn) => Some(peers.clone()),
            _ => None,
        })
        .expect("a peer list for that connection")
        .into_iter()
        .map(|p| {
            (
                p.profile.0,
                p.addresses.primary.addr,
                p.addresses.primary.port,
            )
        })
        .collect()
}

#[test]
fn a_direct_room_passes_through_untouched() {
    let mut router = RelayRouter::new(FakeAllocator::with(8));
    let effects = vec![peer_list(1, vec![record(1), record(2)], None)];
    let out = router.rewrite(effects.clone(), profile_of);
    assert_eq!(out, effects, "no relay asked for, nothing rewritten");
    assert_eq!(router.stats().legs_opened, 0);
}

#[test]
fn the_two_players_of_a_relayed_pair_dial_opposite_ends_of_one_leg() {
    let mut router = RelayRouter::new(FakeAllocator::with(8));
    let peers = vec![record(1), record(2)];
    let out = router.rewrite(
        vec![
            peer_list(1, peers.clone(), Some(HOST)),
            peer_list(2, peers, Some(HOST)),
        ],
        profile_of,
    );

    // One leg for the one joiner, and it is reused for both recipients.
    assert_eq!(router.stats().legs_opened, 1);

    // The host was told to dial the joiner at the leg's host endpoint.
    assert_eq!(
        as_seen(&out, 1),
        vec![
            (1, "192.168.1.1".into(), 5730),
            (2, "203.0.113.7".into(), 201)
        ]
    );
    // The joiner was told to dial the host at the leg's joiner endpoint.
    assert_eq!(
        as_seen(&out, 2),
        vec![
            (1, "203.0.113.7".into(), 101),
            (2, "192.168.1.2".into(), 5730)
        ]
    );
}

/// The record for the recipient itself is left alone. A client reads the list to
/// find everyone else; rewriting its own entry to a relay endpoint would tell it
/// to send its own traffic to itself through the server.
#[test]
fn nobody_is_pointed_at_their_own_relay_endpoint() {
    let mut router = RelayRouter::new(FakeAllocator::with(8));
    let peers = vec![record(1), record(2)];
    let out = router.rewrite(vec![peer_list(2, peers, Some(HOST))], profile_of);
    let seen = as_seen(&out, 2);
    assert_eq!(
        seen[1].1, "192.168.1.2",
        "the joiner's own entry is its own address"
    );
}

/// The star topology, and the one substitution that would be wrong. In a room of
/// three, the two joiners never dial each other, so their records in each other's
/// lists stay as reported. Pointing them at a leg would forward their traffic to
/// the host, which is not who they addressed.
#[test]
fn joiners_are_not_pointed_at_each_other() {
    let mut router = RelayRouter::new(FakeAllocator::with(8));
    let peers = vec![record(1), record(2), record(3)];
    let out = router.rewrite(vec![peer_list(2, peers, Some(HOST))], profile_of);
    let seen = as_seen(&out, 2);
    assert_eq!(seen[0].1, "203.0.113.7", "the host is relayed");
    assert_eq!(seen[2].1, "192.168.1.3", "the other joiner is not");
    assert_eq!(
        router.stats().legs_opened,
        2,
        "one leg per joiner, not per pair"
    );
}

/// Each joiner gets its own leg, and the host is given a different endpoint for
/// each of them. One shared endpoint would leave the host unable to tell the two
/// joiners apart, and the relay unable to route the reply.
#[test]
fn the_host_gets_a_distinct_endpoint_per_joiner() {
    let mut router = RelayRouter::new(FakeAllocator::with(8));
    let peers = vec![record(1), record(2), record(3)];
    let out = router.rewrite(vec![peer_list(1, peers, Some(HOST))], profile_of);
    let seen = as_seen(&out, 1);
    assert_ne!(seen[1].2, seen[2].2, "two joiners, two endpoints");
    assert_eq!(seen[1].2, 201);
    assert_eq!(seen[2].2, 202);
}

/// A broadcast of a relayed list becomes one send per recipient, because each
/// recipient's bytes now differ. The dispatcher's shared-body path cannot apply.
#[test]
fn a_relayed_broadcast_is_split_per_recipient() {
    let mut router = RelayRouter::new(FakeAllocator::with(8));
    let peers = vec![record(1), record(2), record(3)];
    let out = router.rewrite(
        vec![Effect::Broadcast {
            conns: vec![ConnId(1), ConnId(2), ConnId(3)],
            message: Message::PeerAddresses {
                room: ROOM,
                peers,
                relay: Some(HOST),
                arrived: None,
            },
        }],
        profile_of,
    );
    assert_eq!(out.len(), 3);
    assert!(out.iter().all(|e| matches!(e, Effect::Send { .. })));
    assert_eq!(
        as_seen(&out, 2)[0].2,
        101,
        "joiner 2 dials the host on its own leg"
    );
    assert_eq!(as_seen(&out, 3)[0].2, 102, "joiner 3 on a different one");
}

/// The same room asked twice gets the same endpoints. A client that re-requests
/// the peer list mid-match must not be handed a different port for a connection
/// it has already opened.
#[test]
fn asking_again_gives_the_same_endpoints() {
    let mut router = RelayRouter::new(FakeAllocator::with(8));
    let peers = vec![record(1), record(2)];
    let first = router.rewrite(vec![peer_list(2, peers.clone(), Some(HOST))], profile_of);
    let second = router.rewrite(vec![peer_list(2, peers, Some(HOST))], profile_of);
    assert_eq!(as_seen(&first, 2), as_seen(&second, 2));
    assert_eq!(
        router.stats().legs_opened,
        1,
        "no second leg for the same joiner"
    );
}

/// A player who leaves gives their leg back, without disturbing anyone else's.
#[test]
fn a_departing_player_releases_only_their_own_leg() {
    let mut router = RelayRouter::new(FakeAllocator::with(8));
    let full = vec![record(1), record(2), record(3)];
    let before = router.rewrite(vec![peer_list(1, full, Some(HOST))], profile_of);
    let joiner_three_endpoint = as_seen(&before, 1)[2].2;

    let after_leaving = vec![record(1), record(2)];
    let out = router.rewrite(vec![peer_list(1, after_leaving, Some(HOST))], profile_of);
    assert_eq!(router.stats().legs_closed, 1);
    assert_eq!(
        as_seen(&out, 1)[1].2,
        201,
        "the remaining joiner keeps its endpoint"
    );
    assert_ne!(joiner_three_endpoint, 201);
}

/// A new host means every leg is bound to the wrong end. Keeping them would
/// forward match traffic to a player who is no longer running the match.
#[test]
fn a_change_of_host_rebuilds_every_leg() {
    let mut router = RelayRouter::new(FakeAllocator::with(8));
    let peers = vec![record(1), record(2)];
    router.rewrite(vec![peer_list(1, peers.clone(), Some(HOST))], profile_of);
    let out = router.rewrite(vec![peer_list(2, peers, Some(ProfileId(2)))], profile_of);
    assert_eq!(
        router.stats().legs_closed,
        1,
        "the old host's leg was released"
    );
    assert_eq!(router.stats().legs_opened, 2);
    // Profile 2 is the host now, so its own record is untouched and profile 1
    // is the joiner it dials.
    let seen = as_seen(&out, 2);
    assert_eq!(seen[1].1, "192.168.1.2");
    assert_eq!(seen[0].2, 202, "the new leg's host endpoint");
}

/// Running dry is a fallback, not a failure. The players are introduced directly,
/// which is what would have happened with no relay at all, and the count is what
/// tells an operator the pool is too small.
#[test]
fn an_empty_pool_introduces_the_players_directly() {
    let mut router = RelayRouter::new(FakeAllocator::with(0));
    let peers = vec![record(1), record(2)];
    let out = router.rewrite(vec![peer_list(2, peers, Some(HOST))], profile_of);
    assert_eq!(
        as_seen(&out, 2),
        vec![
            (1, "192.168.1.1".into(), 5730),
            (2, "192.168.1.2".into(), 5730),
        ]
    );
    assert_eq!(router.stats().fallbacks, 1);
    assert_eq!(router.stats().legs_opened, 0);
}

/// Both the LAN and the WAN address are replaced. A client that prefers the LAN
/// one would otherwise dial the peer's unroutable address, which is the exact
/// path the relay exists to avoid.
#[test]
fn both_reported_addresses_are_replaced() {
    let mut router = RelayRouter::new(FakeAllocator::with(8));
    let peers = vec![record(1), record(2)];
    let out = router.rewrite(vec![peer_list(2, peers, Some(HOST))], profile_of);
    let Effect::Send {
        message: Message::PeerAddresses { peers, .. },
        ..
    } = &out[0]
    else {
        panic!("a send");
    };
    assert_eq!(peers[0].addresses.primary, peers[0].addresses.secondary);
    assert_eq!(peers[0].addresses.primary.port, 101);
}

/// A connection that has not selected a profile cannot be placed in the star, so
/// its copy goes out as reported instead of being pointed somewhere arbitrary.
#[test]
fn a_connection_with_no_profile_is_left_alone() {
    let mut router = RelayRouter::new(FakeAllocator::with(8));
    let peers = vec![record(1), record(2)];
    let out = router.rewrite(vec![peer_list(2, peers, Some(HOST))], |_| None);
    assert_eq!(as_seen(&out, 2)[0].1, "192.168.1.1");
}

/// A closed room gives its ports back at once. Without this they would be held
/// until the relay's own idle sweep noticed, which is minutes of a fixed port
/// range tied up after the match ended.
#[test]
fn a_closed_room_releases_its_legs() {
    let mut router = RelayRouter::new(FakeAllocator::with(8));
    let peers = vec![record(1), record(2), record(3)];
    router.rewrite(vec![peer_list(1, peers, Some(HOST))], profile_of);
    assert_eq!(router.relayed_rooms(), 1);

    router.observe(&[Event::RoomClosed { room: ROOM }]);
    assert_eq!(router.stats().legs_closed, 2);
    assert_eq!(router.relayed_rooms(), 0);
}

/// Everything that is not a relayed peer list is handed back untouched, in order.
#[test]
fn other_effects_survive_the_rewrite() {
    let mut router = RelayRouter::new(FakeAllocator::with(8));
    let effects = vec![
        Effect::Send {
            conn: ConnId(1),
            message: Message::RoomJoined {
                room: ROOM,
                match_time: None,
            },
        },
        peer_list(1, vec![record(1), record(2)], Some(HOST)),
        Effect::Disconnect { conn: ConnId(9) },
    ];
    let out = router.rewrite(effects, profile_of);
    assert_eq!(out.len(), 3);
    assert!(matches!(
        out[0],
        Effect::Send {
            message: Message::RoomJoined { .. },
            ..
        }
    ));
    assert!(matches!(out[2], Effect::Disconnect { conn: ConnId(9) }));
}

fn started(match_id: u64) -> Event {
    Event::MatchStarted {
        match_id: pes_world::MatchId(match_id),
        room: ROOM,
        home: HOST,
        away: ProfileId(2),
    }
}

fn completed(match_id: u64) -> Event {
    Event::MatchCompleted {
        match_id: pes_world::MatchId(match_id),
        home: HOST,
        away: ProfileId(2),
        score: (1, 0),
        record: None,
    }
}

/// The relay reclaims an idle pair without telling the router. A room that
/// waited past the idle timeout and then asks again must be given a new pair,
/// not the endpoints of one whose ports are gone.
#[test]
fn a_leg_the_relay_reclaimed_is_replaced_not_handed_out_again() {
    let allocator = FakeAllocator::with(8);
    let reclaimed = allocator.reclaimed.clone();
    let mut router = RelayRouter::new(allocator);
    let peers = vec![record(1), record(2)];
    let first = router.rewrite(vec![peer_list(2, peers.clone(), Some(HOST))], profile_of);
    assert_eq!(as_seen(&first, 2)[0].2, 101);

    reclaimed.borrow_mut().push(RelayLegId(1));
    let again = router.rewrite(vec![peer_list(2, peers, Some(HOST))], profile_of);
    assert_eq!(as_seen(&again, 2)[0].2, 102, "a fresh leg, not leg 1");
    assert_eq!(router.stats().legs_opened, 2);
    assert_eq!(router.stats().legs_closed, 1);
}

/// A player who leaves and rejoins gets a leg of their own again: the list sent
/// after they left released the old one, so the rejoin cannot be pointed at it.
#[test]
fn a_rejoining_player_is_not_given_the_leg_they_left() {
    let mut router = RelayRouter::new(FakeAllocator::with(8));
    router.rewrite(
        vec![peer_list(2, vec![record(1), record(2)], Some(HOST))],
        profile_of,
    );
    router.rewrite(vec![peer_list(1, vec![record(1)], Some(HOST))], profile_of);
    assert_eq!(router.stats().legs_closed, 1);
    let back = router.rewrite(
        vec![peer_list(2, vec![record(1), record(2)], Some(HOST))],
        profile_of,
    );
    assert_eq!(as_seen(&back, 2)[0].2, 102);
}

/// By default a finished match leaves the room's legs where they are: the
/// players were not necessarily told to ask for new endpoints.
#[test]
fn by_default_legs_outlive_a_match() {
    let mut router = RelayRouter::new(FakeAllocator::with(8));
    router.rewrite(
        vec![peer_list(2, vec![record(1), record(2)], Some(HOST))],
        profile_of,
    );
    router.observe(&[started(7), completed(7)]);
    assert_eq!(router.stats().legs_closed, 0);
    assert_eq!(router.relayed_rooms(), 1);
}

/// With the seam on, every way a match can end gives the room's legs back, and
/// the next list asked for gets new ones.
#[test]
fn with_the_seam_on_every_match_end_frees_the_legs() {
    for end in [
        completed(7),
        Event::MatchAbandoned {
            match_id: pes_world::MatchId(7),
            room: ROOM,
            by: ProfileId(2),
        },
        Event::MatchEndedEarly {
            room: ROOM,
            title: "pes6".into(),
            home: "a".into(),
            away: "b".into(),
            kicked_off: false,
        },
    ] {
        let mut router = RelayRouter::new(FakeAllocator::with(8)).with_release_on_match_end(true);
        let peers = vec![record(1), record(2)];
        router.rewrite(vec![peer_list(2, peers.clone(), Some(HOST))], profile_of);
        router.observe(&[started(7), end.clone()]);
        assert_eq!(router.stats().legs_closed, 1, "{end:?}");
        assert_eq!(router.relayed_rooms(), 0);
        let next = router.rewrite(vec![peer_list(2, peers, Some(HOST))], profile_of);
        assert_eq!(as_seen(&next, 2)[0].2, 102, "a new leg for the next match");
    }
}
