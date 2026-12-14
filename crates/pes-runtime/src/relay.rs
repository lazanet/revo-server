//! Substituting relay endpoints into the addresses a client is given.
//!
//! The World decides that a room has to be relayed and names the host; see
//! [`pes_world::command::Message::PeerAddresses`]. It cannot do more than that,
//! because allocating a relay endpoint means binding a socket and the World does
//! no I/O. This is where the decision is carried out: on the way from the World
//! to the dispatcher, each recipient's copy of the peer list has the addresses it
//! would have dialled directly replaced with an endpoint on this server.
//!
//! # One leg per joiner, not one per room
//!
//! Match topology in this family is a star: every player connects to the host and
//! no joiner talks to another joiner. So the unit of relaying is a directed pair,
//! host to one joiner, and a room of four players needs three legs. Each leg has
//! two endpoints and they are not interchangeable - the host is told to dial one
//! and the joiner the other - which is why the message names the host instead of
//! carrying a flag. Guessing the host from record order would be a silent, wrong
//! answer whenever the order changed.
//!
//! # What this costs
//!
//! Every recipient of a relayed peer list gets different bytes, so the broadcast
//! body sharing in [`crate::dispatch`] cannot apply and a relayed broadcast is
//! split into one send per recipient here. That is the same trade reply
//! correlation already makes, and peer lists are sent once per room membership
//! change rather than per packet of match traffic.
//!
//! # When there is no endpoint to hand out
//!
//! [`RelayAllocator::take`] returns `None` when the pool is empty. The peer list
//! then goes out unchanged, which introduces the players directly - exactly what
//! would have happened if the relay did not exist. It is counted
//! ([`RouterStats::fallbacks`]) rather than logged per occurrence, because the
//! failure is a capacity problem an operator watches over time, not an event.

use std::collections::HashMap;
use std::net::SocketAddr;

use pes_world::command::{Effect, Event, Message};
use pes_world::model::{PeerRecord, SocketAddrPair};
use pes_world::{ConnId, MatchId, ProfileId, RoomId};

/// Identifies one leg, for release when the room it belongs to closes.
///
/// Opaque, and deliberately not a capability: knowing the number gives no access
/// to the traffic. What protects a leg is the relay latching the first address it
/// hears from on each socket, not this being hard to guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RelayLegId(pub u64);

/// A relayed pair of endpoints, host on one side and one joiner on the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayLeg {
    pub id: RelayLegId,
    /// Given to the joiner. A datagram sent here reaches the host.
    pub joiner_endpoint: SocketAddr,
    /// Given to the host. A datagram sent here reaches the joiner.
    pub host_endpoint: SocketAddr,
}

/// A source of relay legs that never blocks.
///
/// Both methods are synchronous because the code that calls them is on the
/// single World turn, which does no I/O and takes no locks. An implementation
/// that would have to bind a socket to answer must have bound it already; see
/// `pes_relay::RelayPool`.
///
/// A trait rather than a concrete type so this crate does not have to depend on
/// the relay datapath to be tested, and so a deployment can substitute one.
pub trait RelayAllocator {
    /// A leg, or `None` when there is none ready. Never blocks.
    fn take(&mut self) -> Option<RelayLeg>;
    /// Give a leg back. Called when the room that used it closes.
    fn release(&mut self, leg: RelayLegId);
    /// Whether the leg's ports are still bound. The relay reclaims a leg on its
    /// own after it has been idle or has lived too long, and the router is not
    /// told, so without this a room that waited a while would be handed the
    /// endpoints of a leg that no longer exists. The default is `true`, which is
    /// right for an allocator that never reclaims.
    fn is_live(&self, _leg: RelayLegId) -> bool {
        true
    }
}

/// So a runtime can hold an allocator without being generic over it.
///
/// The runtime serves every title in one process and is constructed in a dozen
/// places; making it generic over the relay would spread a type parameter across
/// all of them for a feature most deployments leave off.
impl RelayAllocator for Box<dyn RelayAllocator + Send> {
    fn take(&mut self) -> Option<RelayLeg> {
        (**self).take()
    }

    fn release(&mut self, leg: RelayLegId) {
        (**self).release(leg);
    }

    fn is_live(&self, leg: RelayLegId) -> bool {
        (**self).is_live(leg)
    }
}

/// Counters for a status page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RouterStats {
    /// Legs handed out since start-up.
    pub legs_opened: u64,
    /// Legs given back.
    pub legs_closed: u64,
    /// Times a player who needed a relay was introduced directly instead,
    /// because none was available. See the module docs.
    pub fallbacks: u64,
}

/// The legs open for one room.
struct RoomRelay {
    host: ProfileId,
    /// Keyed by the joiner's profile: one leg per non-host occupant.
    legs: HashMap<ProfileId, RelayLeg>,
}

/// Holds the open legs and rewrites peer lists on their way out.
pub struct RelayRouter<A: RelayAllocator> {
    allocator: A,
    rooms: HashMap<RoomId, RoomRelay>,
    stats: RouterStats,
    /// Whether a finished match gives its room's legs back. See
    /// [`with_release_on_match_end`](Self::with_release_on_match_end).
    release_on_match_end: bool,
    /// The room each running match was started in; `MatchCompleted` names
    /// the match and not the room.
    match_rooms: HashMap<MatchId, RoomId>,
}

