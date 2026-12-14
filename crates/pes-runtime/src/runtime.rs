//! The event loop.
//!
//! One task owns the [`World`] and the [`Dispatcher`]; there is no shared mutable
//! state and no locking. Connection tasks read sockets, translate packets into
//! commands and send them over a channel. The runtime applies them, renders the
//! resulting effects into per-connection outboxes, and hands each dirty outbox to
//! the connection's writer.
//!
//! # Why the loop drains before flushing
//!
//! Each turn drains every message already queued, applies all of them, and only
//! then flushes. That is what makes write coalescing real: a room join produces a
//! start marker, one record per occupant and an end marker, and under this loop they
//! leave as a single write rather than one per packet.
//!
//! Flushing per message would still be correct, and would still pass every test in
//! this crate. It would simply be several times more syscalls and TCP segments,
//! which on the Raspberry Pi target is the difference between comfortable and
//! saturated.

use std::collections::HashMap;

use pes_proto::{Decoder, Packet};
use pes_world::command::Effect;
use pes_world::ConnId;
use pes_world::{Command, Event, World};
use tokio::sync::{mpsc, watch};

use crate::coverage::{Coverage, Gap};
use crate::dispatch::Dispatcher;
use crate::outbox::Outbox;
use crate::packetbuf::PacketBuf;
use crate::profile::RequestKey;
use crate::profile::{Parsed, TitleProfile};
use crate::relay::{RelayAllocator, RelayRouter, RouterStats};

/// Called with the World and each turn's events.
type Observer = Box<dyn FnMut(&World, &[Event]) + Send>;

/// Outbound buffers queued for one connection before it is considered stalled.
pub const WRITER_QUEUE_DEPTH: usize = 32;

/// Bytes handed to writers and not yet written, over all connections.
static QUEUED_BYTES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Queued bytes past which the runtime stops taking new work until the writers
/// have drained below it (CHOSEN).
///
/// A key-value lobby push is as large as the lobby and goes to every occupant,
/// so one arrival in a lobby of 450 queues about 50 MB, and arrivals come faster
/// than loopback sockets drain them. Without a bound the queues held several
/// arrivals at once and the process was killed at a 300 MB cap with 450 players
/// in the lobby (OBSERVED, `docs/load-testing.md`). Waiting stops the runtime
/// reading its inbox, so the readers block and TCP pushes back on the clients.
pub const QUEUED_BYTES_LIMIT: usize = 48 * 1024 * 1024;

/// How long the runtime waits for writers to drain below the limit before it
/// carries on regardless (CHOSEN). A writer blocked on a dead peer never drains,
/// and the 32-deep queue already condemns that connection; this keeps one
/// stuck client from stalling everyone else.
const BACKPRESSURE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// How long one write may make no progress before the connection is closed
/// (CHOSEN). A peer that has stopped reading holds its queued buffers, and
/// their bytes count against [`QUEUED_BYTES_LIMIT`] for everyone, until this
/// ends its writer.
pub const WRITE_STALL_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Outbound bytes pending in outboxes past which a turn stops taking messages
/// (CHOSEN). Each message queued in one turn appends another copy of a lobby
/// push to every recipient's outbox.
const TURN_PENDING_LIMIT: usize = 16 * 1024 * 1024;

/// One buffer queued for a connection's writer.
///
/// Counts itself in [`QUEUED_BYTES`] from creation to drop, so the runtime
/// sees what is waiting however the buffer leaves the queue, including a
/// connection closing with its queue full.
#[derive(Debug)]
pub struct Queued(Vec<u8>);

impl Queued {
    fn new(bytes: Vec<u8>) -> Self {
        QUEUED_BYTES.fetch_add(bytes.len(), std::sync::atomic::Ordering::Relaxed);
        Self(bytes)
    }
}

impl Drop for Queued {
    fn drop(&mut self) {
        QUEUED_BYTES.fetch_sub(self.0.len(), std::sync::atomic::Ordering::Relaxed);
    }
}

impl std::ops::Deref for Queued {
    type Target = Vec<u8>;
    fn deref(&self) -> &Vec<u8> {
        &self.0
    }
}

/// Bytes handed to writers and not yet written.
pub fn queued_bytes() -> usize {
    QUEUED_BYTES.load(std::sync::atomic::Ordering::Relaxed)
}

/// Read buffer per connection.
///
/// Sized for the largest request this protocol carries with room to spare, not
/// for throughput: a bigger buffer would only mean more idle memory per
/// connection, which is the figure the hardware target cares about.
pub const READ_BUF: usize = 8192;

