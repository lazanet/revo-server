//! Turning domain effects into buffered bytes.
//!
//! The dispatcher owns one [`Outbox`] per live connection and applies the effects a
//! [`pes_world::World`] produced. Its one interesting job is broadcasts: rendering
//! the body once and sharing it across recipients, rather than re-rendering per
//! recipient.
//!
//! Broadcast fan-out is the only part of this system with near-quadratic growth, so
//! it is the one place worth optimizing before measurement. See
//! `docs/architecture-review.md` section 1.
//!
//! # One dispatcher, several titles
//!
//! A profile per title, and each connection renders through the one for the
//! title it is speaking. That is not decoration: an earlier version held a
//! single profile, so a server bound for two titles rendered every domain
//! message with whichever profile the runtime happened to be built with. PES6
//! and WE2007 share every layout, so it worked by accident for the pair that was
//! deployed, and `crates/pes-era-fixedbinary/tests/polyglot.rs` is what caught
//! it when PES5 arrived.
//!
//! A broadcast groups its recipients by title before rendering, so the
//! shared-body optimization still applies within each group and a mixed-title
//! broadcast is correct rather than merely unlikely.

use std::collections::HashMap;

use pes_proto::{SharedBody, Title};
use pes_world::command::Effect;
use pes_world::ConnId;

use crate::outbox::Outbox;
use crate::packetbuf::PacketBuf;
use crate::parked::{Correlation, Parked, UNCORRELATED};
use crate::profile::TitleProfile;

/// Owns outbound buffering for every live connection.
///
/// Connections are held in a map for now. The plan calls for a generational slab,
/// which removes the hashing and the per-connection allocation; the swap is local to
/// this type and worth making once there is a load harness to measure it against.
pub struct Dispatcher {
    /// One profile per title this dispatcher serves.
    ///
    /// A `Vec` rather than a map: it holds at most a handful of entries and is
    /// searched once per effect, where a hash would cost more than the scan.
    profiles: Vec<(Title, Box<dyn TitleProfile + Send>)>,
    /// The title each connection is speaking, fixed by the port it arrived on.
    titles: HashMap<ConnId, Title>,
    conns: HashMap<ConnId, Outbox>,
    /// Reused across renders so steady-state dispatch does not allocate.
    scratch: PacketBuf,
    /// Reused across broadcasts, one entry per rendered packet.
    shared: Vec<(u16, SharedBody)>,
    /// Reused across broadcasts, the recipients sharing one title.
    group: Vec<ConnId>,
    /// What each connection has left outstanding, for titles whose replies
    /// correlate to requests. Stays empty for the fixed-binary era, which
    /// answers on a derived packet id and remembers nothing. See
    /// [`crate::parked`].
    parked: HashMap<ConnId, Parked>,
}