impl<A: RelayAllocator> RelayRouter<A> {
    pub fn new(allocator: A) -> Self {
        Self {
            allocator,
            rooms: HashMap::new(),
            stats: RouterStats::default(),
            release_on_match_end: false,
            match_rooms: HashMap::new(),
        }
    }

    /// Give a room's legs back when a match in it ends, instead of when the
    /// room closes or a player leaves.
    ///
    /// SEAM, off by default (CHOSEN). A room's players keep the endpoints they
    /// were last given, and nothing read from a PES5/PES6 client says they ask
    /// for the peer list again before a second match in the same room. Legs
    /// freed at the end of the first would then be dead for the second. With
    /// it off, a room holds its legs until it closes, a player leaves, or the
    /// relay's idle sweep (`DEFAULT_IDLE_TIMEOUT`) reclaims them, and the
    /// router notices a reclaimed leg and replaces it ([`RelayAllocator::is_live`]).
    /// What a client read must find before this is turned on by default: that
    /// the client sends `RequestPeerAddresses` (or is sent a fresh list) before
    /// every match, not only on joining.
    pub fn with_release_on_match_end(mut self, on: bool) -> Self {
        self.release_on_match_end = on;
        self
    }

    pub fn stats(&self) -> RouterStats {
        self.stats
    }

    /// Rooms with at least one leg open.
    pub fn relayed_rooms(&self) -> usize {
        self.rooms.len()
    }

    /// Rewrite a turn's effects.
    ///
    /// `profile_of` answers which profile a connection is playing as; the World
    /// addresses effects by connection and describes peers by profile, and the
    /// substitution needs both. A connection with no profile selected cannot be
    /// placed in the star, so its copy goes out unchanged.
    pub fn rewrite(
        &mut self,
        effects: Vec<Effect>,
        profile_of: impl Fn(ConnId) -> Option<ProfileId>,
    ) -> Vec<Effect> {
        // Most turns contain no relayed peer list at all, so the common path is
        // to hand the vector straight back without touching it.
        if !effects.iter().any(is_relayed_peer_list) {
            return effects;
        }
        let mut out = Vec::with_capacity(effects.len());
        for effect in effects {
            match &effect {
                Effect::Send {
                    conn,
                    message:
                        Message::PeerAddresses {
                            room,
                            peers,
                            relay: Some(host),
                            arrived,
                        },
                } => {
                    let peers = self.substitute(*room, *host, peers, profile_of(*conn));
                    out.push(Effect::Send {
                        conn: *conn,
                        message: Message::PeerAddresses {
                            room: *room,
                            peers,
                            relay: Some(*host),
                            arrived: *arrived,
                        },
                    });
                }
                Effect::Broadcast {
                    conns,
                    message:
                        Message::PeerAddresses {
                            room,
                            peers,
                            relay: Some(host),
                            arrived,
                        },
                } => {
                    // Split, because each recipient's bytes now differ. See the
                    // module docs on what this costs.
                    for conn in conns {
                        let peers = self.substitute(*room, *host, peers, profile_of(*conn));
                        out.push(Effect::Send {
                            conn: *conn,
                            message: Message::PeerAddresses {
                                room: *room,
                                peers,
                                relay: Some(*host),
                                arrived: *arrived,
                            },
                        });
                    }
                }
                _ => out.push(effect),
            }
        }
        out
    }

    /// Release the legs of rooms that have closed.
    ///
    /// Driven from the World's events because a room that empties produces no
    /// effect to notice: there is nobody left to send a peer list to. Without
    /// this the legs would be held until the relay's own idle sweep reclaimed
    /// them, which works but keeps ports tied up for minutes after the match.
    pub fn observe(&mut self, events: &[Event]) {
        for event in events {
            match event {
                Event::RoomClosed { room } => {
                    self.forget_room(*room);
                    self.match_rooms.retain(|_, r| r != room);
                }
                Event::MatchStarted { match_id, room, .. } if self.release_on_match_end => {
                    self.match_rooms.insert(*match_id, *room);
                }
                Event::MatchCompleted { match_id, .. } if self.release_on_match_end => {
                    if let Some(room) = self.match_rooms.remove(match_id) {
                        self.forget_room(room);
                    }
                }
                Event::MatchAbandoned { match_id, room, .. } if self.release_on_match_end => {
                    self.match_rooms.remove(match_id);
                    self.forget_room(*room);
                }
                Event::MatchEndedEarly { room, .. } if self.release_on_match_end => {
                    self.match_rooms.retain(|_, r| r != room);
                    self.forget_room(*room);
                }
                _ => {}
            }
        }
    }

    /// Release every leg of one room.
    pub fn forget_room(&mut self, room: RoomId) {
        if let Some(entry) = self.rooms.remove(&room) {
            for leg in entry.legs.into_values() {
                self.allocator.release(leg.id);
                self.stats.legs_closed += 1;
            }
        }
    }