/// Messages the runtime accepts.
#[derive(Debug)]
pub enum RuntimeMsg {
    /// A connection was accepted, with the channel its writer reads from.
    Connected {
        conn: ConnId,
        writer: mpsc::Sender<Queued>,
        /// Which title this listener serves. `None` takes the runtime's default,
        /// which is right for a single-title deployment and wrong for any other.
        title: Option<pes_proto::Title>,
    },
    /// A packet arrived and the profile translated it.
    Command(Command),
    /// Bytes to send without involving the World, such as a heartbeat echo.
    Direct {
        conn: ConnId,
        packets: Vec<(u16, Vec<u8>)>,
    },
    /// A request arrived that the title could not serve.
    ///
    /// Carries the body so the first sighting can be logged with enough detail to
    /// start mapping the packet, and the refusal the title chose, if any.
    Unserved {
        conn: ConnId,
        /// How the request named itself. Not a packet id: a key-value title's
        /// commands all arrive on one envelope. See [`crate::RequestKey`].
        key: RequestKey,
        body: Vec<u8>,
        gap: Gap,
        reply: Option<Vec<(u16, Vec<u8>)>>,
    },
    /// A request this connection left outstanding for a later reply.
    ///
    /// Sent before the command it accompanies, so a reply produced by that same
    /// command already sees it. See [`crate::parked`].
    Park {
        conn: ConnId,
        park: crate::parked::Park,
    },
    /// A connection ended.
    Disconnected { conn: ConnId },
    /// A line from the server itself, for every connection with a profile
    /// selected. See [`pes_world::World::broadcast_notice`]. Its own variant
    /// rather than a [`Command`] because it names no connection to act for -
    /// the World produces this `Outcome` directly, with nothing to dispatch.
    Notice(String),
}

/// Handle used by connection tasks and by the accept loop.
#[derive(Debug, Clone)]
pub struct RuntimeHandle {
    tx: mpsc::Sender<RuntimeMsg>,
    closing: std::sync::Arc<Closing>,
    presence: std::sync::Arc<MatchPresence>,
}

/// Which connections are in a match being played, refreshed by the runtime at
/// most once a second, for the idle limit.
///
/// A fixed-binary client sends nothing on its lobby connection while a match
/// runs (play is peer to peer; OBSERVED, a PES6 match dropped by the 120 s
/// limit two minutes after kickoff), so silence there says nothing about the
/// connection. The snapshot is one second stale at most, which is nothing
/// against a limit of minutes.
#[derive(Debug, Default)]
struct MatchPresence {
    playing: std::sync::Mutex<std::collections::HashSet<ConnId>>,
}

impl MatchPresence {
    fn replace(&self, conns: Vec<ConnId>) {
        *self.playing.lock().unwrap_or_else(|e| e.into_inner()) = conns.into_iter().collect();
    }

    fn contains(&self, conn: ConnId) -> bool {
        self.playing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&conn)
    }
}

impl RuntimeHandle {
    /// Whether `conn` is in a match being played, as of the last second.
    pub fn in_match(&self, conn: ConnId) -> bool {
        self.presence.contains(conn)
    }
}

/// Which registered connections the runtime has closed, for their read loops.
///
/// The runtime closes a connection by dropping its writer, which ends the write
/// half and nothing else. Without this the read half went on decoding frames and
/// feeding commands for a connection the World had already disconnected, for as
/// long as the client kept sending: a kicked or stalled client was still served.
/// Shared between the runtime and every handle, because a read loop is started
/// with a handle and a connection id and has no other way to hear about it.
#[derive(Debug, Default)]
struct Closing {
    /// One flag per registered connection whose read loop has not yet ended.
    by_conn: std::sync::Mutex<HashMap<ConnId, watch::Sender<bool>>>,
}

impl Closing {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<ConnId, watch::Sender<bool>>> {
        self.by_conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn open(&self, conn: ConnId) {
        self.lock().insert(conn, watch::Sender::new(false));
    }

    /// Kept after closing, so a read loop that subscribes late still sees it.
    /// The read loop removes it when it ends.
    fn close(&self, conn: ConnId) {
        if let Some(flag) = self.lock().get(&conn) {
            flag.send_replace(true);
        }
    }

    fn watch(&self, conn: ConnId) -> Option<watch::Receiver<bool>> {
        self.lock().get(&conn).map(watch::Sender::subscribe)
    }

    fn forget(&self, conn: ConnId) {
        self.lock().remove(&conn);
    }
}

impl RuntimeHandle {
    /// Submit a message. Fails only once the runtime has shut down.
    pub async fn send(&self, msg: RuntimeMsg) -> bool {
        self.tx.send(msg).await.is_ok()
    }

    pub fn try_send(&self, msg: RuntimeMsg) -> bool {
        self.tx.try_send(msg).is_ok()
    }

    /// Post a server line to everyone with a profile selected. Used for an
    /// operator announcement and for the warning before a graceful shutdown.
    /// Best-effort like every other `try_send` here: a full queue drops it
    /// rather than blocking whoever is shutting the process down.
    pub fn notify(&self, text: impl Into<String>) -> bool {
        self.try_send(RuntimeMsg::Notice(text.into()))
    }
}

/// Owns all authoritative state and drives it.
pub struct Runtime {
    world: World,
    dispatcher: Dispatcher,
    rx: mpsc::Receiver<RuntimeMsg>,
    closing: std::sync::Arc<Closing>,
    presence: std::sync::Arc<MatchPresence>,
    presence_at: Option<std::time::Instant>,
    writers: HashMap<ConnId, mpsc::Sender<Queued>>,
    events: Vec<Event>,
    events_dropped: u64,
    turns: u64,
    flushes: u64,
    coverage: Coverage,
    /// Substitutes relay endpoints into peer lists, when the deployment runs a
    /// relay. `None` is the default and means every match is introduced directly,
    /// which is what this server did before the relay existed. See
    /// [`crate::relay`].
    relay: Option<RelayRouter<Box<dyn RelayAllocator + Send>>>,
    /// Where drained events go, when a deployment persists them.
    ///
    /// A channel and not a [`pes_storage::Storage`], because this crate must not
    /// depend on that one: the World emits events, something downstream stores
    /// them, and the boundary between the two is the point of the arrangement.
    /// `None` drops them, which is what a deployment with no database wants and
    /// what every deployment did before this existed - [`Runtime::take_events`]
    /// was public, correct and called by nobody, so the events piled up in a
    /// `Vec` that was never read.
    events_tx: Option<mpsc::Sender<Vec<Event>>>,
    /// Called with the World, and this turn's durable events (empty on most
    /// turns - see [`Runtime::drain_events`]), after every turn. For state
    /// published outside the runtime: the gate's player count, and
    /// `pes_server::metrics`'s counters, which count from the events here
    /// rather than adding their own fields to `World` (see that module's doc).
    observer: Option<Observer>,
}

impl Runtime {
    /// Call `observer` with the World and this turn's events after every turn.
    pub fn with_observer(mut self, observer: Observer) -> Self {
        self.observer = Some(observer);
        self
    }

