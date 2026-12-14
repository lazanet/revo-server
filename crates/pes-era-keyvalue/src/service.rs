//! One service of this era, whatever context it serves.
//!
//! Every context speaks the same protocol. A request arrives on [`ENVELOPE_ID`],
//! Blowfish-encrypted, naming its command in `msg` and its context in `svrtype`;
//! a reply goes back on the same id carrying `rqid` and `result`. Only the set of
//! commands differs.
//!
//! So the decryption, the envelope, the `rqid` echo, the unimplemented-command
//! seam and the coverage key live here once, and a context is a
//! [`ContextHandler`] that answers commands. Adding the fourth context is a file
//! of handlers, not another copy of this.
//!
//! # What the service does that a handler does not
//!
//! - Decrypts and re-encrypts. A handler sees a [`KvMessage`].
//! - Answers `CMD_DISCONNECT`, which every context has and which means the same
//!   thing in all of them.
//! - Checks the `svrtype` the request carries against the context this service
//!   is bound to, and says so when they disagree. That disagreement is a real
//!   signal: it means the client believes it is somewhere else, which is what a
//!   wrong server list produces.
//! - Answers a command no handler claims, because silence is the one failure
//!   this protocol family cannot diagnose.

use pes_proto::{Framing, KvMessage, LoginCipher, Packet, Title};
use pes_runtime::parked::{Correlation, Parked, UNCORRELATED};
use pes_runtime::{PacketBuf, Parsed, RequestKey, TitleProfile, UnhandledReply};
use pes_world::command::Message;
use pes_world::Command;
use pes_world::ConnId;

use crate::context::{self, Context, Tag};
use crate::envelope::{self, BodyFormat, ResultCode, ENVELOPE_ID};

/// The command every context ends on.
///
/// A client sends it and then reconnects somewhere else. It is answered here
/// rather than by a handler because it means the same thing in every context.
pub const DISCONNECT: &str = "CMD_DISCONNECT";

/// A field a World-rendered reply carries to name the request it answers.
///
/// The service stamps every rendered reply with one correlation, chosen from
/// the recipient's parked requests by the message alone. That cannot tell apart
/// two requests the same message can answer: PES 2021 is answered its
/// `CMD_JOIN_ROOM_NTL` and sent its room's member list from one
/// `Message::PeerAddresses`, and each carries its own request's number. A
/// handler that kept the number when the request arrived puts it here; the
/// service moves it to `rqid` and removes this field, which never reaches the
/// wire.
pub const ANSWERS: &str = "\u{1}answers";

/// How complete an answer to one command is.
///
/// Worth tracking per command, because "answered" means three different things
/// in this era and the difference decides whether anything is left to do.
///
/// The distinction comes straight from the reverse engineering, which recorded
/// for each of 123 call sites which response fields the client actually reads.
/// Where it read only `result`, a bare reply is not a stub: it is the whole
/// answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fidelity {
    /// The client reads only `result`. A bare reply is the complete answer and
    /// there is nothing further to learn.
    Complete,
    /// Every field the client reads is known, and this handler sends them.
    Full,
    /// The client hands this response to a parser nobody has decompiled, so the
    /// fields it reads are unknown. The reply is well-formed and incomplete.
    Partial,
    /// Nobody has mapped this command at all. It is answered by the blanket rule
    /// in [`crate::catalog`], from its name, and not from any knowledge of what
    /// it does.
    ///
    /// Kept apart from [`Fidelity::Partial`], which means somebody read the
    /// decompile and found the response unresolved. This one means nobody looked.
    Unmapped,
}

impl Fidelity {
    /// Whether anything is left to find out about this command.
    pub fn is_settled(self) -> bool {
        matches!(self, Fidelity::Complete | Fidelity::Full)
    }
}

/// What one context answers.
pub trait ContextHandler: std::fmt::Debug {
    /// Which context this serves.
    fn context(&self) -> Context;

    /// Whether this handler serves `context`.
    ///
    /// One context for almost every handler, which is the default. The 2021
    /// generation multiplexes its contexts onto one listener, so a handler bound
    /// there genuinely serves several and a request tagged with any of them is
    /// not the misdirection [`ContextService`] warns about.
    fn serves(&self, context: Context) -> bool {
        context == self.context()
    }

    /// Every command this handler knows.
    ///
    /// Used by the coverage report, so it can say which of a known set has not
    /// been seen rather than only which have.
    fn commands(&self) -> &'static [&'static str];

    /// Answer one request.
    ///
    /// `None` means the command is not this handler's, and the service answers
    /// it with a refusal rather than dropping it.
    fn answer(&self, request: &KvMessage) -> Option<KvMessage>;

    /// Further frames the same request produces, after the acknowledgement.
    ///
    /// One request can draw several replies in this era, and the acknowledgement
    /// is only the first of them. The recorded session carries `MSG_REQCCODE` with an
    /// ack and then a second frame named `MSG_CHALLENGE` carrying the challenge
    /// itself, both stamped with the request's `rqid`. A client that reads the
    /// ack and waits for the rest would hang on a server that sent one frame.
    ///
    /// Empty for a command whose answer is one frame, which is most of them.
    fn follow_up(&self, _request: &KvMessage, _reply: &KvMessage) -> Vec<KvMessage> {
        Vec::new()
    }

    /// How complete this handler's answer to a command is.
    ///
    /// `None` for a command it does not know. Defaults to [`Fidelity::Partial`]
    /// for every command it does, which is the safe answer: a handler that has
    /// not thought about this should not claim to be finished.
    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        self.commands()
            .contains(&command)
            .then_some(Fidelity::Partial)
    }

    /// Whether anything in this handler reaches the World.
    ///
    /// Drives [`ContextService::is_stateless`], so a context gains its runtime
    /// serialisation by adding a bridge rather than by anyone remembering to set
    /// a flag.
    fn routes_to_world(&self) -> bool {
        false
    }

    /// Every command this handler answers.
    ///
    /// Defaults to [`Self::commands`]. A [`Chain`] overrides it to walk both
    /// halves, which a `&'static` slice cannot express.
    fn all_commands(&self) -> Vec<&'static str> {
        self.commands().to_vec()
    }

    /// Translate a request into a `World` command, if this handler routes it.
    ///
    /// `None` means the handler answers the command itself, or does not claim it
    /// at all. A handler that returns a command here must return `None` from
    /// [`Self::answer`] for the same request, or the service would answer it
    /// twice.
    fn world_command(&self, _conn: ConnId, _request: &KvMessage) -> Option<Command> {
        None
    }

    /// A World command a request also causes when it is answered here.
    ///
    /// For a report the client wants acknowledged at once and the World should
    /// still keep; see `pes_runtime::profile::TitleProfile::side_effect`.
    fn world_side_effect(&self, _conn: ConnId, _request: &KvMessage) -> Option<Command> {
        None
    }

    /// Turn a domain message into the replies this era sends for it.
    ///
    /// Without `rqid`: only the service knows which connection a reply is for,
    /// and therefore which of that connection's outstanding requests it answers.
    fn render_world(&self, _message: &Message) -> Vec<KvMessage> {
        Vec::new()
    }

    /// [`Self::render_world`] for one recipient, for a handler whose replies
    /// depend on what that client already holds. See
    /// [`Self::renders_per_connection`].
    fn render_world_for(&self, _conn: ConnId, message: &Message) -> Vec<KvMessage> {
        self.render_world(message)
    }

    /// [`Self::render_world_for`], letting a handler hand back one message that
    /// many recipients receive unchanged.
    ///
    /// A push that is the same list for every occupant (the lobby player list)
    /// is built once and returned as [`SharedRender::Shared`] with the same
    /// `Arc` for each of them, which lets the service encode it once. The
    /// handler must produce the identical message for identical recipient state;
    /// the service keys its frame cache on the `Arc` itself.
    fn render_world_shared(&self, conn: ConnId, message: &Message) -> SharedRender {
        SharedRender::Owned(self.render_world_for(conn, message))
    }

    /// Whether [`Self::render_world_for`] can differ between recipients.
    fn renders_per_connection(&self) -> bool {
        false
    }

    /// Which of a recipient's outstanding requests a message answers.
    ///
    /// Defaults to zero, the unsolicited value. See `pes_runtime::parked` for why
    /// this must come from the recipient's own parked requests.
    fn correlation(&self, _parked: &Parked, _message: &Message) -> Correlation {
        UNCORRELATED
    }

    /// Commands this handler answers as completely as anyone knows how.
    ///
    /// The useful half of a coverage report for this era: the gap is not which
    /// commands are answered, since all of them are, but which answers are
    /// finished.
    fn settled(&self) -> Vec<&'static str> {
        self.all_commands()
            .into_iter()
            .filter(|c| self.fidelity(c).is_some_and(Fidelity::is_settled))
            .collect()
    }

    /// Release any state this handler keeps for `conn`, outside the `World`.
    ///
    /// [`ContextService`] calls this from `TitleProfile::forget`, itself called
    /// once a connection has closed. Defaults to nothing, which is correct for
    /// every handler that answers from configuration or from the World alone.
    /// A handler with its own connection-keyed map (a process-wide static, kept
    /// that way because the instance answering a connection's requests and the
    /// instance rendering the World's messages to it are different objects -
    /// see `crate::pes2021_world::players` for why) overrides this to remove
    /// its entry, or it grows for the life of the process.
    fn forget(&self, _conn: ConnId) {}
}

