//! The bridge between domain messages and wire packets.
//!
//! This trait is the entire per-title surface. Everything else in this crate is
//! shared, which is what makes adding a title a matter of writing one profile
//! and not a second server.

use pes_proto::{Framing, Packet};
use pes_world::command::Message;
use pes_world::ConnId;

use crate::packetbuf::PacketBuf;
use crate::parked::{Correlation, Park, Parked, UNCORRELATED};

/// What a title made of an inbound packet.
///
/// Three-valued rather than an `Option` because two very different situations
/// both produce no command, and conflating them is what lets an unimplemented
/// packet disappear without trace:
///
/// - A login packet produces no command because authentication happens on the
///   connection task rather than in the World. That is [`Parsed::Consumed`], and
///   it is correct and complete.
/// - A packet for a handler nobody has written yet produces no command because
///   there is nothing to produce. That is [`Parsed::Unhandled`], and it needs to
///   be counted and answered.
///
/// While `parse` returned `Option`, both were `None`, so the second silently
/// looked like the first.
#[derive(Debug)]
pub enum Parsed {
    /// Drive the World with this command.
    Command(pes_world::Command),
    /// Recognised and deliberately handled elsewhere, or carrying nothing the
    /// domain needs. Complete as it stands.
    Consumed,
    /// No handler exists. The runtime records it and refuses it if the title can
    /// name a reply packet.
    ///
    /// Carries how the request named itself rather than letting the runtime take
    /// the packet id, because the two eras name commands differently: a
    /// key-value title's unhandled request is a string inside an envelope, and
    /// the envelope id is the same for every command it carries. Reporting that
    /// id would say "0x0060 is unimplemented" for a title where 0x0060 is the
    /// only id there is. See [`RequestKey`].
    Unhandled(RequestKey),
    /// A handler exists, and the body did not parse.
    ///
    /// Kept apart from [`Parsed::Unhandled`] because it means something different
    /// and more urgent. An unhandled id is work nobody has done yet. A malformed
    /// body on an id we do handle means our layout is wrong, or the client sends
    /// something we did not expect, and either way a handler we believe is
    /// finished is not. Both are answered the same way; only the report differs.
    Malformed,
}

impl Parsed {
    /// Wrap the `Option<Command>` a body parser returns, for an id this title
    /// does handle.
    ///
    /// `None` becomes [`Parsed::Malformed`] rather than a silent drop. Reaching
    /// here at all means the id matched a handler, so a body that will not parse
    /// is a defect worth surfacing.
    pub fn from_body(command: Option<pes_world::Command>) -> Self {
        match command {
            Some(c) => Parsed::Command(c),
            None => Parsed::Malformed,
        }
    }
}

/// How to answer a request no handler exists for.
///
/// Several packets, because the right answer is sometimes a list. A request the
/// recorded session answers with a begin, entry, end run is best answered with an empty
/// one: begin and end with nothing between them is a well-formed response the
/// client already understands, and a single status packet in its place is not.
///
/// # Why the bodies say success
///
/// A recorded session's default answer is the specification here (observed):
/// every packet its login, network-menu and main services do not handle is
/// answered on `id + 1` with four zero bytes, which is a success status. Real
/// clients work against that. An error code in its place is something no
/// recorded session sends, so its effect on a client is unknown, and guessing badly
/// here means a client gives up where it would otherwise have continued.
///
/// Its news service is the exception and ignores unknown packets entirely, which
/// is why `pes-service-news` answers nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnhandledReply {
    pub packets: Vec<(u16, Vec<u8>)>,
}

/// How a request named itself.
///
/// The one place the two eras' dispatch models meet. A fixed-binary title's
/// commands are `u16` packet ids; a key-value title's are strings carried inside
/// an envelope whose id is constant. Both have to reach the coverage report and
/// the unhandled-packet seam, and neither can be expressed as the other.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RequestKey {
    /// A numeric packet id. PES5 through WE2007.
    Id(u16),
    /// A named command inside an envelope. PES 2010 onwards.
    ///
    /// The envelope id is kept alongside the name because a title may carry
    /// commands in more than one envelope, and because a capture is indexed by
    /// packet id.
    Named { envelope: u16, command: String },
}