    /// Build a runtime and the handle used to feed it.
    pub fn new<P: TitleProfile + Send + 'static>(
        world: World,
        profile: P,
        queue_depth: usize,
    ) -> (Self, RuntimeHandle) {
        let (tx, rx) = mpsc::channel(queue_depth);
        let closing = std::sync::Arc::<Closing>::default();
        let presence = std::sync::Arc::<MatchPresence>::default();
        let rt = Self {
            world,
            dispatcher: Dispatcher::new(profile),
            rx,
            closing: closing.clone(),
            presence: presence.clone(),
            presence_at: None,
            writers: HashMap::new(),
            events: Vec::new(),
            events_dropped: 0,
            turns: 0,
            flushes: 0,
            coverage: Coverage::new(),
            relay: None,
            events_tx: None,
            observer: None,
        };
        (
            rt,
            RuntimeHandle {
                tx,
                closing,
                presence,
            },
        )
    }

    /// Route relayed matches through `allocator`.
    ///
    /// Without this every peer list goes out with the addresses the clients
    /// reported, whatever an account's relay policy says. That is deliberate: a
    /// deployment that has not configured a relay has no endpoints to hand out,
    /// and introducing the players directly is what would happen anyway.
    pub fn with_relay(mut self, allocator: Box<dyn RelayAllocator + Send>) -> Self {
        self.relay = Some(RelayRouter::new(allocator));
        self
    }

    /// Give a room's relay legs back when a match in it ends. Only meaningful
    /// after [`with_relay`](Self::with_relay); see
    /// [`RelayRouter::with_release_on_match_end`] for why it is off by default.
    pub fn with_relay_release_on_match_end(mut self, on: bool) -> Self {
        self.relay = self.relay.map(|r| r.with_release_on_match_end(on));
        self
    }

    /// Relay counters, or `None` when no relay is configured.
    pub fn relay_stats(&self) -> Option<RouterStats> {
        self.relay.as_ref().map(RelayRouter::stats)
    }

    /// Turns executed. One turn may cover many messages.
    pub fn turns(&self) -> u64 {
        self.turns
    }

    /// Buffers handed to writers. Compare against packets sent to see how much
    /// coalescing is actually happening.
    pub fn flushes(&self) -> u64 {
        self.flushes
    }

    /// Durable events produced since the last drain.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// Send drained events here after every turn.
    ///
    /// Without this they accumulate and are never read. See [`Runtime::events_tx`].
    pub fn with_event_sink(mut self, tx: mpsc::Sender<Vec<Event>>) -> Self {
        self.events_tx = Some(tx);
        self
    }

    /// Hand this turn's events to the sink.
    ///
    /// `try_send` and not `send`: a full channel means the storage side has been
    /// failing or falling behind for a long time, and a game lobby that stalls
    /// its World to wait for a database has chosen the wrong thing to protect.
    /// The events are dropped and counted, which is the same trade
    /// [`pes_storage::Projector`] makes when its own queue fills.
    /// Also returns the batch, empty on most turns, so [`Runtime::observer`]
    /// can count from it without a second copy of the World's event stream.
    fn drain_events(&mut self) -> Vec<Event> {
        if self.events.is_empty() {
            return Vec::new();
        }
        let batch = self.take_events();
        let Some(tx) = self.events_tx.as_ref() else {
            return batch;
        };
        let count = batch.len();
        // Cloned only on a turn that produced at least one durable event -
        // most do not - so the observer sees what was sent without the
        // storage channel losing ownership of it.
        if tx.try_send(batch.clone()).is_err() {
            self.events_dropped += count as u64;
            tracing::warn!(
                count,
                total = self.events_dropped,
                "the storage channel is full; these events are not persisted",
            );
        }
        batch
    }

    /// Events dropped because the storage channel was full.
    pub fn events_dropped(&self) -> u64 {
        self.events_dropped
    }

    /// Run until every handle is dropped.
    pub async fn run(&mut self) {
        while let Some(first) = self.rx.recv().await {
            Self::wait_for_writers().await;
            self.turns += 1;
            self.world.set_now(unix_now());
            self.handle(first);
            // Drain whatever else is already queued, so one turn covers a burst.
            self.drain_burst();
            let flushed = self.flushes;
            self.flush().await;
            let batch = self.drain_events();
            self.refresh_presence();
            if let Some(observe) = self.observer.as_mut() {
                observe(&self.world, &batch);
            }
            // Lets the writers run. `recv` only yields once tokio's budget of 128
            // ready operations is spent, and on a one-worker runtime a backlog of
            // turns therefore runs back to back while no writer drains: each
            // turn queues another buffer, the 32-deep queue fills, and
            // `flush` drops every connection at once (OBSERVED: 186 of 200
            // PES 2013 lobby players in two seconds at 0.125 CPU).
            if self.flushes != flushed {
                tokio::task::yield_now().await;
            }
        }
    }