/// Two handlers on one connection.
///
/// The menu and the lobby are two `svrtype` tags reaching one destination, so a
/// client works through both command sets on the same socket. Composing the
/// handlers is what lets that be one service without either of them knowing
/// about the other.
///
/// Tried in order, so the first handler that claims a command wins. Overlapping
/// command sets are a bug in whoever built the chain rather than something to
/// resolve at runtime, and [`Chain::overlap`] is what a test uses to check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain<A, B> {
    pub first: A,
    pub second: B,
}

impl<A: ContextHandler, B: ContextHandler> Chain<A, B> {
    pub fn new(first: A, second: B) -> Self {
        Self { first, second }
    }

    /// Commands both halves claim.
    ///
    /// Should be empty. A command in both is served by the first, silently, and
    /// that is the kind of thing worth failing a test over rather than
    /// discovering from a client.
    pub fn overlap(&self) -> Vec<&'static str> {
        self.first
            .commands()
            .iter()
            .copied()
            .filter(|c| self.second.commands().contains(c))
            .collect()
    }
}

impl<A: ContextHandler, B: ContextHandler> ContextHandler for Chain<A, B> {
    /// The first handler's context. A chain serves one destination, and the
    /// first half is the one that names it.
    fn context(&self) -> Context {
        self.first.context()
    }

    /// Either half serving it is enough.
    ///
    /// This is what makes a chain across contexts honest: a chain of a gate and
    /// an account handler really does answer both, so a request tagged either
    /// way has arrived where it belongs.
    fn serves(&self, context: Context) -> bool {
        self.first.serves(context) || self.second.serves(context)
    }

    fn commands(&self) -> &'static [&'static str] {
        // Both sets cannot be concatenated into one `&'static` slice at runtime,
        // and the coverage report wants every command, so this reports the first
        // half and `fidelity` covers both. `settled` is overridden below to walk
        // the union.
        self.first.commands()
    }

    /// Every command either half answers, deduplicated.
    ///
    /// Walks both, unlike [`Self::commands`], which cannot. Used by the coverage
    /// report, where allocating once is not a concern.
    fn all_commands(&self) -> Vec<&'static str> {
        let mut out = self.first.all_commands();
        for c in self.second.all_commands() {
            if !out.contains(&c) {
                out.push(c);
            }
        }
        out
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        self.first
            .fidelity(command)
            .or_else(|| self.second.fidelity(command))
    }

    fn settled(&self) -> Vec<&'static str> {
        let mut out = self.first.settled();
        out.extend(self.second.settled());
        out
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        self.first
            .answer(request)
            .or_else(|| self.second.answer(request))
    }

    /// Follows the same first-wins rule the answer does, so the half that
    /// produced the acknowledgement is the half that continues it.
    fn follow_up(&self, request: &KvMessage, reply: &KvMessage) -> Vec<KvMessage> {
        let first = self.first.follow_up(request, reply);
        if first.is_empty() {
            self.second.follow_up(request, reply)
        } else {
            first
        }
    }

    fn world_command(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        self.first
            .world_command(conn, request)
            .or_else(|| self.second.world_command(conn, request))
    }

    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        self.first
            .world_side_effect(conn, request)
            .or_else(|| self.second.world_side_effect(conn, request))
    }

    fn render_world(&self, message: &Message) -> Vec<KvMessage> {
        let first = self.first.render_world(message);
        if first.is_empty() {
            self.second.render_world(message)
        } else {
            first
        }
    }

    fn render_world_for(&self, conn: ConnId, message: &Message) -> Vec<KvMessage> {
        let first = self.first.render_world_for(conn, message);
        if first.is_empty() {
            self.second.render_world_for(conn, message)
        } else {
            first
        }
    }

    fn render_world_shared(&self, conn: ConnId, message: &Message) -> SharedRender {
        match self.first.render_world_shared(conn, message) {
            SharedRender::Owned(first) if first.is_empty() => {
                self.second.render_world_shared(conn, message)
            }
            first => first,
        }
    }

    fn renders_per_connection(&self) -> bool {
        self.first.renders_per_connection() || self.second.renders_per_connection()
    }

    fn routes_to_world(&self) -> bool {
        self.first.routes_to_world() || self.second.routes_to_world()
    }

    /// Both halves, unconditionally. Unlike every method above, this is not a
    /// first-wins choice: either half may hold its own connection-keyed state,
    /// and both need to hear that `conn` is gone.
    fn forget(&self, conn: ConnId) {
        self.first.forget(conn);
        self.second.forget(conn);
    }

    fn correlation(&self, parked: &Parked, message: &Message) -> Correlation {
        // The first half that has an opinion wins. A handler with no watches
        // returns the unsolicited value, which is also what "no opinion" is, so
        // the second is asked whenever the first says zero.
        match self.first.correlation(parked, message) {
            UNCORRELATED => self.second.correlation(parked, message),
            c => c,
        }
    }
}