impl RequestKey {
    /// The packet id this request arrived on, whichever era it belongs to.
    pub fn envelope(&self) -> u16 {
        match self {
            RequestKey::Id(id) => *id,
            RequestKey::Named { envelope, .. } => *envelope,
        }
    }

    /// The command name, for a title whose commands are named.
    pub fn command(&self) -> Option<&str> {
        match self {
            RequestKey::Id(_) => None,
            RequestKey::Named { command, .. } => Some(command),
        }
    }
}

impl core::fmt::Display for RequestKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            RequestKey::Id(id) => write!(f, "{id:#06x}"),
            RequestKey::Named { envelope, command } => write!(f, "{envelope:#06x}/{command}"),
        }
    }
}

/// The four-byte success status of the default answer (observed).
pub const DEFAULT_STATUS: [u8; 4] = [0, 0, 0, 0];

impl UnhandledReply {
    /// One packet carrying the default success status.
    pub fn status(id: u16) -> Self {
        Self {
            packets: vec![(id, DEFAULT_STATUS.to_vec())],
        }
    }

    /// An empty list: a begin and an end with no entries between them.
    pub fn empty_list(begin: u16, end: u16) -> Self {
        Self {
            packets: vec![
                (begin, DEFAULT_STATUS.to_vec()),
                (end, DEFAULT_STATUS.to_vec()),
            ],
        }
    }

    /// The default answer for a packet nothing handles (observed).
    pub fn default_for(request: u16) -> Self {
        Self::status(request.wrapping_add(1))
    }
}

/// Renders domain messages into packets for one title.
pub trait TitleProfile {
    /// Framing parameters for this title's binary services.
    fn framing(&self) -> &Framing;

    /// Which title this profile serves.
    ///
    /// A listener binds one profile, and every game hardcodes its own ports, so
    /// the accepting listener already knows which game is speaking. Nothing has
    /// to be inferred from the traffic.
    fn variant(&self) -> pes_proto::Title;

    /// Render `message` into zero or more packets, appended to `out`.
    ///
    /// `out` is cleared by the caller beforehand and reused across calls, so an
    /// implementation should append and never allocate its own buffers.
    ///
    /// Rendering nothing is legitimate: some domain messages have no wire
    /// representation in a given title.
    fn render(&self, message: &Message, out: &mut PacketBuf);

    /// Translate an inbound packet into a domain command.
    ///
    /// See [`Parsed`] for why this is three-valued rather than an `Option`.
    fn parse(&self, conn: ConnId, packet: &Packet) -> Parsed;