    /// Bring the legs for one room in line with its current occupants, then
    /// return `viewer`'s copy of the peer list.
    fn substitute(
        &mut self,
        room: RoomId,
        host: ProfileId,
        peers: &[PeerRecord],
        viewer: Option<ProfileId>,
    ) -> Vec<PeerRecord> {
        // The viewer is in the room even where its list leaves it out (a
        // PES6 joiner's run names the others only), and must keep its leg.
        let present: Vec<ProfileId> = peers.iter().map(|p| p.profile).chain(viewer).collect();
        self.reconcile(room, host, &present);
        let mut peers = peers.to_vec();
        let Some(viewer) = viewer else { return peers };
        let Some(entry) = self.rooms.get(&room) else {
            return peers;
        };

        if viewer == host {
            // The host dials every joiner, each on that joiner's own leg.
            for record in &mut peers {
                if record.profile == host {
                    continue;
                }
                if let Some(leg) = entry.legs.get(&record.profile) {
                    tracing::debug!(
                        room = room.get(),
                        joiner = record.profile.get(),
                        endpoint = %leg.host_endpoint,
                        "relay: host is sent the joiner at the relay"
                    );
                    point_at(&mut record.addresses.primary, leg.host_endpoint);
                    point_at(&mut record.addresses.secondary, leg.host_endpoint);
                }
            }
        } else if let Some(leg) = entry.legs.get(&viewer) {
            tracing::debug!(
                room = room.get(),
                viewer = viewer.get(),
                host = host.get(),
                endpoint = %leg.joiner_endpoint,
                "relay: joiner is sent the host at the relay"
            );
            // A joiner dials only the host, and only on its own leg. The other
            // joiners' records are left alone because in a star nobody dials
            // them; substituting there would hand out an endpoint that forwards
            // to the wrong player.
            for record in &mut peers {
                if record.profile == host {
                    point_at(&mut record.addresses.primary, leg.joiner_endpoint);
                    point_at(&mut record.addresses.secondary, leg.joiner_endpoint);
                }
            }
        }
        peers
    }

    /// Open a leg for every joiner that lacks one and close the legs of players
    /// who have left.
    ///
    /// A room whose host has changed starts over: the legs were bound to the old
    /// host's socket and forwarding to it would send match traffic to somebody
    /// who is no longer running the match.
    fn reconcile(&mut self, room: RoomId, host: ProfileId, profiles: &[ProfileId]) {
        if self.rooms.get(&room).is_some_and(|r| r.host != host) {
            self.forget_room(room);
        }
        let entry = self.rooms.entry(room).or_insert_with(|| RoomRelay {
            host,
            legs: HashMap::new(),
        });

        let mut present: Vec<ProfileId> = profiles.iter().copied().filter(|p| *p != host).collect();
        present.sort();
        present.dedup();

        let departed: Vec<ProfileId> = entry
            .legs
            .keys()
            .copied()
            .filter(|p| !present.contains(p))
            .collect();
        for profile in departed {
            if let Some(leg) = entry.legs.remove(&profile) {
                self.allocator.release(leg.id);
                self.stats.legs_closed += 1;
            }
        }

        // A leg the relay reclaimed on its own (idle, or past its lifetime)
        // is replaced, whoever is asking: handing out its endpoints sends the
        // player to a port nothing listens on.
        let dead: Vec<ProfileId> = entry
            .legs
            .iter()
            .filter(|(_, leg)| !self.allocator.is_live(leg.id))
            .map(|(p, _)| *p)
            .collect();
        for profile in dead {
            if let Some(leg) = entry.legs.remove(&profile) {
                self.allocator.release(leg.id);
                self.stats.legs_closed += 1;
            }
        }

        for profile in present {
            if entry.legs.contains_key(&profile) {
                continue;
            }
            match self.allocator.take() {
                Some(leg) => {
                    entry.legs.insert(profile, leg);
                    self.stats.legs_opened += 1;
                }
                None => {
                    self.stats.fallbacks += 1;
                    // Loud, because the players are then introduced directly and
                    // the only symptom is a match that cannot connect.
                    tracing::warn!(
                        room = room.get(),
                        joiner = profile.get(),
                        "no relay allocation ready; this player is introduced directly"
                    );
                }
            }
        }
    }
}

/// Replace a reported address with a relay endpoint.
///
/// Both the LAN and WAN address are replaced, not only the WAN one. A client
/// that finds the two on the same subnet may prefer the LAN address, and leaving
/// it as the peer's own unroutable address would send the match down the one path
/// the relay exists to avoid.
fn point_at(pair: &mut SocketAddrPair, endpoint: SocketAddr) {
    pair.addr = endpoint.ip().to_string();
    pair.port = endpoint.port();
}

fn is_relayed_peer_list(effect: &Effect) -> bool {
    matches!(
        effect,
        Effect::Send {
            message: Message::PeerAddresses { relay: Some(_), .. },
            ..
        } | Effect::Broadcast {
            message: Message::PeerAddresses { relay: Some(_), .. },
            ..
        }
    )
}