    /// Handle the messages already queued, up to the point where the outboxes
    /// hold [`TURN_PENDING_LIMIT`] bytes. The rest wait for the next turn.
    fn drain_burst(&mut self) {
        let mut handled = 0usize;
        while let Ok(msg) = self.rx.try_recv() {
            self.handle(msg);
            handled += 1;
            if handled.is_multiple_of(8) && self.dispatcher.total_pending() >= TURN_PENDING_LIMIT {
                break;
            }
        }
    }

    /// Hold new work back while writers have too much queued. See
    /// [`QUEUED_BYTES_LIMIT`].
    ///
    /// Once a wait runs out, later turns do not wait again until the total has
    /// fallen below the limit: bytes stuck behind peers that stopped reading
    /// would otherwise cost every turn the full wait until
    /// [`WRITE_STALL_LIMIT`] closes those peers.
    async fn wait_for_writers() {
        static GAVE_UP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        use std::sync::atomic::Ordering::Relaxed;
        if queued_bytes() < QUEUED_BYTES_LIMIT {
            GAVE_UP.store(false, Relaxed);
            return;
        }
        if GAVE_UP.load(Relaxed) {
            return;
        }
        let began = std::time::Instant::now();
        while queued_bytes() >= QUEUED_BYTES_LIMIT {
            if began.elapsed() >= BACKPRESSURE_WAIT {
                GAVE_UP.store(true, Relaxed);
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
    }

    /// Run a single turn, for tests and for driving the loop manually.
    ///
    /// Returns false once the channel is closed and drained.
    pub async fn turn(&mut self) -> bool {
        let Some(first) = self.rx.recv().await else {
            return false;
        };
        self.turns += 1;
        self.world.set_now(unix_now());
        self.handle(first);
        while let Ok(msg) = self.rx.try_recv() {
            self.handle(msg);
        }
        self.flush().await;
        let batch = self.drain_events();
        self.refresh_presence();
        if let Some(observe) = self.observer.as_mut() {
            observe(&self.world, &batch);
        }
        true
    }

    fn refresh_presence(&mut self) {
        let now = std::time::Instant::now();
        if self
            .presence_at
            .is_some_and(|at| now.duration_since(at) < std::time::Duration::from_secs(1))
        {
            return;
        }
        self.presence_at = Some(now);
        self.presence.replace(self.world.conns_in_running_match());
    }

    /// Serve another title from this runtime.
    ///
    /// Called before `run`. Every title a deployment binds a listener for needs
    /// one, or its connections render through whichever profile the runtime was
    /// constructed with: the dispatcher falls back rather than panicking, so the
    /// symptom is a client receiving another dialect's packets and not an error.
    ///
    /// `crates/pes-era-fixedbinary/tests/polyglot.rs` is what holds this to it.
    pub fn add_profile<P: TitleProfile + Send + 'static>(&mut self, profile: P) {
        self.dispatcher.add_profile(profile);
    }

    /// What was asked for and not implemented, for the report at shutdown.
    pub fn coverage(&self) -> &Coverage {
        &self.coverage
    }

    fn handle(&mut self, msg: RuntimeMsg) {
        match msg {
            RuntimeMsg::Connected {
                conn,
                writer,
                title,
            } => {
                self.writers.insert(conn, writer);
                // The title comes from the listener, because every game
                // hardcodes its own ports and the accepting listener therefore
                // already knows which one is speaking. Defaulting it here is
                // what let a PES5 connection render as PES6.
                let title = title.unwrap_or_else(|| self.dispatcher.default_title());
                self.dispatcher.register_as(conn, title);
                let outcome = guarded("connect", || {
                    self.world.apply(Command::Connected { conn, title })
                });
                self.absorb(outcome);
            }
            RuntimeMsg::Park { conn, park } => self.dispatcher.park(conn, park),
            RuntimeMsg::Command(cmd) => {
                tracing::debug!(?cmd, "applying");
                let outcome = guarded("command", || self.world.apply(cmd));
                self.absorb(outcome);
            }
            RuntimeMsg::Direct { conn, packets } => {
                // Framing read before taking the outbox mutably.
                let framing = *self.dispatcher.framing_for(conn);
                if let Some(out) = self.dispatcher.outbox_mut(conn) {
                    for (id, body) in &packets {
                        out.push(&framing, *id, body);
                    }
                }
            }
            RuntimeMsg::Unserved {
                conn,
                key,
                body,
                gap,
                reply,
            } => {
                // Cut before logging as well as recording, so the log line is
                // no longer than what the report keeps.
                let key = crate::coverage::bounded(key);
                let first = self
                    .coverage
                    .record(key.clone(), &body, reply.is_some(), gap);
                if first {
                    // Once per id, not once per packet: a client in a retry loop
                    // would otherwise fill the disk with the same line.
                    tracing::warn!(
                        packet = %key,
                        name = self.dispatcher.describe_for(conn, key.envelope()),
                        body_len = body.len(),
                        answered = reply.is_some(),
                        gap = ?gap,
                        "packet not served",
                    );
                }
                if let Some(packets) = reply {
                    let framing = *self.dispatcher.framing_for(conn);
                    if let Some(out) = self.dispatcher.outbox_mut(conn) {
                        for (reply_id, body) in &packets {
                            out.push(&framing, *reply_id, body);
                        }
                    }
                }
            }
            RuntimeMsg::Notice(text) => {
                let outcome = self.world.broadcast_notice(&text);
                self.absorb(outcome);
            }
            RuntimeMsg::Disconnected { conn } => {
                let outcome = guarded("disconnect", || {
                    self.world.apply(Command::Disconnected { conn })
                });
                self.absorb(outcome);
                // Removed after the outcome is absorbed, so the departing player's
                // peers still receive the notifications the World produced.
                self.dispatcher.remove(conn);
                self.writers.remove(&conn);
            }
        }
    }

    fn absorb(&mut self, outcome: pes_world::Outcome) {
        // Logged here because a title may render a refusal as nothing at all,
        // and then this line is the only trace that the World said no.
        for effect in &outcome.effects {
            match effect {
                Effect::Send {
                    conn,
                    message: pes_world::Message::Rejected { operation, reason },
                } => {
                    tracing::debug!(?conn, ?operation, ?reason, "the World refused");
                }
                Effect::Send { conn, message } => {
                    tracing::debug!(?conn, ?message, "the World sends")
                }
                Effect::Broadcast { conns, message } => {
                    tracing::debug!(?conns, ?message, "the World sends")
                }
                _ => {}
            }
        }
        let effects = self.route(outcome.effects, &outcome.events);
        self.events.extend(outcome.events);
        let closing = self.dispatcher.apply(&effects);
        for conn in closing {
            // Said, because this drop is otherwise silent: the client sees its
            // connection close and the log shows nothing, which is how a lobby
            // that outgrew the cap passed for a network fault.
            if let Some(out) = self.dispatcher.outbox(conn).filter(|o| o.overflowed()) {
                tracing::warn!(%conn, cap = out.capacity(), "outbox over its cap, dropping connection");
            }
            self.close(conn);
        }
    }

    /// Hand a turn's effects to the relay router, if there is one.
    ///
    /// Rewriting happens before the events are observed, so a room that closes in
    /// the same turn still has its endpoints in the last peer list its occupants
    /// receive.
    fn route(&mut self, effects: Vec<Effect>, events: &[Event]) -> Vec<Effect> {
        let Some(router) = self.relay.as_mut() else {
            return effects;
        };
        let world = &self.world;
        let effects = router.rewrite(effects, |conn| world.active_profile(conn));
        router.observe(events);
        effects
    }

    fn close(&mut self, conn: ConnId) {
        // A closing connection still runs the World's disconnect path, so peers are
        // told and no stale peer address is left behind.
        let outcome = guarded("close", || self.world.apply(Command::Disconnected { conn }));
        let effects = self.route(outcome.effects, &outcome.events);
        self.events.extend(outcome.events);
        let _ = self.dispatcher.apply(&effects);
        self.dispatcher.remove(conn);
        self.writers.remove(&conn);
        self.closing.close(conn);
    }

    /// Hand every dirty outbox to its writer. One buffer per connection per turn.
    async fn flush(&mut self) {
        let dirty: Vec<ConnId> = self.dispatcher.dirty().collect();
        for conn in dirty {
            let Some(out) = self.dispatcher.outbox_mut(conn) else {
                continue;
            };
            if !out.is_dirty() {
                continue;
            }
            let bytes = out.take();

            let Some(writer) = self.writers.get(&conn) else {
                continue;
            };
            self.flushes += 1;
            // A writer whose queue is full is not draining. Dropping the connection
            // is the bounded-memory rule again, one level up from the outbox.
            if writer.try_send(Queued::new(bytes)).is_err() {
                tracing::warn!(%conn, "writer stalled, dropping connection");
                self.close(conn);
            }
        }
    }
}

/// Serve a connection entirely on this task, without involving the runtime.
///
/// For a title that declares itself stateless. Nothing else ever writes to this
/// connection, so this task can own its outbox, including the packet counter
/// that would otherwise have to be shared. Coalescing still applies: everything
/// a request produced is written in one call.
///
/// The difference this makes is not theoretical. Routing stateless replies
/// through the runtime pinned the news service to one core of four under
/// concurrent load, because every reply queued behind a single task that had
/// nothing to contribute to it.
pub async fn stateless_loop<R, W, P>(
    mut src: R,
    mut dst: W,
    profile: &P,
    max_body: usize,
    mut outbox: Outbox,
) where
    R: tokio::io::AsyncReadExt + Unpin,
    W: tokio::io::AsyncWriteExt + Unpin,
    P: TitleProfile,
{
    let framing = *profile.framing();
    // From the profile, not the default. `Decoder::new` is PES6, and a decoder
    // built that way rejects every frame of a title whose key differs: the PES
    // 2013 gate's whole traffic failed its digest here and the connection closed
    // without a byte. Titles that share PES6's framing hid it.
    let mut decoder = Decoder::with_framing(framing, max_body);
    let mut buf = vec![0u8; READ_BUF];
    let mut scratch = PacketBuf::new();
    let mut opening = Opening::default();
    let warnings = crate::warn_budget::WarnBudget::new();

    while let Ok(n) = src.read(&mut buf).await {
        if n == 0 {
            break;
        }
        opening.remember(&buf[..n]);
        decoder.feed(&buf[..n]);
        loop {
            match decoder.next_packet() {
                Ok(Some(packet)) => {
                    scratch.clear();
                    if profile.handle_directly(&packet, &mut scratch) {
                        for (id, body) in scratch.iter() {
                            outbox.push(&framing, id, body);
                        }
                    } else if matches!(
                        // No connection id exists here and none is needed: only
                        // the kind of command matters, never who sent it.
                        profile.parse(ConnId(0), &packet),
                        Parsed::Command(Command::Disconnected { .. })
                    ) {
                        // The client's goodbye (PES6 sends `0x0003` before it
                        // closes the news service, observed), and the client
                        // closes the socket itself. There is nothing to answer
                        // and nothing to warn about.
                    } else {
                        // Nothing claimed it. Say which command that was before
                        // answering, because a refusal the operator never sees
                        // is indistinguishable from a command that worked, and
                        // a command nobody has modelled is the one thing worth
                        // knowing the name of.
                        let key = profile.request_key(&packet);
                        if warnings.take() {
                            // Cut to the length the coverage report keeps; the
                            // name is client-supplied.
                            let shown = crate::coverage::bounded(key.clone());
                            match shown.command() {
                                Some(command) => tracing::warn!(
                                    command,
                                    title = %profile.variant(),
                                    "no handler for this command; answering with a refusal",
                                ),
                                None => tracing::warn!(
                                    id = format_args!("0x{:04x}", packet.id),
                                    title = %profile.variant(),
                                    "a frame arrived that could not be read far enough to name",
                                ),
                            }
                        }
                        if let Some(reply) = profile.unhandled_reply(&key) {
                            for (id, body) in &reply.packets {
                                outbox.push(&framing, *id, body);
                            }
                        }
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    // Said out loud, as `read_loop` already does. A framing
                    // error closes the connection with no reply, which is the
                    // one failure this protocol family cannot diagnose from the
                    // client side, so the server has to be the one that says it.
                    tracing::warn!(
                        title = %profile.variant(),
                        looks_like = %opening.describe(max_body),
                        "framing error, closing: {e}",
                    );
                    return;
                }
            }
        }
        if let Some(bytes) = outbox.ready() {
            let len = bytes.len();
            if dst.write_all(bytes).await.is_err() {
                return;
            }
            outbox.consume(len);
        }
        if outbox.overflowed() {
            return;
        }
    }
    let _ = dst.shutdown().await;
}

/// Read packets from a socket and feed the runtime.
///
/// Returns when the peer closes, the stream desynchronises, or the runtime
/// closes the connection (a registered one; see `Closing`). Framing errors are
/// fatal to the connection: the decoder cannot resynchronise mid-stream, and
/// guessing where the next packet starts would be worse than reconnecting.
pub async fn read_loop<R, P>(
    mut src: R,
    conn: ConnId,
    profile: &P,
    handle: &RuntimeHandle,
    max_body: usize,
) where
    R: tokio::io::AsyncReadExt + Unpin,
    P: TitleProfile,
{
    let mut decoder = Decoder::with_framing(*profile.framing(), max_body);
    let mut buf = vec![0u8; READ_BUF];
    let mut direct = PacketBuf::new();
    let mut opening = Opening::default();
    // `None` for a connection that was never registered through
    // [`register_as`], which reads until the peer closes as it always did.
    let mut closed = handle.closing.watch(conn);
    let by_runtime =
        |closed: &Option<watch::Receiver<bool>>| closed.as_ref().is_some_and(|c| *c.borrow());

    let ended = 'reading: loop {
        let read = match closed.as_mut() {
            Some(flag) => tokio::select! {
                read = src.read(&mut buf) => read,
                // An error means the runtime is gone, which ends this
                // connection as surely as closing it would.
                _ = flag.wait_for(|closed| *closed) => break 'reading Ended::ByRuntime,
            },
            None => src.read(&mut buf).await,
        };
        let n = match read {
            Ok(0) => {
                // This era reconnects to a new context (GATE, then ACCOUNT,
                // then LOBBY) rather than holding one socket, so an ordinary
                // login is several of these, not one; at info this drowned
                // out everything else in a log from real traffic.
                tracing::debug!(%conn, "the client closed its end");
                break Ended::ByPeer;
            }
            Err(e) => {
                tracing::debug!(%conn, "the connection failed: {e}");
                break Ended::ByPeer;
            }
            Ok(n) => n,
        };
        opening.remember(&buf[..n]);
        decoder.feed(&buf[..n]);

        loop {
            // Checked per packet as well as per read, because one read can
            // carry many frames and the packet that got this connection closed
            // may be among the first of them.
            if by_runtime(&closed) {
                break 'reading Ended::ByRuntime;
            }
            match decoder.next_packet() {
                Ok(Some(packet)) => {
                    if !dispatch_packet(&packet, conn, profile, handle, &mut direct).await {
                        // Silent until now, and it is the one close a client
                        // cannot tell from a network fault.
                        tracing::warn!(
                            %conn,
                            id = packet.id,
                            "the runtime would not take this packet; closing",
                        );
                        break 'reading Ended::RuntimeGone;
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    tracing::warn!(
                        %conn,
                        looks_like = %opening.describe(max_body),
                        "framing error, closing: {e}",
                    );
                    break 'reading Ended::ByPeer;
                }
            }
        }
    };
    handle.closing.forget(conn);
    match ended {
        // The runtime already ran the disconnect when it closed the connection.
        Ended::ByRuntime => {
            tracing::debug!(%conn, "the runtime closed this connection; no longer reading")
        }
        Ended::RuntimeGone => {}
        Ended::ByPeer => {
            let _ = handle.send(RuntimeMsg::Disconnected { conn }).await;
        }
    }
}

/// Why [`read_loop`] stopped.
enum Ended {
    /// The peer closed, the socket failed, or the stream desynchronised. The
    /// runtime has not heard, and is told.
    ByPeer,
    /// The runtime closed the connection and has already disconnected it.
    ByRuntime,
    /// The runtime would not take a message, so it cannot be told either.
    RuntimeGone,
}

/// The first bytes a connection sent, kept so a framing failure can be explained.
///
/// A connection whose frames do not decode closes having said nothing, which is
/// the one failure this protocol family cannot diagnose from the client side. The
/// server is the only party that can report it, and to report anything useful it
/// has to still have the bytes: the decoder has consumed them by the time the
/// error surfaces.
///
/// This matters most for PES 2021, whose framing is a hypothesis rather than an
/// observation. See `pes_proto::identify`.
#[derive(Default)]
struct Opening {
    /// Capped at one header plus one digest, which is all
    /// [`pes_proto::identify`] reads. A connection sending megabytes of
    /// undecodable traffic must not be able to make the server hold them.
    bytes: Vec<u8>,
}

impl Opening {
    /// How much is worth keeping: the 24-byte prefix every framing in this
    /// family shares, and a little of the body so a length field can be checked
    /// against what followed it.
    const KEEP: usize = 64;

    fn remember(&mut self, chunk: &[u8]) {
        if self.bytes.len() >= Self::KEEP {
            return;
        }
        let room = Self::KEEP - self.bytes.len();
        self.bytes
            .extend_from_slice(&chunk[..chunk.len().min(room)]);
    }

    fn describe(&self, max_body: usize) -> String {
        pes_proto::identify::describe(&self.bytes, max_body)
    }
}

/// Route one decoded packet. Returns false if the runtime has gone away.
async fn dispatch_packet<P: TitleProfile>(
    packet: &Packet,
    conn: ConnId,
    profile: &P,
    handle: &RuntimeHandle,
    direct: &mut PacketBuf,
) -> bool {
    // `RUST_LOG=pes_wire=trace` shows every request and reply with the head of
    // its body: what a first run of a title whose layouts are not read yet needs.
    tracing::trace!(
        target: "pes_wire",
        %conn,
        id = %format_args!("{:#06x}", packet.id),
        name = profile.describe(packet.id),
        len = packet.body.len(),
        head = %crate::outbox::hex_head(&packet.body),
        "in"
    );
    // Recorded before anything else this packet produces, so a reply generated
    // by the same request already sees it.
    if let Some(park) = profile.park(packet) {
        if !handle.send(RuntimeMsg::Park { conn, park }).await {
            return false;
        }
    }
    direct.clear();
    if profile.handle_directly(packet, direct) {
        let packets = direct.iter().map(|(id, b)| (id, b.to_vec())).collect();
        if !handle.send(RuntimeMsg::Direct { conn, packets }).await {
            return false;
        }
        return match profile.side_effect(conn, packet) {
            Some(cmd) => handle.send(RuntimeMsg::Command(cmd)).await,
            None => true,
        };
    }
    match profile.parse(conn, packet) {
        Parsed::Command(cmd) => {
            if !handle.send(RuntimeMsg::Command(cmd)).await {
                return false;
            }
            // After the command, on the same queue, so the World has applied it
            // when the follow-up arrives.
            match profile.side_effect(conn, packet) {
                Some(cmd) => handle.send(RuntimeMsg::Command(cmd)).await,
                None => true,
            }
        }
        Parsed::Consumed => true,
        // Never a silent drop. A client left waiting on a reply that is not
        // coming is indistinguishable from a network fault, which is the one
        // failure an operator cannot diagnose. Count it, and refuse it if the
        // title can name a reply packet. See `crate::coverage`.
        Parsed::Unhandled(key) => report(packet, key, conn, profile, handle, Gap::NoHandler).await,
        Parsed::Malformed => {
            let key = profile.request_key(packet);
            report(packet, key, conn, profile, handle, Gap::BadBody).await
        }
    }
}

/// Record a packet the title could not serve, and refuse it where it can.
async fn report<P: TitleProfile>(
    packet: &Packet,
    key: RequestKey,
    conn: ConnId,
    profile: &P,
    handle: &RuntimeHandle,
    gap: Gap,
) -> bool {
    let reply = profile.unhandled_reply(&key);
    handle
        .send(RuntimeMsg::Unserved {
            conn,
            key,
            body: packet.body.clone(),
            gap,
            reply: reply.map(|r| r.packets),
        })
        .await
}

/// Write buffers to a socket as the runtime produces them.
pub async fn write_loop<W>(dst: W, rx: mpsc::Receiver<Queued>)
where
    W: tokio::io::AsyncWriteExt + Unpin,
{
    write_loop_for(ConnId(0), dst, rx).await
}

/// The same, naming the connection so its close can be explained.
///
/// This half owns the shutdown: when the runtime drops the connection's sender
/// this loop ends and calls `shutdown`, which is a FIN the client reports as
/// the server having disconnected. PES 2013 renders that as "Unable to
/// connect.", one of five failures sharing that dialog, so the server saying
/// which it was is the only way to tell them apart without a debugger. See
/// `corpus/pes2013/reference/dialog-errors.txt`.
pub async fn write_loop_for<W>(conn: ConnId, mut dst: W, mut rx: mpsc::Receiver<Queued>)
where
    W: tokio::io::AsyncWriteExt + Unpin,
{
    let mut wrote = 0usize;
    let why = loop {
        match rx.recv().await {
            Some(bytes) => {
                match tokio::time::timeout(WRITE_STALL_LIMIT, dst.write_all(&bytes[..])).await {
                    Ok(Ok(())) => {}
                    Ok(Err(_)) => break "the socket refused a write",
                    Err(_) => break "the peer stopped reading",
                }
                wrote += 1;
            }
            None => break "the runtime dropped this connection",
        }
    };
    // Paired with the read loop's own demotion above, for the same reason:
    // one per connection, and this era makes many of those per login.
    tracing::debug!(%conn, packets = wrote, "closing the write half: {why}");
    let _ = dst.shutdown().await;
}

/// Register a connection and return the channel its writer should read.
///
/// Takes the runtime's default title, which is right for a deployment serving
/// one. A listener for a second title must use [`register_as`], or its
/// connections render through the wrong profile.
pub async fn register(handle: &RuntimeHandle, conn: ConnId) -> Option<mpsc::Receiver<Queued>> {
    register_inner(handle, conn, None).await
}

/// Register a connection as speaking `title`.
///
/// Every game hardcodes its own ports, so the accepting listener already knows
/// which one is speaking and nothing has to be inferred from the traffic.
pub async fn register_as(
    handle: &RuntimeHandle,
    conn: ConnId,
    title: pes_proto::Title,
) -> Option<mpsc::Receiver<Queued>> {
    register_inner(handle, conn, Some(title)).await
}

async fn register_inner(
    handle: &RuntimeHandle,
    conn: ConnId,
    title: Option<pes_proto::Title>,
) -> Option<mpsc::Receiver<Queued>> {
    let (tx, rx) = mpsc::channel(WRITER_QUEUE_DEPTH);
    // Before the runtime hears of it, so the runtime cannot close it first.
    handle.closing.open(conn);
    let registered = handle
        .send(RuntimeMsg::Connected {
            conn,
            writer: tx,
            title,
        })
        .await;
    if !registered {
        handle.closing.forget(conn);
    }
    registered.then_some(rx)
}

/// Outbox handed to new connections. Exposed so a deployment can size it.
/// The time as Unix seconds, for [`World::set_now`].
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn default_outbox() -> Outbox {
    Outbox::default()
}

/// Effects a turn produced, for tests that assert on them.
pub fn effect_targets(effects: &[Effect]) -> Vec<ConnId> {
    effects
        .iter()
        .flat_map(|e| match e {
            Effect::Send { conn, .. } | Effect::Disconnect { conn } => vec![*conn],
            Effect::Broadcast { conns, .. } => conns.clone(),
        })
        .collect()
}

/// Run one World step so that a panic in it costs that step and not the
/// process. The World is a single task that owns every session: a panic
/// reachable from one malformed client packet would otherwise end the server
/// for everyone. The step's effects are lost and the panic is logged; the
/// World may be left part-updated, which is a smaller harm than a restart that
/// drops every player (CHOSEN).
fn guarded<T: Default>(what: &str, step: impl FnOnce() -> T) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(step)) {
        Ok(out) => out,
        Err(_) => {
            tracing::error!(what, "a World step panicked; its result is dropped");
            T::default()
        }
    }
}