impl Dispatcher {
    /// A dispatcher serving one title.
    pub fn new<P: TitleProfile + Send + 'static>(profile: P) -> Self {
        let mut d = Self {
            profiles: Vec::new(),
            titles: HashMap::new(),
            conns: HashMap::new(),
            scratch: PacketBuf::new(),
            shared: Vec::new(),
            group: Vec::new(),
            parked: HashMap::new(),
        };
        d.add_profile(profile);
        d
    }

    /// Add a profile for another title.
    ///
    /// Replaces any profile already registered for that title, so a deployment
    /// cannot end up with two renderers for one game and no way to tell which
    /// one a connection got.
    pub fn add_profile<P: TitleProfile + Send + 'static>(&mut self, profile: P) {
        let title = profile.variant();
        self.profiles.retain(|(t, _)| *t != title);
        self.profiles.push((title, Box::new(profile)));
    }

    /// The title a connection is speaking.
    fn title_of(&self, conn: ConnId) -> Title {
        self.titles
            .get(&conn)
            .copied()
            .unwrap_or(self.profiles[0].0)
    }

    /// Index of the profile for a title.
    ///
    /// An index rather than a reference so a caller can hold it across a mutable
    /// borrow of another field. Returning `&dyn TitleProfile` borrows all of
    /// `self`, which collides with the render scratch buffer.
    fn profile_index(&self, title: Title) -> usize {
        // A connection whose title has no profile cannot happen through the
        // supported path: a listener binds a profile and stamps its title on
        // every connection it accepts. Falling back to the first keeps a mistake
        // from being a panic in the one task that owns all the state.
        self.profiles
            .iter()
            .position(|(t, _)| *t == title)
            .unwrap_or(0)
    }

    /// The profile a connection renders through.
    fn profile_of(&self, conn: ConnId) -> &(dyn TitleProfile + Send) {
        self.profiles[self.profile_index(self.title_of(conn))]
            .1
            .as_ref()
    }

    pub fn register(&mut self, conn: ConnId) {
        let title = self.profiles[0].0;
        self.register_as(conn, title);
    }

    /// Register a connection as speaking `title`.
    pub fn register_as(&mut self, conn: ConnId, title: Title) {
        self.titles.insert(conn, title);
        let capacity = self.profiles[self.profile_index(title)].1.outbox_capacity();
        self.conns.insert(conn, Outbox::with_capacity(capacity));
    }

    pub fn register_with(&mut self, conn: ConnId, outbox: Outbox) {
        let title = self.profiles[0].0;
        self.titles.insert(conn, title);
        self.conns.insert(conn, outbox);
    }

    pub fn remove(&mut self, conn: ConnId) {
        // Ask the profile before any of the maps below forget which title this
        // connection was, since `forget` is what releases state a title keeps
        // outside this dispatcher (see `TitleProfile::forget`).
        let idx = self.profile_index(self.title_of(conn));
        self.profiles[idx].1.forget(conn);
        self.conns.remove(&conn);
        self.titles.remove(&conn);
        self.parked.remove(&conn);
    }

    /// Remember a request this connection left outstanding.
    ///
    /// See [`crate::parked`]. The fixed-binary era parks one thing, which of
    /// a room creation and a join a connection sent last, because the World
    /// answers both with the same message and the wire does not.
    pub fn park(&mut self, conn: ConnId, park: crate::parked::Park) {
        self.parked
            .entry(conn)
            .or_default()
            .park(&park.command, park.correlation);
    }

    /// What one connection has outstanding, for tests and for reporting.
    pub fn parked_for(&self, conn: ConnId) -> Option<&Parked> {
        self.parked.get(&conn)
    }

    /// Titles this dispatcher has a profile for.
    pub fn titles(&self) -> impl Iterator<Item = Title> + '_ {
        self.profiles.iter().map(|(t, _)| *t)
    }

    pub fn connection_count(&self) -> usize {
        self.conns.len()
    }

    pub fn outbox(&self, conn: ConnId) -> Option<&Outbox> {
        self.conns.get(&conn)
    }

    pub fn outbox_mut(&mut self, conn: ConnId) -> Option<&mut Outbox> {
        self.conns.get_mut(&conn)
    }

    /// A short name for a packet id, as the connection's title names it.
    ///
    /// See [`TitleProfile::describe`] for why the runtime asks the title rather
    /// than a table of its own, and `profile_pes5` for a colliding id where the
    /// two dialects give different answers.
    pub fn describe_for(&self, conn: ConnId, id: u16) -> &'static str {
        self.profile_of(conn).describe(id)
    }

    /// Framing a connection's title uses.
    pub fn framing_for(&self, conn: ConnId) -> &pes_proto::Framing {
        self.profile_of(conn).framing()
    }

    /// Title of the profile this dispatcher was built with.
    ///
    /// The default a connection gets when a listener does not stamp one.
    pub fn default_title(&self) -> pes_proto::Title {
        self.profiles[0].0
    }

    /// Apply a batch of effects.
    ///
    /// Returns the connections that must be closed, either because an effect said so
    /// or because their outbox overflowed.
    pub fn apply(&mut self, effects: &[Effect]) -> Vec<ConnId> {
        let mut closing = Vec::new();
        for effect in effects {
            match effect {
                Effect::Send { conn, message } => {
                    // Rendered through this connection's own title. Using one
                    // profile for every connection is what the polyglot test
                    // caught: PES5 clients were being sent PES6 packets.
                    // Fields borrowed directly, so the profile and the scratch
                    // buffer can be held at once.
                    let idx = self.profile_index(self.title_of(*conn));
                    let profile = self.profiles[idx].1.as_ref();
                    // From this connection's own outstanding requests, never
                    // from whichever request caused the event. See
                    // `crate::parked` for the failure that rule prevents.
                    let correlation = match self.parked.get(conn) {
                        Some(parked) => profile.correlation(parked, message),
                        None => UNCORRELATED,
                    };
                    let scratch = &mut self.scratch;
                    scratch.clear();
                    profile.render_for(*conn, correlation, message, scratch);
                    let framing = *profile.framing();
                    if let Some(out) = self.conns.get_mut(conn) {
                        for (id, body) in self.scratch.iter() {
                            out.push(&framing, id, body);
                        }
                        if out.overflowed() {
                            closing.push(*conn);
                        }
                    }
                }
                Effect::Broadcast { conns, message } => {
                    if conns.is_empty() {
                        continue;
                    }
                    // Grouped by title before rendering. Lobbies are
                    // title-scoped so in practice every recipient is the same
                    // title and this is one pass, but the type does not
                    // guarantee it and a mixed broadcast has to be right rather
                    // than merely unlikely.
                    let titles: Vec<Title> = {
                        let mut t: Vec<Title> = conns.iter().map(|c| self.title_of(*c)).collect();
                        t.sort_unstable();
                        t.dedup();
                        t
                    };
                    for title in titles {
                        let idx = self.profile_index(title);
                        let profile = self.profiles[idx].1.as_ref();
                        let framing = *profile.framing();

                        // Then grouped again by correlation. A title that does
                        // not correlate returns the same value for every
                        // recipient, so this is one group and the body sharing
                        // below is unchanged. A title that does correlate needs
                        // different bytes per group, because the value sits
                        // inside the body; most connections have nothing parked
                        // and still land together.
                        let mut buckets: Vec<(Correlation, Vec<ConnId>)> = Vec::new();
                        for conn in conns.iter().copied().filter(|c| self.title_of(*c) == title) {
                            let correlation = match self.parked.get(&conn) {
                                Some(parked) => profile.correlation(parked, message),
                                None => UNCORRELATED,
                            };
                            match buckets.iter_mut().find(|(c, _)| *c == correlation) {
                                Some((_, group)) => group.push(conn),
                                None => buckets.push((correlation, vec![conn])),
                            }
                        }

                        // A title whose bytes depend on the recipient is split
                        // down to one connection per group.
                        if profile.renders_per_connection() {
                            buckets = buckets
                                .into_iter()
                                .flat_map(|(c, group)| {
                                    group.into_iter().map(move |conn| (c, vec![conn]))
                                })
                                .collect();
                        }
                        for (correlation, group) in buckets {
                            let scratch = &mut self.scratch;
                            scratch.clear();
                            if profile.renders_per_connection() {
                                profile.render_for(group[0], correlation, message, scratch);
                            } else {
                                profile.render_with(correlation, message, scratch);
                            }
                            if scratch.is_empty() {
                                continue;
                            }

                            // Obfuscate each body once. Every recipient in this
                            // group reuses these bytes; only the header and
                            // digest are per-recipient, because the packet
                            // counter differs and is a digest input.
                            self.shared.clear();
                            for (id, body) in self.scratch.iter() {
                                tracing::trace!(
                                    target: "pes_wire",
                                    id = %format_args!("{id:#06x}"),
                                    len = body.len(),
                                    head = %crate::outbox::hex_head(body),
                                    "out group"
                                );
                                self.shared
                                    .push((id, SharedBody::with_key(body.to_vec(), framing.key)));
                            }
                            self.group.clear();
                            self.group.extend(group);
                            for conn in &self.group {
                                let Some(out) = self.conns.get_mut(conn) else {
                                    continue;
                                };
                                for (id, body) in &self.shared {
                                    out.push_shared(&framing, *id, body);
                                }
                                if out.overflowed() {
                                    closing.push(*conn);
                                }
                            }
                        }
                    }
                }
                Effect::Disconnect { conn } => closing.push(*conn),
            }
        }
        closing.sort_unstable();
        closing.dedup();
        closing
    }

    /// Every connection with bytes waiting.
    ///
    /// The runtime writes each in one syscall, which is where coalescing pays off:
    /// a burst of packets appended during this turn leaves as a single write.
    pub fn dirty(&self) -> impl Iterator<Item = ConnId> + '_ {
        self.conns
            .iter()
            .filter(|(_, o)| o.is_dirty())
            .map(|(c, _)| *c)
    }

    pub fn total_pending(&self) -> usize {
        self.conns.values().map(Outbox::pending).sum()
    }
}