    /// A short name for a packet id, for logs and coverage reports.
    ///
    /// The runtime asks the title rather than consulting a table of its own,
    /// because packet ids are not a fact about the family's wire format. Seven
    /// of them mean different things in PES5 and PES6, and the key-value
    /// generation has no numeric command ids at all: its commands are named
    /// strings inside an encrypted body, so a title there names the envelope and
    /// says so.
    ///
    /// Defaults to a placeholder rather than to a guess.
    fn describe(&self, _id: u16) -> &'static str {
        "UNKNOWN"
    }

    /// The key a packet this title could not handle should be recorded under.
    ///
    /// Defaults to the packet id, which is right for the fixed-binary era. A
    /// key-value title overrides it to name the command inside the envelope,
    /// because every one of its requests arrives on the same id.
    fn request_key(&self, packet: &Packet) -> RequestKey {
        RequestKey::Id(packet.id)
    }

    /// How to answer a request this title has no handler for.
    ///
    /// Returning `None` leaves the client waiting, which is the worst outcome
    /// this protocol has, so a title should return something wherever it can name
    /// a reply packet with confidence. See [`UnhandledReply`].
    ///
    /// Defaults to `None` so a new title profile is silent rather than wrong
    /// until someone works out its reply shapes.
    fn unhandled_reply(&self, _key: &RequestKey) -> Option<UnhandledReply> {
        None
    }

    /// A request this title wants remembered for a later reply.
    ///
    /// The key-value era's `CMD_WATCH_*` commands are sent once and left
    /// outstanding; the server answers them whenever the event happens. So the
    /// `rqid` they were sent under has to survive until then, per connection.
    ///
    /// Returning `None` means nothing to remember, which is right for nearly
    /// all of the fixed-binary era: it answers on a derived packet id and a
    /// broadcast is just another id the client knows how to receive. Its one
    /// exception is a room entry, answered on a different id for a creation
    /// and a join.
    ///
    /// See [`crate::parked`].
    fn park(&self, _packet: &Packet) -> Option<Park> {
        None
    }

    /// How a message correlates to something this recipient left outstanding.
    ///
    /// The dispatcher groups a broadcast's recipients by this value and renders
    /// once per group, so a title that does not correlate returns the same value
    /// for everyone and body sharing is unchanged.
    ///
    /// **Must be derived from this recipient's own parked requests.** Echoing the
    /// `rqid` of whichever request caused the event corrupts other connections:
    /// a reply's `rqid` selects which of *that* connection's outstanding requests
    /// it answers. A joining player's `rqid=11` landing on the room owner, where
    /// 11 was the owner's own member-list request, drops the owner's connection
    /// (inferred).
    fn correlation(&self, _parked: &Parked, _message: &Message) -> Correlation {
        UNCORRELATED
    }

    /// Render `message` for a recipient with this correlation value.
    ///
    /// Defaults to [`Self::render`], which is right for any title that does not
    /// correlate. A title that does overrides this and leaves `render` to
    /// delegate here with its unsolicited value.
    fn render_with(&self, _correlation: Correlation, message: &Message, out: &mut PacketBuf) {
        self.render(message, out)
    }

    /// Render `message` for one named recipient.
    ///
    /// The dispatcher renders once per title and shares the bytes, so a title
    /// whose replies depend on what that one client already holds overrides
    /// this and [`Self::renders_per_connection`]. Defaults to
    /// [`Self::render_with`].
    fn render_for(
        &self,
        _conn: ConnId,
        correlation: Correlation,
        message: &Message,
        out: &mut PacketBuf,
    ) {
        self.render_with(correlation, message, out)
    }

    /// The most bytes one connection may have buffered in one runtime turn
    /// before it is dropped as not reading. A title whose pushes grow with the
    /// lobby raises it; see [`crate::outbox::DEFAULT_CAPACITY`].
    fn outbox_capacity(&self) -> usize {
        crate::outbox::DEFAULT_CAPACITY
    }

    /// Whether a broadcast has to be rendered once per recipient
    /// ([`Self::render_for`]) rather than once per correlation group.
    fn renders_per_connection(&self) -> bool {
        false
    }

    /// Whether this title touches domain state at all.
    ///
    /// A service that answers every request from configuration shares nothing
    /// between connections, so its replies do not have to be serialised behind
    /// the task that owns the `World`. Declaring it here lets the runtime keep
    /// such a connection entirely on its own task, where it scales across cores.
    ///
    /// Measured, not assumed: with everything funnelled through one runtime task
    /// the news service used 1.08 cores of four under concurrent load. The
    /// `World` genuinely does serialise, and that is deliberate, but a service
    /// with no `World` to serialise against should not pay for one.
    ///
    /// A title returning `true` must produce nothing from [`Self::parse`] and
    /// nothing from [`Self::render`]; the runtime will never call them.
    fn is_stateless(&self) -> bool {
        false
    }

    /// Answer a packet directly, without going through the World.
    ///
    /// Heartbeats are the reason this exists: they must be echoed on every service,
    /// they carry no domain meaning, and routing thousands of them per minute
    /// through the state machine would be pure overhead.
    ///
    /// Returning `true` means the packet was handled and needs no further work.
    fn handle_directly(&self, _packet: &Packet, _out: &mut PacketBuf) -> bool {
        false
    }

    /// A second World command a packet also causes.
    ///
    /// For a request whose reply carries nothing the World decides but whose
    /// content the World should keep: PES 2013's `CMD_SEND_IPANDPORT_NTL` is a
    /// report the client wants acknowledged at once, and its addresses are what
    /// every other player in a room is later given. Answering it directly and
    /// routing nothing lost them; routing it alone left the client waiting on a
    /// reply the World never sends. And for a routed request whose outcome
    /// another reply has to reflect, such as a room list re-sent after joining a
    /// room. The runtime calls this after a direct reply or after the routed
    /// command, and sends the command after either.
    fn side_effect(&self, _conn: ConnId, _packet: &Packet) -> Option<pes_world::Command> {
        None
    }

    /// Release any state this profile keeps for `conn`, outside the `World`.
    ///
    /// The runtime calls this once, from [`crate::dispatch::Dispatcher::remove`],
    /// as its last look at a connection that has closed. Defaults to nothing,
    /// which is correct for a title with no state keyed by `ConnId` beyond what
    /// the dispatcher itself already tracks (`register`/`remove`) - most of the
    /// fixed-binary era, and the key-value era's stateless handlers.
    ///
    /// A title that does keep such state overrides this. The key-value era's
    /// `ContextService` forwards it to `ContextHandler::forget`, which is where
    /// the actual per-connection maps live.
    fn forget(&self, _conn: ConnId) {}
}