/// A service for one context of one title.
#[derive(Debug, Clone)]
pub struct ContextService<H> {
    handler: H,
    framing: Framing,
    title: Title,
    /// The message currently arriving in pieces, if one is.
    ///
    /// **One per connection, not one per deployment.** `serve` builds a profile
    /// inside the per-connection task, so each connection holds its own service
    /// and its own partial transfer; a map keyed by connection would be storing
    /// what the ownership already says.
    ///
    /// This is the interior mutability [`ContextService::into_handler`] says the
    /// service does not have, and the exception is narrow on purpose: the lock
    /// is taken only for the three chunk ids, which a session sends once when it
    /// uploads an avatar, and never on the path an ordinary command takes. See
    /// [`envelope::Chunk`].
    partial: std::sync::Arc<std::sync::Mutex<Option<Partial>>>,
    /// The last frame body decoded, and what it decoded to.
    ///
    /// The runtime asks about one packet several times (`park`, then
    /// `handle_directly`, then `side_effect` or `parse`, and `request_key` when
    /// nothing serves it), and each question would otherwise decrypt, inflate
    /// and parse the body again. Reused only for a byte-identical body, which
    /// decodes identically under this service's fixed key and format. Per
    /// connection, like `partial`, so the lock is never contended. See
    /// [`ContextService::decode`].
    decoded: std::sync::Arc<std::sync::Mutex<Option<Decoded>>>,
    /// Per-frame-position memo for [`ContextService::frames_for`].
    frame_memos: std::sync::Arc<std::sync::Mutex<Vec<pes_proto::crypt::BlockMemo>>>,
    /// The frames of the last shared message, so a lobby push built once is
    /// stamped, split and encrypted once for all its recipients.
    shared_frames: std::sync::Arc<std::sync::Mutex<SharedFrames>>,
    /// What gates the warnings a single frame can raise: one that does not
    /// decode, a chunk out of order, a context the client got wrong. Each is
    /// said for the first few frames and then suppressed, so one connection
    /// cannot write a log line per frame. See [`pes_runtime::warn_budget`].
    warnings: std::sync::Arc<pes_runtime::WarnBudget>,
}

/// What a handler renders for one recipient: its own replies, or a message
/// shared with every other recipient of the same state.
#[derive(Debug)]
pub enum SharedRender {
    Owned(Vec<KvMessage>),
    Shared(std::sync::Arc<KvMessage>),
}

/// The frames of one shared message, by the request number they were stamped
/// with. The `Arc` is held so its address cannot be reused while it is the key.
#[derive(Debug, Default)]
struct SharedFrames {
    message: Option<std::sync::Arc<KvMessage>>,
    by_correlation: Vec<(Correlation, Frames)>,
}

type Frames = std::sync::Arc<Vec<(u16, Vec<u8>)>>;

/// Correlations kept per shared message. Recipients of one push mostly have
/// nothing parked and share correlation zero; a few differ (CHOSEN).
const SHARED_FRAME_CORRELATIONS: usize = 8;

/// A frame body and what [`envelope::decode_body_for`] made of it.
#[derive(Debug)]
struct Decoded {
    body: Vec<u8>,
    result: Result<KvMessage, envelope::BodyError>,
}

/// Bytes one connection may have buffered in one runtime turn. PES 2013 sends
/// every occupant the whole lobby list on each arrival, about 110 bytes a
/// player, and a turn that is behind folds several arrivals into one, so the
/// 64 KiB default dropped about half of a 200-player lobby entering at 5 a second
/// (OBSERVED: the drops stopped when the cap was raised). CHOSEN: 2 MiB, which
/// holds a thousand-player lobby's list nine times over; the buffer is only as
/// large as what was pushed, and a peer that does not read is still caught by
/// the writer queue.
const KEY_VALUE_OUTBOX_CAPACITY: usize = 2 * 1024 * 1024;

/// Frame positions of a split reply that keep a block memo; later frames are
/// encrypted in full. Bounds the memory a long reply can pin (CHOSEN).
const FRAME_MEMOS: usize = 64;

/// The largest decoded message [`ContextService::decode`] keeps between calls.
///
/// CHOSEN. The memo lives until the connection's next frame, so an idle
/// connection holds whatever its last frame decoded to; a deflated body can
/// inflate to `pes_proto::kv2021::MAX_INFLATED`, and holding that per idle
/// connection is the cost this bounds. Ordinary commands are a few hundred
/// bytes, and the largest message a real client was seen sending arrived split
/// and is decoded by `absorb_chunk`, not here. A message above this is not
/// kept, and is decoded again on each question about its packet.
const MAX_MEMO_BYTES: usize = 64 << 10;

/// Roughly how many bytes a message occupies, for [`MAX_MEMO_BYTES`].
///
/// Each value and record is charged a fixed overhead besides its text, so a
/// message of many empty records is not mistaken for a small one.
fn footprint(message: &KvMessage) -> usize {
    const OVERHEAD: usize = 32;
    fn value(v: &pes_proto::KvValue) -> usize {
        use pes_proto::KvValue;
        OVERHEAD
            + match v {
                KvValue::Number(_) | KvValue::Bool(_) => 0,
                KvValue::Text(t) => t.len(),
                KvValue::List(records) => records.iter().map(footprint).sum(),
                KvValue::Record(record) => footprint(record),
                KvValue::Array(values) => values.iter().map(value).sum(),
            }
    }
    OVERHEAD
        + message
            .iter()
            .map(|(k, v)| k.len() + value(v))
            .sum::<usize>()
}

/// The largest transfer [`Partial`] will reassemble.
///
/// CHOSEN: nothing establishes a real limit, but the client's own receive path
/// allocates exactly `total + 1` bytes from the FIRST frame's declared total
/// and zeroes them up front (see [`envelope::chunk_slice`]'s doc), so a real
/// client never declares more than it means to send, and the largest transfer
/// observed from one is 24,728 bytes. This is headroom above that, not a
/// measured ceiling: without it, a connection that declares a huge total (or
/// simply never sends a LAST frame) can grow [`Partial::bytes`] without bound
/// for as long as it keeps sending MORE frames, all inside one connection's own
/// per-connection `partial` field.
const MAX_PARTIAL_BYTES: usize = 1 << 20;

/// A message being reassembled from [`envelope::Chunk`] frames.
#[derive(Debug, Default)]
struct Partial {
    /// What the `FIRST` frame said the whole message would be.
    expected: u32,
    /// The rest of the `FIRST` frame's header: the size once inflated, and the
    /// storage flag. See [`envelope::chunk_slice`].
    uncompressed: u32,
    flag: u8,
    bytes: Vec<u8>,
}

impl<H: ContextHandler> ContextService<H> {
    /// Bind a handler to a title.
    ///
    /// Named `bind` rather than `new` so each context can give its own alias a
    /// `new` taking only the arguments that context needs.
    pub fn bind(title: Title, handler: H) -> Self {
        debug_assert_eq!(title.era(), pes_proto::Era::KeyValue);
        Self {
            handler,
            framing: title.spec().framing,
            title,
            partial: Default::default(),
            decoded: Default::default(),
            frame_memos: Default::default(),
            shared_frames: Default::default(),
            warnings: Default::default(),
        }
    }

    /// Take one piece of a split message, and answer it once the last arrives.
    ///
    /// Returns true for every chunk, because every chunk is this service's to
    /// deal with whether or not it completes a message. Returning false would
    /// send the frame on to `parse`, which would report it unhandled and log a
    /// gap that is not one.
    /// A finished transfer as the request it carries. `None`, said once, when
    /// it does not decode.
    fn assemble(&self, partial: &Partial) -> Option<KvMessage> {
        Some(match self.body_format() {
            envelope::BodyFormat::Text => {
                KvMessage::parse_payload(&String::from_utf8_lossy(&partial.bytes))
            }
            // The `FIRST` header minus its `this` field is exactly a 2021 inner
            // header - total, size once inflated, flag - so the message is
            // decoded as a single frame's body would be. The flag is 1, zlib,
            // on the one message a PES 2021 client was seen splitting
            // (observed: `CMD_SEND_GAME_SEQUENCE_DATA`).
            envelope::BodyFormat::MessagePack | envelope::BodyFormat::Json => {
                let mut inner = Vec::with_capacity(9 + partial.bytes.len());
                inner.extend_from_slice(&(partial.bytes.len() as u32).to_be_bytes());
                inner.extend_from_slice(&partial.uncompressed.to_be_bytes());
                inner.push(partial.flag);
                inner.extend_from_slice(&partial.bytes);
                let decoded = if self.body_format() == envelope::BodyFormat::Json {
                    pes_proto::kv2021::decode_json(&inner)
                } else {
                    pes_proto::kv2021::decode(&inner)
                };
                match decoded {
                    Ok(request) => envelope::rename(&request, envelope::MSGID, envelope::MSG),
                    Err(e) => {
                        if self.warnings.take() {
                            tracing::warn!(
                                context = %self.handler.context(),
                                bytes = partial.bytes.len(),
                                flag = partial.flag,
                                "a split message reassembled and did not decode: {e}",
                            );
                        }
                        return None;
                    }
                }
            }
        })
    }