#[cfg(test)]
mod guarded_tests {
    use super::{guarded, queued_bytes, Queued};

    #[test]
    fn a_panicking_step_yields_the_default_and_the_caller_survives() {
        let out: Vec<u8> = guarded("test", || panic!("malformed input"));
        assert!(out.is_empty());
        assert_eq!(guarded("test", || 7u32), 7);
    }

    /// A peer that stops reading ends its writer after [`super::WRITE_STALL_LIMIT`],
    /// which drops what was queued for it and so stops it counting against
    /// everyone's limit.
    #[tokio::test(start_paused = true)]
    async fn a_writer_whose_peer_stops_reading_ends() {
        let (_unread, end) = tokio::io::duplex(16);
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        tx.try_send(Queued::new(vec![7u8; 1024])).unwrap();
        tx.try_send(Queued::new(vec![7u8; 1024])).unwrap();
        let writer = tokio::spawn(super::write_loop_for(pes_world::ConnId(9), end, rx));
        tokio::time::sleep(super::WRITE_STALL_LIMIT / 2).await;
        assert!(!writer.is_finished(), "still within the limit");
        tokio::time::sleep(super::WRITE_STALL_LIMIT).await;
        assert!(writer.is_finished(), "past the limit the writer gives up");
        assert!(
            tx.try_send(Queued::new(vec![0u8; 1])).is_err(),
            "its queue is gone"
        );
    }

    #[test]
    fn a_queued_buffer_counts_while_it_is_held() {
        let held = Queued::new(vec![0u8; 3_000_001]);
        assert!(queued_bytes() >= 3_000_001);
        assert_eq!(held.len(), 3_000_001);
    }
}