/// A profile chosen at run time, for a listener whose connections can belong
/// to different titles.
///
/// A shared service port picks the title from the connection's first bytes
/// (or from what the address did before), so the profile type is not known
/// when the listener is built. This forwards every method, including the ones
/// with defaults: a method left out here would silently take the trait's
/// default for a profile that overrides it.
pub struct BoxedProfile(Box<dyn TitleProfile + Send + Sync>);

impl BoxedProfile {
    pub fn new<P: TitleProfile + Send + Sync + 'static>(profile: P) -> Self {
        Self(Box::new(profile))
    }
}

impl TitleProfile for BoxedProfile {
    fn framing(&self) -> &Framing {
        self.0.framing()
    }
    fn variant(&self) -> pes_proto::Title {
        self.0.variant()
    }
    fn render(&self, message: &Message, out: &mut PacketBuf) {
        self.0.render(message, out)
    }
    fn parse(&self, conn: ConnId, packet: &Packet) -> Parsed {
        self.0.parse(conn, packet)
    }
    fn describe(&self, id: u16) -> &'static str {
        self.0.describe(id)
    }
    fn request_key(&self, packet: &Packet) -> RequestKey {
        self.0.request_key(packet)
    }
    fn unhandled_reply(&self, key: &RequestKey) -> Option<UnhandledReply> {
        self.0.unhandled_reply(key)
    }
    fn park(&self, packet: &Packet) -> Option<Park> {
        self.0.park(packet)
    }
    fn correlation(&self, parked: &Parked, message: &Message) -> Correlation {
        self.0.correlation(parked, message)
    }
    fn render_with(&self, correlation: Correlation, message: &Message, out: &mut PacketBuf) {
        self.0.render_with(correlation, message, out)
    }
    fn render_for(
        &self,
        conn: ConnId,
        correlation: Correlation,
        message: &Message,
        out: &mut PacketBuf,
    ) {
        self.0.render_for(conn, correlation, message, out)
    }
    fn outbox_capacity(&self) -> usize {
        self.0.outbox_capacity()
    }
    fn renders_per_connection(&self) -> bool {
        self.0.renders_per_connection()
    }
    fn is_stateless(&self) -> bool {
        self.0.is_stateless()
    }
    fn handle_directly(&self, packet: &Packet, out: &mut PacketBuf) -> bool {
        self.0.handle_directly(packet, out)
    }
    fn side_effect(&self, conn: ConnId, packet: &Packet) -> Option<pes_world::Command> {
        self.0.side_effect(conn, packet)
    }
    fn forget(&self, conn: ConnId) {
        self.0.forget(conn)
    }
}

#[cfg(test)]
mod boxed_tests {
    use super::*;

    struct Marks;
    impl TitleProfile for Marks {
        fn framing(&self) -> &Framing {
            &Framing::PES6
        }
        fn variant(&self) -> pes_proto::Title {
            pes_proto::Title::Pes5
        }
        fn render(&self, _: &Message, _: &mut PacketBuf) {}
        fn parse(&self, _: ConnId, _: &Packet) -> Parsed {
            Parsed::Consumed
        }
        fn describe(&self, _: u16) -> &'static str {
            "MARK"
        }
        fn is_stateless(&self) -> bool {
            true
        }
        fn outbox_capacity(&self) -> usize {
            7
        }
    }

    #[test]
    fn a_boxed_profile_forwards_what_the_inner_one_overrides() {
        let boxed = BoxedProfile::new(Marks);
        assert_eq!(boxed.variant(), pes_proto::Title::Pes5);
        assert_eq!(boxed.describe(1), "MARK");
        assert!(boxed.is_stateless());
        assert_eq!(boxed.outbox_capacity(), 7);
    }
}