    /// The request a `LAST` chunk would complete, without completing it, for
    /// [`TitleProfile::park`], which the runtime asks before
    /// `handle_directly` reassembles anything.
    fn peek_last(&self, packet: &Packet) -> Option<KvMessage> {
        let plain = envelope::decrypt_body(self.cipher(), &packet.body).ok()?;
        let (slice, _) = envelope::chunk_slice(envelope::Chunk::Last, &plain)?;
        let held = self.partial.lock().unwrap_or_else(|e| e.into_inner());
        let held = held.as_ref()?;
        let mut whole = Partial {
            expected: held.expected,
            uncompressed: held.uncompressed,
            flag: held.flag,
            bytes: held.bytes.clone(),
        };
        whole.bytes.extend_from_slice(slice);
        self.assemble(&whole)
    }

    fn absorb_chunk(&self, kind: envelope::Chunk, packet: &Packet, out: &mut PacketBuf) -> bool {
        let cipher = self.cipher();
        let plain = match envelope::decrypt_body(cipher, &packet.body) {
            Ok(plain) => plain,
            Err(e) => {
                if self.warnings.take() {
                    tracing::warn!(
                        context = %self.handler.context(),
                        id = packet.id,
                        "a chunk passed its digest and did not decrypt: {e}",
                    );
                }
                return true;
            }
        };
        let Some((slice, total)) = envelope::chunk_slice(kind, &plain) else {
            if self.warnings.take() {
                tracing::warn!(
                    context = %self.handler.context(),
                    id = packet.id,
                    len = plain.len(),
                    "a chunk's inner header does not fit its frame",
                );
            }
            return true;
        };

        let mut held = self.partial.lock().unwrap_or_else(|e| e.into_inner());
        match kind {
            // A new transfer replaces whatever was in flight. A client that
            // abandoned one and started another is more likely than two at once,
            // and keeping the old bytes would corrupt the new message.
            envelope::Chunk::First => {
                let expected = total.unwrap_or_default();
                if expected as usize > MAX_PARTIAL_BYTES {
                    // Refused rather than opened: a real client never declares
                    // more than it means to send (see MAX_PARTIAL_BYTES), so
                    // this is either a corrupt frame or one daring the server to
                    // allocate on its say-so. Its MORE/LAST frames then hit the
                    // "no transfer open" arm below and are dropped the same way.
                    if self.warnings.take() {
                        tracing::warn!(
                            context = %self.handler.context(),
                            expected,
                            max = MAX_PARTIAL_BYTES,
                            "a chunked transfer declared more than this server reassembles; refused",
                        );
                    }
                    *held = None;
                    return true;
                }
                let read = |at: usize| {
                    u32::from_be_bytes([plain[at], plain[at + 1], plain[at + 2], plain[at + 3]])
                };
                *held = Some(Partial {
                    expected,
                    uncompressed: read(8),
                    flag: plain[12],
                    bytes: slice.to_vec(),
                });
                return true;
            }
            _ => {
                let Some(partial) = held.as_mut() else {
                    // A continuation with no start. Said out loud: it means a
                    // frame was dropped, which nothing else here would reveal.
                    if self.warnings.take() {
                        tracing::warn!(
                            context = %self.handler.context(),
                            id = packet.id,
                            "a chunk arrived with no transfer open",
                        );
                    }
                    return true;
                };
                partial.bytes.extend_from_slice(slice);
                // A MORE frame is not bound to `expected`, the way a FIRST
                // frame's declared total is checked above - it is exactly
                // how a client that keeps sending them without ever sending
                // LAST grows this past whatever it originally declared. This
                // is the actual per-connection bound.
                if partial.bytes.len() > MAX_PARTIAL_BYTES {
                    if self.warnings.take() {
                        tracing::warn!(
                            context = %self.handler.context(),
                            len = partial.bytes.len(),
                            max = MAX_PARTIAL_BYTES,
                            "a chunked transfer grew past what this server reassembles; abandoned",
                        );
                    }
                    *held = None;
                    return true;
                }
            }
        }
        if kind != envelope::Chunk::Last {
            return true;
        }

        let Some(partial) = held.take() else {
            return true;
        };
        drop(held);
        if partial.bytes.len() as u32 != partial.expected {
            // Not fatal: the message is parsed anyway, because a short read that
            // still holds a complete command is more useful answered than
            // dropped. Worth saying, because it means a frame went missing.
            if self.warnings.take() {
                tracing::warn!(
                    context = %self.handler.context(),
                    got = partial.bytes.len(),
                    expected = partial.expected,
                    "a split message did not reassemble to its declared length",
                );
            }
        }
        let Some(request) = self.assemble(&partial) else {
            return true;
        };
        // A reply the client cannot match to a request is worse than none: it
        // is dropped, and the request waits out its own timeout anyway.
        if request.command().is_none() {
            if self.warnings.take() {
                tracing::warn!(context = %self.handler.context(), "a split message names no command; not answered");
            }
            return true;
        }
        tracing::info!(
            context = %self.handler.context(),
            command = request.command().unwrap_or("?"),
            bytes = partial.bytes.len(),
            "reassembled a message that arrived in pieces",
        );
        // A routed command goes to the World through `parse`, as an ordinary
        // frame's does: the request is left in the decode cache under this
        // frame's body, so `parse` and `side_effect` read it from there, and
        // `false` sends the runtime on to them. PES 2013 splits
        // `CMD_SET_COMPLG_TEAM` (observed, 7 KB); answered here it never
        // reached the World and the client waited on a blank screen.
        //
        // A command answered here keeps the request in the same cache, so the
        // runtime's `side_effect` for this frame reads the whole message and
        // not the last piece alone. PES 2013 splits `CMD_SET_GAMEPLAN` and
        // `CMD_SET_AVATAR` (observed); their saves were lost, and Master League
        // Online stopped at "An unexpected problem has occurred" when the plan
        // it had just saved was not found.
        *self.decoded.lock().unwrap_or_else(|e| e.into_inner()) = Some(Decoded {
            body: packet.body.to_vec(),
            result: Ok(request.clone()),
        });
        if self.handler.world_command(ConnId(0), &request).is_some() {
            return false;
        }
        let reply = self.answer(&request);
        // On the ordinary envelope when it fits one frame, across the chunk
        // ids when it does not; the client matches on `rqid`.
        for (id, body) in self.frames_for(cipher, &reply) {
            out.push(id, &body);
        }
        for extra in self.handler.follow_up(&request, &reply) {
            for (id, body) in self.frames_for(cipher, &extra) {
                out.push(id, &body);
            }
        }
        true
    }

    /// Take the handler back out.
    ///
    /// For a builder that has to change one field of a handler already bound into
    /// a service. The handler is not behind a lock, because every request goes
    /// through it on the read path, so reconfiguring means rebuilding, and
    /// rebuilding means getting the handler back. The service's own interior
    /// state (`partial`, `decoded`) is per connection and holds no configuration.
    pub fn into_handler(self) -> H {
        self.handler
    }

    /// The same service with outbound signing off. See `pes_proto::Framing`.
    pub fn unsigned(mut self) -> Self {
        self.framing = self.framing.unsigned();
        self
    }

    pub fn context(&self) -> Context {
        self.handler.context()
    }

    pub fn handler(&self) -> &H {
        &self.handler
    }

    pub fn handler_mut(&mut self) -> &mut H {
        &mut self.handler
    }

    /// How this title writes a frame body. See [`BodyFormat`].
    fn body_format(&self) -> BodyFormat {
        BodyFormat::of(self.title)
    }

    /// The frames of one reply. A PES 2018 or PES 2019 reply is first conformed
    /// to the types PES 2018's decoders read, see [`crate::pes2018_reply`];
    /// PES 2019 shares the code generator and is INFERRED to read the same
    /// types for the audited commands, none of its other decoders having been
    /// read yet. PES 2018 alone is also typed from the table derived for every
    /// command and has the fields its decoders do not read removed.
    fn frames_for(&self, cipher: &LoginCipher, reply: &KvMessage) -> Vec<(u16, Vec<u8>)> {
        // Each split frame is encrypted against the same position of the last
        // reply, so a notice rendered once per occupant pays for the blocks
        // that differ (the request number) and not for the whole body.
        let mut memos = self.frame_memos.lock().unwrap_or_else(|e| e.into_inner());
        let mut encrypt = |at: usize, body: &mut Vec<u8>| {
            if at >= FRAME_MEMOS {
                return cipher.encrypt(body).is_ok();
            }
            if memos.len() <= at {
                memos.resize_with(at + 1, Default::default);
            }
            cipher.encrypt_memo(body, &mut memos[at]).is_ok()
        };
        if matches!(
            self.title.chain_title(),
            Title::Pes2014 | Title::Pes2018 | Title::Pes2019
        ) {
            envelope::encode_frames_with(
                self.body_format(),
                cipher,
                &crate::pes2018_reply::conform_for(self.title.chain_title(), reply),
                &mut encrypt,
            )
        } else {
            envelope::encode_frames_with(self.body_format(), cipher, reply, &mut encrypt)
        }
    }

    /// Stamp and encode World-rendered replies for one recipient.
    fn encode_rendered(
        &self,
        correlation: Correlation,
        replies: Vec<KvMessage>,
        out: &mut PacketBuf,
    ) {
        for reply in replies {
            for (id, body) in self.stamped_frames(correlation, reply) {
                out.push(id, &body);
            }
        }
    }

    /// The frames of one World-rendered reply for a recipient with this
    /// correlation.
    fn stamped_frames(&self, correlation: Correlation, reply: KvMessage) -> Vec<(u16, Vec<u8>)> {
        let cipher = self.cipher();
        tracing::debug!(
            command = reply.command().unwrap_or("?"),
            result = reply.text(envelope::RESULT).unwrap_or(""),
            "reply from the World",
        );
        tracing::trace!(?reply, "reply fields");
        // Stamped here rather than by the handler, because which of a
        // connection's outstanding requests this answers is a fact about the
        // recipient and not about the message. The exception is a handler
        // that kept the request's number itself, see [`ANSWERS`].
        let reply = match reply.num(ANSWERS) {
            Some(rqid) => {
                let mut stamped = envelope::without(&reply, ANSWERS);
                stamped.set_num(envelope::RQID, rqid);
                stamped
            }
            None => {
                let mut stamped = reply;
                stamped.set_num(envelope::RQID, correlation);
                stamped
            }
        };
        // Split when it will not fit one frame. A World-routed reply goes
        // out here rather than through `handle_directly`, so a chunking
        // path added only there would never run for the commands that need
        // it most - `CMD_GET_PLAYERINFO` among them.
        self.frames_for(cipher, &reply)
    }

    /// [`Self::encode_rendered`] for a message shared by many recipients: the
    /// frames are built for the first and reused for the rest with the same
    /// correlation. The packet header, counter and digest are added per
    /// recipient by the outbox, so the bytes on each connection are what the
    /// unshared path produces.
    fn encode_shared(
        &self,
        correlation: Correlation,
        message: std::sync::Arc<KvMessage>,
        out: &mut PacketBuf,
    ) {
        let cached = {
            let cache = self.shared_frames.lock().unwrap_or_else(|e| e.into_inner());
            match &cache.message {
                Some(held) if std::sync::Arc::ptr_eq(held, &message) => cache
                    .by_correlation
                    .iter()
                    .find(|(c, _)| *c == correlation)
                    .map(|(_, frames)| frames.clone()),
                _ => None,
            }
        };
        let frames = match cached {
            Some(frames) => frames,
            None => {
                let built = self.stamped_frames(correlation, (*message).clone());
                let frames = std::sync::Arc::new(built);
                let mut cache = self.shared_frames.lock().unwrap_or_else(|e| e.into_inner());
                let same =
                    matches!(&cache.message, Some(held) if std::sync::Arc::ptr_eq(held, &message));
                if !same {
                    cache.message = Some(message);
                    cache.by_correlation.clear();
                }
                if cache.by_correlation.len() < SHARED_FRAME_CORRELATIONS {
                    cache.by_correlation.push((correlation, frames.clone()));
                }
                frames
            }
        };
        for (id, body) in frames.iter() {
            out.push(*id, body);
        }
    }

    fn cipher(&self) -> &'static LoginCipher {
        // The key ships in every copy of the game and is the same for all four
        // titles. Shared, not rebuilt: see `LoginCipher::pes2013_shared`.
        LoginCipher::pes2013_shared()
    }

    /// Decode one frame body, reusing the answer for a body just decoded.
    ///
    /// The lock is not held while decoding, so two callers racing on one
    /// service at worst both decode; neither waits on the other's inflate.
    fn decode(&self, body: &[u8]) -> Result<KvMessage, envelope::BodyError> {
        {
            let last = self.decoded.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(last) = last.as_ref().filter(|last| last.body == body) {
                return last.result.clone();
            }
        }
        let result = envelope::decode_body_for(self.body_format(), self.cipher(), body);
        let keep = match &result {
            Ok(message) => footprint(message) <= MAX_MEMO_BYTES,
            Err(_) => true,
        };
        *self.decoded.lock().unwrap_or_else(|e| e.into_inner()) = keep.then(|| Decoded {
            body: body.to_vec(),
            result: result.clone(),
        });
        result
    }

    /// The reply this service would send for a request.
    ///
    /// Separated from rendering so a test can ask what a request produces
    /// without going through a socket.
    pub fn answer(&self, request: &KvMessage) -> KvMessage {
        self.warn_on_context_mismatch(request);
        let reply = self.answer_unlogged(request);
        tracing::debug!(
            command = request.command().unwrap_or("?"),
            result = reply.text(envelope::RESULT).unwrap_or(""),
            "reply",
        );
        tracing::trace!(?reply, "reply fields");
        reply
    }

    fn answer_unlogged(&self, request: &KvMessage) -> KvMessage {
        match self.handler.answer(request) {
            Some(reply) => reply,
            // Acknowledged, and nothing else. The client is telling us it is
            // leaving; there is nothing to say back but that we heard.
            //
            // Below the handler rather than above it, which is a correction: an
            // earlier version answered `CMD_DISCONNECT` here before the handler
            // saw it. The gate's disconnect carries the server list, because the
            // client asks for it on the way out so it has somewhere to reconnect
            // to, and short-circuiting stripped it.
            None if request.command() == Some(DISCONNECT) => {
                envelope::reply_to(request, ResultCode::NoErr)
            }
            // A command no handler claims and no table lists. The 160-entry
            // catalog came from a PES 2010 decompile, and a 2021 client sends
            // names that predate nothing and postdate it - CMD_GET_PLAYER_DATA
            // is the first found. See `crate::catalog::discovery_mode`.
            None if crate::catalog::discovery_mode() => {
                tracing::warn!(
                    command = request.command().unwrap_or("none"),
                    "discovery mode: acknowledging a command no table lists",
                );
                envelope::reply_to(request, ResultCode::NoErr)
            }
            None => envelope::reply_to(request, ResultCode::Unimplemented),
        }
    }

    /// Say so when the client believes it is somewhere else.
    ///
    /// Not an error and not a refusal: the command is still answered. It is
    /// logged because a client whose `svrtype` disagrees with the port it
    /// connected to has been sent to the wrong place, and that is a
    /// server-list bug that would otherwise show up as a client that quietly
    /// stops.
    fn warn_on_context_mismatch(&self, request: &KvMessage) {
        match context::context_of_detailed(request) {
            Tag::Context(c) if self.handler.serves(c) => {}
            // Two contexts are served by one destination, so a client tagging a
            // request `LOBBY` on the menu service is doing what it is supposed
            // to. See `Context`.
            Tag::Context(Context::Lobby) if self.handler.context() == Context::Menu => {}
            Tag::Context(Context::Menu) if self.handler.context() == Context::Lobby => {}
            Tag::Context(c) if self.warnings.take() => tracing::warn!(
                serving = %self.handler.context(),
                client_believes = %c,
                command = request.command().unwrap_or("?"),
                "context mismatch; the client was sent to the wrong service",
            ),
            Tag::Context(_) => {}
            // Neither of these is worth a line. The pseudo-tag is expected and
            // plenty of commands carry no context at all.
            Tag::NetClient | Tag::Absent => {}
            Tag::Unknown(value) => {
                if self.warnings.take() {
                    tracing::warn!(
                        serving = %self.handler.context(),
                        svrtype = value,
                        "unknown svrtype; the set is supposed to be closed",
                    );
                }
            }
        }
    }
}

impl<H: ContextHandler> TitleProfile for ContextService<H> {
    fn outbox_capacity(&self) -> usize {
        KEY_VALUE_OUTBOX_CAPACITY
    }

    fn framing(&self) -> &Framing {
        &self.framing
    }

    fn variant(&self) -> Title {
        self.title
    }

    fn describe(&self, id: u16) -> &'static str {
        // Every command shares one id, so naming the id says nothing about which
        // command arrived. Saying that is more use than a name that is always
        // the same; `request_key` is what carries the command.
        if id == ENVELOPE_ID {
            "TEXT_COMMAND"
        } else {
            "UNKNOWN"
        }
    }

    fn request_key(&self, packet: &Packet) -> RequestKey {
        match self
            .decode(&packet.body)
            .ok()
            .and_then(|m| m.command().map(str::to_string))
        {
            Some(command) => RequestKey::Named {
                envelope: packet.id,
                command,
            },
            // A frame we could not decrypt or parse. Keyed by id alone, because
            // there is no command name to key it by, and reporting it that way
            // is what tells an operator the difference between an unimplemented
            // command and a frame that is not ours at all.
            None => RequestKey::Id(packet.id),
        }
    }

    /// Whether this service reaches the World.
    ///
    /// False once a handler routes anything there, because a connection whose
    /// commands change shared state has to be serialised behind the task that
    /// owns it. A gate stays stateless and keeps scaling across cores.
    ///
    /// Decided by asking the handler chain rather than by a flag, so adding a
    /// bridge to a context cannot leave this stale.
    fn is_stateless(&self) -> bool {
        !self.handler.routes_to_world()
    }

    fn handle_directly(&self, packet: &Packet, out: &mut PacketBuf) -> bool {
        // A message too large for one frame, arriving in pieces. Answered from
        // here like any other once the last piece lands. See `envelope::Chunk`.
        if let Some(kind) = envelope::Chunk::of(packet.id) {
            return self.absorb_chunk(kind, packet, out);
        }
        if packet.id != ENVELOPE_ID {
            return false;
        }
        let cipher = self.cipher();
        let request = match self.decode(&packet.body) {
            Ok(request) => request,
            Err(e) => {
                // The outer frame already passed its MD5, so the sender holds
                // the right obfuscation key and this is a real client with the
                // inner layout wrong. Dropping it in silence is what makes that
                // undiagnosable from either end, so it is said out loud.
                if self.warnings.take() {
                    tracing::warn!(
                        context = %self.handler.context(),
                        body_len = packet.body.len(),
                        "frame passed its digest and its body did not read: {e}",
                    );
                }
                // The decrypted bytes tell a wrong body key (noise) from a
                // different inner encoding (structure), which is the first
                // question for a title this profile was not written for.
                if tracing::enabled!(tracing::Level::DEBUG) {
                    if let Ok(plain) = envelope::decrypt_body(cipher, &packet.body) {
                        let hex: String =
                            plain.iter().take(256).map(|b| format!("{b:02x}")).collect();
                        tracing::debug!(
                            context = %self.handler.context(),
                            plain = %hex,
                            "undecodable body, decrypted",
                        );
                    }
                }
                return false;
            }
        };
        // A command the handler routes to the World is not answered here. It has
        // to go through `parse`, and answering it as well would send two replies
        // to one request.
        if self.handler.world_command(ConnId(0), &request).is_some() {
            return false;
        }
        let reply = self.answer(&request);
        // The reply goes out on the id it arrived on, or across the chunk ids
        // when it is too long for one frame. There is no reply id to derive in
        // this era; a client matches on `rqid`.
        let frames = self.frames_for(cipher, &reply);
        if frames.is_empty() {
            return false;
        }
        for (id, body) in &frames {
            out.push(*id, body);
        }
        // Then whatever else this command produces. Written after the
        // acknowledgement and in one buffer, so they leave as a single write and
        // arrive in the order the recorded session carries them.
        for extra in self.handler.follow_up(&request, &reply) {
            for (id, body) in self.frames_for(cipher, &extra) {
                out.push(id, &body);
            }
        }
        true
    }

    fn side_effect(&self, conn: ConnId, packet: &Packet) -> Option<Command> {
        if packet.id != ENVELOPE_ID && envelope::Chunk::of(packet.id) != Some(envelope::Chunk::Last)
        {
            return None;
        }
        let request = self.decode(&packet.body).ok()?;
        self.handler.world_side_effect(conn, &request)
    }

    fn forget(&self, conn: ConnId) {
        self.handler.forget(conn);
    }

    fn parse(&self, conn: ConnId, packet: &Packet) -> Parsed {
        if let Ok(request) = self.decode(&packet.body) {
            if let Some(command) = self.handler.world_command(conn, &request) {
                return Parsed::Command(command);
            }
        }
        // `handle_directly` answers everything else this service serves, so
        // anything still reaching here is a frame it could not decode or a packet
        // id that is not the envelope.
        Parsed::Unhandled(self.request_key(packet))
    }

    /// Render for a recipient with nothing outstanding.
    ///
    /// The dispatcher calls [`Self::render_with`]; this is what a caller without
    /// a correlation gets, and it is the unsolicited value.
    fn render(&self, message: &Message, out: &mut PacketBuf) {
        self.render_with(UNCORRELATED, message, out)
    }

    fn render_with(&self, correlation: Correlation, message: &Message, out: &mut PacketBuf) {
        self.encode_rendered(correlation, self.handler.render_world(message), out);
    }

    fn render_for(
        &self,
        conn: ConnId,
        correlation: Correlation,
        message: &Message,
        out: &mut PacketBuf,
    ) {
        match self.handler.render_world_shared(conn, message) {
            SharedRender::Owned(replies) => self.encode_rendered(correlation, replies, out),
            SharedRender::Shared(shared) => self.encode_shared(correlation, shared, out),
        }
    }

    fn renders_per_connection(&self) -> bool {
        self.handler.renders_per_connection()
    }

    fn park(&self, packet: &Packet) -> Option<pes_runtime::parked::Park> {
        let request = match envelope::Chunk::of(packet.id) {
            Some(envelope::Chunk::Last) => self.peek_last(packet)?,
            Some(_) => return None,
            None if packet.id != ENVELOPE_ID => return None,
            None => self.decode(&packet.body).ok()?,
        };
        let command = request.command()?;
        // Every request by name, at debug: the one record of what a client
        // asked for that does not need the capture decrypted.
        tracing::debug!(context = %self.handler.context(), command, "request");
        tracing::trace!(context = %self.handler.context(), ?request, "request fields");
        // The map would refuse it anyway; refused here, it costs no copy of a
        // client-supplied name and no message to the runtime.
        if command.len() > pes_runtime::parked::MAX_COMMAND_LEN {
            return None;
        }
        // **Every** request is remembered, not only a watch. A reply to an
        // ordinary request has to carry that request's number just as much as a
        // watch delivery does; the difference between the two is how long the
        // entry stays useful, not whether it exists. Remembering only watches
        // sent every ordinary reply out with zero.
        Some(pes_runtime::parked::Park {
            command: command.to_string(),
            correlation: request.num(envelope::RQID)?,
        })
    }

    fn correlation(&self, parked: &Parked, message: &Message) -> Correlation {
        self.handler.correlation(parked, message)
    }

    fn unhandled_reply(&self, key: &RequestKey) -> Option<UnhandledReply> {
        // Only a named command can be refused in a way the client understands. A
        // frame we could not decrypt gets nothing, because a reply would have to
        // be encrypted under a key that evidently is not the one it used.
        let command = key.command()?;
        let mut request = KvMessage::new();
        request.set_text(envelope::MSG, command);
        let body = envelope::encode_body_for(
            self.body_format(),
            self.cipher(),
            &envelope::reply_to(&request, ResultCode::Unimplemented),
        )?;
        Some(UnhandledReply {
            packets: vec![(ENVELOPE_ID, body)],
        })
    }
}

#[cfg(test)]
mod chunk_cap_tests {
    use super::*;

    /// A handler that claims and answers nothing; only `absorb_chunk`'s own
    /// bookkeeping is under test here, not any command.
    #[derive(Debug, Clone, Default)]
    struct Noop;

    impl ContextHandler for Noop {
        fn context(&self) -> Context {
            Context::Menu
        }
        fn commands(&self) -> &'static [&'static str] {
            &[]
        }
        fn answer(&self, _request: &KvMessage) -> Option<KvMessage> {
            None
        }
    }

    fn chunk_packet(kind: envelope::Chunk, total: u32, slice: &[u8]) -> Packet {
        let mut plain = Vec::new();
        if kind == envelope::Chunk::First {
            plain.extend_from_slice(&total.to_be_bytes());
            plain.extend_from_slice(&(slice.len() as u32).to_be_bytes());
            plain.extend_from_slice(&total.to_be_bytes());
            plain.push(0);
        } else {
            plain.extend_from_slice(&(slice.len() as u32).to_be_bytes());
        }
        plain.extend_from_slice(slice);
        while plain.len() % 8 != 0 {
            plain.push(0);
        }
        let cipher = LoginCipher::pes2013().expect("the shipped key is valid");
        cipher
            .encrypt(&mut plain)
            .expect("a multiple-of-eight plaintext always encrypts");
        Packet::new(0, 0, plain)
    }

    /// The lobby list PES 2013 pushes on every arrival grows with the lobby, so
    /// a key-value title must not run on the default 64 KiB per-turn cap that
    /// dropped half of a 200-player lobby.
    #[test]
    fn a_key_value_title_gets_a_larger_outbox_than_the_default() {
        let svc = ContextService::bind(Title::Pes2013, Noop);
        assert!(svc.outbox_capacity() >= 1024 * 1024);
        assert!(svc.outbox_capacity() > pes_runtime::outbox::DEFAULT_CAPACITY);
    }

    /// A connection that keeps sending MORE frames and never sends LAST must
    /// not be able to grow `Partial::bytes` without bound just by staying
    /// connected and sending more of them. White-box, because a black-box
    /// check through the wire cannot tell "abandoned" apart from "never
    /// finished" - neither ever answers anything, capped or not.
    #[test]
    fn a_transfer_is_abandoned_once_it_passes_the_cap() {
        let svc = ContextService::bind(Title::Pes2013, Noop);
        let mut out = PacketBuf::new();
        let chunk = vec![b'x'; 1000];

        // Declares a total safely under the cap, so this opens legitimately; a
        // real client that keeps sending MORE frames past what it declared is
        // exactly what this test grows past the cap below.
        let declared_total = (MAX_PARTIAL_BYTES / 2) as u32;
        assert!(svc.absorb_chunk(
            envelope::Chunk::First,
            &chunk_packet(envelope::Chunk::First, declared_total, &chunk),
            &mut out,
        ));
        assert!(
            svc.partial.lock().unwrap().is_some(),
            "the transfer is open"
        );

        // Comfortably more than enough MORE frames to cross MAX_PARTIAL_BYTES
        // if nothing stopped it.
        for _ in 0..(MAX_PARTIAL_BYTES / chunk.len() + 10) {
            svc.absorb_chunk(
                envelope::Chunk::More,
                &chunk_packet(envelope::Chunk::More, 0, &chunk),
                &mut out,
            );
            let held = svc.partial.lock().unwrap();
            if held.is_none() {
                return; // Abandoned before or at the cap, as required.
            }
            assert!(
                held.as_ref().unwrap().bytes.len() <= MAX_PARTIAL_BYTES + chunk.len(),
                "grew past the cap by more than one frame before being abandoned",
            );
        }
        panic!("the transfer was never abandoned despite exceeding MAX_PARTIAL_BYTES");
    }

    /// A FIRST frame's declared total is what the real client allocates from
    /// (see `envelope::chunk_slice`'s doc), so a transfer that declares far
    /// more than anything this era legitimately sends must never even open -
    /// refusing only once the bytes arrive is too late for a client that
    /// declares a huge total and then actually sends it.
    #[test]
    fn a_transfer_declaring_an_implausible_total_never_opens() {
        let svc = ContextService::bind(Title::Pes2013, Noop);
        let mut out = PacketBuf::new();
        assert!(svc.absorb_chunk(
            envelope::Chunk::First,
            &chunk_packet(
                envelope::Chunk::First,
                (MAX_PARTIAL_BYTES + 1) as u32,
                b"start"
            ),
            &mut out,
        ));
        assert!(svc.partial.lock().unwrap().is_none(), "refused, not opened");
    }

    /// A FIRST frame whose header also carries the inflated size and flag,
    /// which [`chunk_packet`] fixes at the total and zero.
    fn first_packet(slice: &[u8], uncompressed: u32, flag: u8) -> Packet {
        let mut plain = Vec::new();
        plain.extend_from_slice(&(slice.len() as u32).to_be_bytes());
        plain.extend_from_slice(&(slice.len() as u32).to_be_bytes());
        plain.extend_from_slice(&uncompressed.to_be_bytes());
        plain.push(flag);
        plain.extend_from_slice(slice);
        while plain.len() % 8 != 0 {
            plain.push(0);
        }
        let cipher = LoginCipher::pes2013().expect("the shipped key is valid");
        cipher
            .encrypt(&mut plain)
            .expect("a multiple-of-eight plaintext always encrypts");
        Packet::new(0, 0, plain)
    }

    /// A few kilobytes of zlib that inflate to eight MiB, well past
    /// `pes_proto::kv2021::MAX_INFLATED`.
    fn deflate_bomb() -> Vec<u8> {
        let mut message = KvMessage::new();
        message
            .set_text("msgid", "CMD_SEND_GAME_SEQUENCE_DATA")
            .set_text("data", &"A".repeat(8 << 20));
        let body = pes_proto::kv2021::encode_body(&message);
        assert_eq!(body[8], pes_proto::kv2021::FLAG_DEFLATE);
        let stored = u32::from_be_bytes([body[0], body[1], body[2], body[3]]) as usize;
        body[9..9 + stored].to_vec()
    }

    /// The size a split message says it inflates to comes from the client, so
    /// it passes through the same limits as a single frame's and is refused
    /// with nothing answered, whether it lies high or lies low.
    #[test]
    fn a_split_message_that_inflates_too_far_is_refused() {
        let bomb = deflate_bomb();
        assert!(bomb.len() < MAX_PARTIAL_BYTES);
        for declared in [u32::MAX, 64] {
            let svc = ContextService::bind(Title::Pes2021, Noop);
            let mut out = PacketBuf::new();
            assert!(svc.absorb_chunk(
                envelope::Chunk::First,
                &first_packet(&bomb, declared, 1),
                &mut out
            ));
            assert!(svc.absorb_chunk(
                envelope::Chunk::Last,
                &chunk_packet(envelope::Chunk::Last, 0, &[]),
                &mut out,
            ));
            assert!(
                out.is_empty(),
                "nothing answered for a declared size of {declared}"
            );
            assert!(svc.partial.lock().unwrap().is_none());
        }
    }

    fn envelope_packet(message: &KvMessage) -> Packet {
        let cipher = LoginCipher::pes2013().expect("the shipped key is valid");
        let body = envelope::encode_body_for(envelope::BodyFormat::MessagePack, &cipher, message)
            .expect("an ordinary message encodes");
        Packet::new(ENVELOPE_ID, 0, body)
    }

    /// Every question about one packet sees the same message, and the memo
    /// holds that packet once asked.
    #[test]
    fn one_packet_is_decoded_once_and_answered_the_same_each_time() {
        let svc = ContextService::bind(Title::Pes2021, Noop);
        let mut message = KvMessage::new();
        message.set_text(envelope::MSG, "CMD_X").set_num("rqid", 7);
        let packet = envelope_packet(&message);
        let first = svc.decode(&packet.body).expect("decodes");
        assert_eq!(first.command(), Some("CMD_X"));
        assert!(svc
            .decoded
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|d| d.body == packet.body));
        assert_eq!(svc.decode(&packet.body).expect("decodes"), first);

        // A different body replaces it, and is not answered from the old one.
        message.set_text(envelope::MSG, "CMD_Y");
        let other = envelope_packet(&message);
        assert_eq!(
            svc.decode(&other.body).expect("decodes").command(),
            Some("CMD_Y")
        );
        assert!(svc
            .decoded
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|d| d.body == other.body));
    }

    /// A few kilobytes that inflate to far more than [`MAX_MEMO_BYTES`] are
    /// decoded, and not kept past the packet, so an idle connection holds
    /// nothing of the size a hostile frame can decode to.
    #[test]
    fn a_message_above_the_memo_limit_is_not_kept() {
        let svc = ContextService::bind(Title::Pes2021, Noop);
        let mut message = KvMessage::new();
        message
            .set_text(envelope::MSG, "CMD_X")
            .set_text("data", &"A".repeat(MAX_MEMO_BYTES * 4));
        let packet = envelope_packet(&message);
        assert!(
            packet.body.len() < pes_proto::codec::DEFAULT_MAX_BODY,
            "fits one frame"
        );
        assert_eq!(
            svc.decode(&packet.body).expect("decodes").command(),
            Some("CMD_X")
        );
        assert!(svc.decoded.lock().unwrap().is_none());
    }

    /// Many empty records are charged for their count, not their text, so a
    /// small-looking message of a great many records is not kept either.
    #[test]
    fn a_message_of_many_empty_records_counts_against_the_memo_limit() {
        let mut message = KvMessage::new();
        message.set_list("l", vec![KvMessage::new(); MAX_MEMO_BYTES / 16]);
        assert!(footprint(&message) > MAX_MEMO_BYTES);
    }

    /// A body that fails to decode is remembered as failing, so the questions
    /// after the first do not decrypt it again, and still see the failure.
    #[test]
    fn a_body_that_does_not_decode_fails_the_same_way_each_time() {
        let svc = ContextService::bind(Title::Pes2021, Noop);
        let body = vec![0u8; 7];
        let first = svc.decode(&body).expect_err("not block-aligned");
        assert_eq!(svc.decode(&body).expect_err("still not"), first);
    }

    #[test]
    fn a_command_name_too_long_to_park_is_not_offered_for_parking() {
        let svc = ContextService::bind(Title::Pes2021, Noop);
        let mut message = KvMessage::new();
        message.set_num("rqid", 3);
        message.set_text(envelope::MSG, &"CMD_".repeat(1000));
        assert_eq!(svc.park(&envelope_packet(&message)), None);
        message.set_text(envelope::MSG, "CMD_WATCH_X");
        assert!(svc.park(&envelope_packet(&message)).is_some());
    }

    /// A connection sending frames that pass the digest and do not decode
    /// spends its warning budget on them, so past the first few it is not
    /// warned about. That the budget allows only a few is `WarnBudget`'s own
    /// test; this is that the path draws on it.
    #[test]
    fn frames_that_do_not_decode_spend_the_warning_budget() {
        let svc = ContextService::bind(Title::Pes2021, Noop);
        for i in 0..1_000u32 {
            // Not block-aligned, and different each time so no frame is
            // answered from the last one's decode.
            let body = [&i.to_be_bytes()[..], &[0; 3]].concat();
            assert!(!svc.handle_directly(&Packet::new(ENVELOPE_ID, 0, body), &mut PacketBuf::new()));
        }
        assert!(!svc.warnings.take(), "the budget is spent");
        assert!(
            ContextService::bind(Title::Pes2021, Noop).warnings.take(),
            "and is per service"
        );
    }

    /// Continuations with no transfer open draw on the same budget.
    #[test]
    fn stray_chunks_spend_the_warning_budget() {
        let svc = ContextService::bind(Title::Pes2013, Noop);
        for _ in 0..1_000 {
            let packet = chunk_packet(envelope::Chunk::More, 0, b"x");
            assert!(svc.absorb_chunk(envelope::Chunk::More, &packet, &mut PacketBuf::new()));
        }
        assert!(!svc.warnings.take(), "the budget is spent");
    }
}
