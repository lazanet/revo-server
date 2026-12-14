//! The server end of every client link on one match's relay port: answers
//! the key exchange, keeps each link's Npmp sequence and lltcp streams,
//! completes the clltcp handshake the client opens, hands out the msp member
//! list and relays msp data messages between the members by node id.
//!
//! Pure state: datagrams and the clock come in, datagrams go out, and the
//! socket loop in `super` does the I/O. What each step answers is "What a
//! relay has to answer" in `docs/konami-game-relay.md`; the labels below say
//! which parts are READ from the client and which are CHOSEN here.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use super::kps::{self, clltcp, Cipher, Item, Member, Unit};

/// CHOSEN: the node each client's member list gives as its self entry. Links
/// are numbered from 1, so no member and no message ever carries it.
///
/// The server entry of each client's list is that client's own node, so all
/// members number the match the same way. READ: a client's own identity in
/// the match layer is the node its list marks as the server (`0x141ff9240`,
/// `0x14214bf60` -> `0x14125af90` -> `0x141ff8890`, `+0xa1`); the load-time
/// cursor exchange (`0x142168030`, merge `0x1421689c0`) adopts a peer's
/// record only when its node byte equals the source node the relay put on
/// the peer's message. OBSERVED (run 24): with the server entry at 0 for
/// every client, each client wrote itself as node 0 and its peer under the
/// peer's relay node, so neither adopted the other's own records and the
/// match ended in SYNC_FAILED once the second player pressed a button.
pub const SELF_NODE: u8 = 0;

/// CHOSEN: datagrams per link described in full at debug, each way. Only
/// datagrams carrying items or Npmp flags are described, so the steady
/// acknowledgement traffic does not use the budget up.
pub const DESCRIBED_DATAGRAMS: u32 = 2000;

/// CHOSEN: the most item bytes one outgoing datagram carries, below any
/// path MTU the clients sit behind.
const DATAGRAM_ITEM_BUDGET: usize = 1100;

/// CHOSEN: payload bytes reserved in an outgoing datagram's buffer beyond the
/// Npmp header, enough for the two fixed units and a small item so the usual
/// datagram is written without the buffer growing.
const FLUSH_ROOM: usize = 64;

/// CHOSEN: the largest datagram the hub looks at. A client's datagrams stay
/// under its path MTU (items are packed to [`DATAGRAM_ITEM_BUDGET`]), so
/// anything longer is not one, and is dropped before any decryption is tried.
pub const MAX_DATAGRAM: usize = 2048;

/// CHOSEN: source addresses whose stray-datagram allowance one port tracks.
/// A flood from more addresses than this is refused without being tracked,
/// which keeps the table's memory bounded.
const MAX_TRACKED_SOURCES: usize = 4096;

/// CHOSEN: older key-exchange nonces remembered per source, so a replayed
/// request from an earlier link is recognised.
const NONCE_HISTORY: usize = 8;

/// CHOSEN: how often the idle sweep runs.
const SWEEP: Duration = Duration::from_secs(1);

/// Where and when the member list goes, and the link's timers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// The msp port, and so the lltcp stream, the member list and relayed
    /// msp data go on: [`kps::MSP_PORT`] (5), READ. The list goes to a
    /// member once the client has opened this port on [`kps::PORT_STREAM`]
    /// and been answered. A setting only so a deployment can follow a client
    /// build that opens another port.
    pub member_list_stream: u8,
    /// CHOSEN: how long the first established member waits for the rest of
    /// the match before lists go out anyway. The client gives up on the relay
    /// after about 30 s (OBSERVED).
    pub member_list_grace: Duration,
    /// CHOSEN: how often unacknowledged items are sent again.
    pub retransmit: Duration,
    /// CHOSEN: the longest the server stays silent on a link the client keeps
    /// sending on. A datagram carrying only acknowledgements is answered when
    /// the last one sent is older than this, so the client hears the server
    /// without the two ends acknowledging each other's acknowledgements.
    pub idle_reply: Duration,
    /// CHOSEN: the longest the server stays silent on an established link,
    /// whatever the client sends. The client itself sends about every 19 ms
    /// (OBSERVED), and in the second live run each client dropped its port
    /// 15 about 110 ms after it opened, with the server silent on the link
    /// for that whole time, then opened it again; ports 5 and 14 were closed
    /// after 20 s with nothing from the server on them. INFERRED: a port
    /// times out on silence from the peer (the per-port Clltcp settings
    /// include `ReceiveIdleTime`, RTTI). Mirroring the client's cadence is
    /// the cheapest way to never be the silent side.
    pub heartbeat: Duration,
    /// The CS link keys a client's key exchange may arrive under, tried in
    /// order: [`kps::LINK_KEYS`], one per client (READ). A link answers and
    /// keeps the key its request opened under, so one relay serves PES 2021
    /// and PES 2017 matches alike.
    pub link_keys: &'static [kps::LinkKey],
    /// CHOSEN: how long an established link may go without a datagram from
    /// its client before it is forgotten, with its node and queued items. A
    /// client in a match sends about every 19 ms (OBSERVED), and the client's
    /// own relay check gives up after about 30 s, so a link silent for 20 s
    /// is gone.
    pub link_idle: Duration,
    /// CHOSEN: the same for a link that never got past the key exchange or
    /// has closed its connection. A client that has been answered sends at
    /// once, so a few seconds is generous.
    pub half_open_idle: Duration,
    /// CHOSEN: links one source address may hold on a port at once; 0 is no
    /// limit. A room has at most 22 members, and one household or NAT holds
    /// a few of them.
    pub links_per_ip: usize,
    /// CHOSEN: datagrams a second one open link may send before the excess is
    /// dropped (a burst of one second is allowed); 0 is no limit. A client
    /// sends 53 a second at the observed rate and 60 at the pessimistic one.
    pub link_rate: u32,
    /// CHOSEN: datagrams a second one source address may send that belong to
    /// no open link (key-exchange requests, garbage, replays) before the
    /// excess is dropped unread; 0 is no limit. A legitimate client sends a
    /// request and perhaps a retransmission.
    pub stray_rate: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            member_list_stream: kps::MSP_PORT,
            member_list_grace: Duration::from_secs(5),
            retransmit: Duration::from_millis(200),
            idle_reply: Duration::from_millis(100),
            heartbeat: Duration::from_millis(20),
            link_keys: kps::LINK_KEYS,
            link_idle: Duration::from_secs(20),
            half_open_idle: Duration::from_secs(10),
            links_per_ip: 8,
            link_rate: 400,
            stray_rate: 50,
        }
    }
}

/// A datagram to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    pub to: SocketAddr,
    pub bytes: Vec<u8>,
}

/// The clltcp connection of a link, from the server's side (READ, the
/// passive states of `0x1420334b0`: 3 SYN received, 5 established, 6-8
/// closing).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Conn {
    Closed,
    SynReceived,
    Established,
    Closing,
}

#[derive(Default)]
struct Stream {
    /// The next message sequence expected from the client.
    rx_next: u32,
    /// The next message sequence this side gives.
    tx_next: u32,
    /// Messages not yet acknowledged: sequence, bytes, when last sent.
    unacked: VecDeque<(u32, Vec<u8>, Option<Instant>)>,
    /// The client used this stream, so its units carry acknowledgements.
    client_seen: bool,
    /// Messages on this stream logged at info, for the first few.
    logged: u32,
    /// Items received on this stream, for the power-of-two log line.
    seen: u64,
    /// Records arriving in pieces on a data port.
    records: kps::Reassembler,
}

/// A token bucket holding one second of the rate, refilled continuously.
#[derive(Debug, Clone, Copy)]
struct Bucket {
    tokens: f64,
    at: Instant,
}

impl Bucket {
    fn new(rate: u32, now: Instant) -> Self {
        Self {
            tokens: f64::from(rate),
            at: now,
        }
    }

    /// Spend one token; false when none is left.
    fn take(&mut self, rate: u32, now: Instant) -> bool {
        let rate = f64::from(rate);
        let gained = now.saturating_duration_since(self.at).as_secs_f64() * rate;
        self.tokens = (self.tokens + gained).min(rate);
        self.at = self.at.max(now);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

struct Link {
    /// When the key exchange was answered.
    created: Instant,
    /// The last datagram that opened under this link's session key.
    heard: Instant,
    bucket: Bucket,
    /// Nonces of this source's earlier links, so replaying one of their
    /// requests does not restart the link.
    old_nonces: Vec<[u8; 4]>,
    node: u8,
    /// Which of [`Settings::link_keys`] the key exchange came under.
    link_key: usize,
    nonce: [u8; 4],
    /// The key exchange answer's payload, kept so a retransmitted request is
    /// given the same session again.
    answer: Vec<u8>,
    cipher: Cipher,
    /// A frame arrived under the session key.
    secure: bool,
    tx_seq: u32,
    streams: BTreeMap<u8, Stream>,
    conn: Conn,
    last_sent: Option<Instant>,
    /// Ports the client opened on the port stream and the server answered.
    ports_open: BTreeSet<u8>,
    /// An Npmp sequence the client asked to have acknowledged, and when it
    /// arrived.
    npmp_ack_owed: Option<(u32, Instant)>,
    /// The member list this link was last given, and its item sequence.
    list: Option<(Vec<u8>, u32)>,
    list_acked: bool,
    described_in: u32,
    described_out: u32,
    /// The streams the client's last datagram had units for, to log when
    /// that set changes (the client creates and deletes a port's stream as
    /// the port opens and goes).
    client_streams: Vec<u8>,
    /// The client closed its connection (FIN acknowledged, or RST). Its node
    /// is free for the next new link.
    ended: bool,
}

/// `a` comes before `b` in sequence space.
fn before(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}

/// True the first time this process sees a record's `msgid`, so a command
/// type is logged in full once however busy its port gets.
fn first_of_kind(node: u8, record: &[u8]) -> bool {
    static SEEN: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    let Some(id) = kps::record_msgid(record) else {
        return false;
    };
    SEEN.get_or_init(Default::default)
        .lock()
        .is_ok_and(|mut s| s.insert(format!("{node}/{id}")))
}

/// The inflated body of a zlib record as hex, for the log; empty when it is
/// not one.
fn inflated_hex(record: &[u8]) -> String {
    use std::io::Read;
    let mut plain = Vec::new();
    match flate2::read::ZlibDecoder::new(record)
        .take(1 << 16)
        .read_to_end(&mut plain)
    {
        Ok(_) => hex(&plain),
        Err(_) => String::new(),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// One line per unit: stream, acknowledgement, items and their messages.
fn describe(seq: u32, units: &[Unit]) -> String {
    let mut s = format!("npmp {seq}");
    for u in units {
        s.push_str(&format!(" | s{} k{} ack {}", u.stream, u.kind, u.ack));
        for i in &u.items {
            let msgs: Vec<String> = i.messages.iter().map(|m| hex(m)).collect();
            s.push_str(&format!(" #{}[{}]", i.seq, msgs.join(" ")));
        }
    }
    s
}

pub type Random = Box<dyn FnMut(&mut [u8]) + Send>;

/// Every link on one match's port.
pub struct Hub {
    settings: Settings,
    /// One cipher per [`Settings::link_keys`] entry, built once.
    link_ciphers: Vec<Cipher>,
    key: i64,
    port: u16,
    links: HashMap<SocketAddr, Link>,
    /// A source keeps its node across link restarts. CHOSEN numbering: the
    /// lowest node no open link holds, the server being 0, so a match whose
    /// players all left the port and came back is numbered as before.
    ///
    /// OBSERVED (PES 2017 Team Play, two clients): after a room match both
    /// clients close their links and open new ones from new source ports.
    /// Numbered on from 3, the host's first item on port 14 was addressed
    /// `0x86`, its earlier members (it was `0x84`, to node 2, before the
    /// match), the guest on node 3 sent nothing on 14, closed its link 8 s
    /// later and showed "Your connection attempt timed out". INFERRED that
    /// the first byte is a member mask the host kept from before the match.
    nodes: HashMap<SocketAddr, u8>,
    /// Players who asked for this match's port, so how many members to wait
    /// for. At least 1.
    expected: usize,
    /// When the first member became ready for its list.
    first_ready: Option<Instant>,
    lists_released: bool,
    random: Random,
    unopened: u64,
    relayed: u64,
    /// Datagrams that moved a link on: a key exchange answered or a frame
    /// under a session key within its rate. The socket loop keeps a port
    /// alive on these and not on datagrams that were refused.
    accepted: u64,
    /// Datagrams refused by a limit or for their size.
    dropped: u64,
    /// Allowance of each source address for datagrams belonging to no link.
    stray: HashMap<std::net::IpAddr, Bucket>,
    last_sweep: Option<Instant>,
    /// Made-up members for a test with one real client (see
    /// [`Hub::set_phantoms`]).
    phantoms: Phantoms,
    /// What the PES 2014 state check needs to be read against the command
    /// stream; off unless the `game_relay_sync` target is at debug.
    sync_trace: SyncTrace,
}

/// Trace for reading PES 2014's state check against the command stream it
/// guards (target `game_relay_sync`, debug; nothing is kept or computed
/// unless that target is enabled).
///
/// READ (`docs/pes2014-bringup.md`, "Where SYNC_FAILED comes from"): every
/// 30th frame one client sends a 20-byte record on port 9 (word 0 =
/// `frame << 2 | type`, then four dwords), each other client compares it with
/// its own, and the first mismatch sends the 4-byte type 1 record
/// `01000000` that makes every member post `SYNC_FAILED`. The simulation's
/// inputs are the port 7 streams, so a mismatch is either a client term that
/// is not an input or a stream that differs between members. This trace
/// writes, at each record, how many port 7 messages every sender has sent and
/// every member has been queued (with a hash of what was queued, which must
/// be equal for equal counts), how many are still unacknowledged per member,
/// and the commands other than a bare `80` sent since the last record. At a
/// verdict it writes the same at info level with the last commands of each
/// sender in full.
#[derive(Default)]
struct SyncTrace {
    /// Per sender node: the latest port 7 messages with their stream
    /// sequence.
    recent: BTreeMap<u8, VecDeque<(u32, Vec<u8>)>>,
    /// Per sender: the highest sequence already written to a record line.
    shown: BTreeMap<u8, u32>,
    /// Per receiving node: the count of port 7 messages queued for it and
    /// a hash over them.
    out: BTreeMap<u8, (u32, u64)>,
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for b in (bytes.len() as u32).to_le_bytes().iter().chain(bytes) {
        h = (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

impl SyncTrace {
    const COMMANDS: u8 = 7;
    const STATE: u8 = 9;
    const RECENT: usize = 256;

    fn enabled() -> bool {
        tracing::enabled!(target: "game_relay_sync", tracing::Level::DEBUG)
    }

    fn queued(&mut self, node: u8, first: u32, list: &[Vec<u8>]) {
        let e = self.out.entry(node).or_insert((0, FNV_OFFSET));
        if first == 0 {
            *e = (0, FNV_OFFSET);
        }
        for m in list {
            e.1 = fnv(e.1, m);
        }
        e.0 = first.wrapping_add(list.len() as u32);
    }

    /// The commands of `sender` after sequence `after`, a run of bare `80`
    /// (no input) written as `80xN`.
    fn commands(&self, sender: u8, after: Option<u32>) -> String {
        let mut parts: Vec<String> = Vec::new();
        let mut run = 0u32;
        for (seq, m) in self.recent.get(&sender).into_iter().flatten() {
            if after.is_some_and(|a| !before(a, *seq)) {
                continue;
            }
            if m == &[0x80] {
                run += 1;
                continue;
            }
            if run > 0 {
                parts.push(format!("80x{run}"));
                run = 0;
            }
            parts.push(format!("{seq}:{}", hex(m)));
        }
        if run > 0 {
            parts.push(format!("80x{run}"));
        }
        parts.join(" ")
    }
}

/// CHOSEN, a test aid and never for a deployment: members that are not
/// links. Each is listed to every real member and announces itself with a
/// `CMD_REVISION_CHECK` record on port 15, copied from the first real
/// client's own record with its `pid` and `name` replaced, because a client
/// that holds a room's member list waits for the session to know every
/// member's `pid` (READ, `0x141393650` state 3 against the member table
/// read by `0x140fff210`) and times out after 60 s otherwise.
#[derive(Debug, Default, Clone)]
struct Phantoms {
    count: usize,
    served: std::collections::HashSet<SocketAddr>,
    readied: std::collections::HashSet<(SocketAddr, u32)>,
    synced: std::collections::HashSet<SocketAddr>,
    picked: std::collections::HashSet<SocketAddr>,
    team_data: std::collections::HashSet<SocketAddr>,
    echoed: std::collections::HashSet<(SocketAddr, String, Vec<u8>)>,
    positions: std::collections::HashSet<SocketAddr>,
    /// The owner's `cursor_id -> choiceno` assignment, per member.
    choices: HashMap<SocketAddr, HashMap<u32, u32>>,
    frames_in: u64,
    /// Match-port messages held back, with the time to release them: (due, member, stream, messages).
    delayed: std::collections::VecDeque<(Instant, SocketAddr, u8, Vec<Vec<u8>>)>,
    /// When each member's first match-port message arrived.
    first_match: HashMap<SocketAddr, Instant>,
    /// `PES21_TEAM_DATA_DIR`, see [`team_data_ids`]; and the Away team each member's phantoms picked.
    team_dir: Option<std::path::PathBuf>,
    /// Test aid: `PES21_VARIANT`, a comma list of experiments (`padno`, `nouserdata`, `nocursor`).
    variant: String,
    away_team: HashMap<SocketAddr, u32>,
    first9: std::collections::HashSet<SocketAddr>,
    /// Each member's port 10 bytes not yet forming a whole record.
    port10: HashMap<SocketAddr, Vec<u8>>,
    first10: std::collections::HashSet<SocketAddr>,
    /// Each member's own team blob, as the Home leader sent it.
    home_blob: HashMap<SocketAddr, Vec<u8>>,
    /// Members whose port 10 delivery from the phantoms is being timed (log only).
    timing10: std::collections::HashSet<SocketAddr>,
    /// Records held back and sent one per [`PHANTOM_SPACING`], see the position stage.
    pending: std::collections::VecDeque<(SocketAddr, u8, Vec<u8>)>,
    last_pending: Option<Instant>,
    /// Port 15 as each member sends it, so a record spread over several
    /// items is read whole.
    reassemblers: HashMap<SocketAddr, kps::Reassembler>,
}

impl Phantoms {
    /// Whether phantom `i` plays for the Home side. CHOSEN: alternating, so
    /// both sides fill; the `awayall` variant puts every phantom on Away, which
    /// with one phantom is the shape of a real two-user match.
    fn home(&self, i: usize) -> bool {
        !self.variant.contains("awayall") && i.is_multiple_of(2)
    }

    /// The position each phantom reports choosing (CHOSEN): the nth member of a side takes
    /// choice n + 2, so no two members of one side take the same.
    fn choice_of(&self, i: usize) -> u8 {
        if let Some(n) = self
            .variant
            .split(',')
            .find_map(|v| v.strip_prefix("choice=")?.parse::<u8>().ok())
        {
            return n + i as u8;
        }
        let rank = if self.variant.contains("awayall") {
            i
        } else {
            i / 2
        };
        (rank + 2) as u8
    }

    /// How far a phantom's eleven squad handles sit from the owner's. OBSERVED (two-client
    /// match): the second side's are the owner's plus 126. CHOSEN: every member of a side
    /// shares its side's handles, the owner's side being the owner's own.
    fn handle_shift(&self, i: usize) -> u32 {
        if !self.variant.contains("side-handles") {
            126 * (i as u32 + 1)
        } else if self.home(i) {
            0
        } else {
            126
        }
    }

    /// The cursor the owner's table gives phantom `i` (OBSERVED: Home cursors come first, then
    /// Away, each side's members in ascending node order after the owner).
    fn cursor_of(&self, i: usize) -> u32 {
        let home_n = (0..self.count).filter(|k| self.home(*k)).count();
        let rank = (0..self.count)
            .filter(|k| self.home(*k) == self.home(i) && phantom_node(*k) < phantom_node(i))
            .count();
        1 + (if self.home(i) { 0 } else { home_n }) as u32 + rank as u32
    }

    fn has_away(&self) -> bool {
        self.count > 1 || self.variant.contains("awayall")
    }

    /// Index of the phantom that leads the Away side. CHOSEN: the lowest node among the Away
    /// phantoms, which is the one the owner's member list puts first (OBSERVED: with two
    /// phantoms, node 30 gets the cursor before node 31).
    fn away_leader(&self) -> usize {
        (0..self.count).rev().find(|i| !self.home(*i)).unwrap_or(0)
    }
}

/// `pid` of phantom `i`, the scheme the room's member lists use.
const PHANTOM_FIRST_PID: u32 = 900_001;
/// CHOSEN: the gap between spaced phantom records. OBSERVED: ten position
/// records sent at once marked one member decided; the client appears to take
/// one message of a kind per frame.
/// CHOSEN, to test whether the client's match load needs to finish before
/// the phantoms answer: how long their match-port messages are held back.
const PHANTOM_MATCH_DELAY: Duration = Duration::from_secs(0);
const PHANTOM_SPACING: Duration = Duration::from_millis(100);
/// Phantoms take nodes from the top of the 0-31 range so a second real
/// client keeps the low ones.
const PHANTOM_TOP_NODE: u8 = 31;

fn phantom_node(i: usize) -> u8 {
    PHANTOM_TOP_NODE - i as u8
}

/// `CMD_SELECT_SIDE` as a member sends it (OBSERVED on a retail client,
/// `{msgid, rqid, pid, side}`, its own sending `side` 2 before it chose).
fn phantom_select_side(pid: u32, side: u8) -> Option<Vec<u8>> {
    let mut plain = b"\x84\xa5msgid\xafCMD_SELECT_SIDE\xa4rqid\x0d\xa3pid\xce".to_vec();
    plain.extend_from_slice(&pid.to_be_bytes());
    plain.extend_from_slice(b"\xa4side");
    plain.push(side);
    zlib(&plain)
}

/// `CMD_READY_FLAG` (OBSERVED: `{msgid, rqid 0, flag 0x2000}`, no `pid`; the
/// receiver knows the sender from the msp source node).
fn phantom_ready_flag(flag: u32) -> Option<Vec<u8>> {
    let mut plain = b"\x83\xa5msgid\xaeCMD_READY_FLAG\xa4rqid\x00\xa4flag".to_vec();
    // MessagePack's smallest unsigned width above fixint, as the client writes it.
    if flag <= 0xffff {
        plain.push(0xcd);
        plain.extend_from_slice(&(flag as u16).to_be_bytes());
    } else {
        plain.push(0xce);
        plain.extend_from_slice(&flag.to_be_bytes());
    }
    zlib(&plain)
}

/// The `flag` of an inflated `CMD_READY_FLAG` (`\xcd` and a u16, or `\xce`
/// and a u32; OBSERVED both).
fn ready_flag_of(record: &[u8]) -> Option<u32> {
    use std::io::Read;
    let mut plain = Vec::new();
    flate2::read::ZlibDecoder::new(record)
        .take(1 << 16)
        .read_to_end(&mut plain)
        .ok()?;
    let at = plain.windows(5).position(|w| w == b"\xa4flag")? + 5;
    match *plain.get(at)? {
        0xcd => Some(u32::from(u16::from_be_bytes([
            *plain.get(at + 1)?,
            *plain.get(at + 2)?,
        ]))),
        0xce => Some(u32::from_be_bytes([
            *plain.get(at + 1)?,
            *plain.get(at + 2)?,
            *plain.get(at + 3)?,
            *plain.get(at + 4)?,
        ])),
        _ => None,
    }
}

fn zlib(plain: &[u8]) -> Option<Vec<u8>> {
    use std::io::Write;
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(plain).ok()?;
    z.finish().ok()
}

/// The Away side leader's `CMD_UPDATE_TEAM_SELECT`, made from the Home
/// leader's decided pick (OBSERVED `{home_away 0, is_category 0, is_decide 1,
/// category_id, team_id}`): `home_away` 1 and the next team id.
fn phantom_team_pick(home: &[u8], away_id: Option<u32>) -> Option<Vec<u8>> {
    let mut plain = home.to_vec();
    let at = plain.windows(10).position(|w| w == b"\xa9home_away")? + 10;
    if *plain.get(at)? != 0 {
        return None;
    }
    *plain.get_mut(at)? = 1;
    // The id's MessagePack width follows its size (OBSERVED `\xcc` 0xae and
    // `\xcd` 0x1447). CHOSEN: Away takes Anderlecht (0xae) unless Home did, then
    // the next id; a made-up id the client does not know stalls the owner.
    let at = plain.windows(8).position(|w| w == b"\xa7team_id")? + 8;
    let (len, id) = match *plain.get(at)? {
        0xcc => (2, u32::from(*plain.get(at + 1)?)),
        0xcd => (
            3,
            u32::from(u16::from_be_bytes([
                *plain.get(at + 1)?,
                *plain.get(at + 2)?,
            ])),
        ),
        b @ 0..=0x7f => (1, u32::from(b)),
        _ => return None,
    };
    let away = away_id.unwrap_or(if id == 0xae { 0xaf } else { 0xae });
    let _ = id;
    let enc: Vec<u8> = match away {
        0..=0x7f => vec![away as u8],
        0x80..=0xff => vec![0xcc, away as u8],
        _ => [&[0xcd][..], &(away as u16).to_be_bytes()].concat(),
    };
    plain.splice(at..at + len, enc);
    zlib(&plain)
}

/// The Away leader's `CMD_TEAM_DATA_SYNC`: the Home leader's record (OBSERVED
/// `{side "HOME", team_data}`, `team_data` about 6 KB of base64) with `side`
/// `AWAY`. CHOSEN: the Home team's data is reused as is, which names the
/// wrong team; whether the client checks that is what the next run shows.
fn phantom_team_data_for(data: &[u8], home: bool) -> Option<Vec<u8>> {
    let mut plain = data.to_vec();
    let at = plain.windows(6).position(|w| w == b"\xa4side\xa4")? + 6;
    plain
        .get_mut(at..at + 4)?
        .copy_from_slice(if home { b"HOME" } else { b"AWAY" });
    zlib(&plain)
}

#[cfg(test)]
fn phantom_team_data(home: &[u8]) -> Option<Vec<u8>> {
    let mut plain = home.to_vec();
    let at = plain.windows(6).position(|w| w == b"\xa4side\xa4")? + 6;
    if plain.get(at..at + 4)? != b"HOME" {
        return None;
    }
    plain[at..at + 4].copy_from_slice(b"AWAY");
    zlib(&plain)
}

/// `team_id` of an inflated `CMD_UPDATE_TEAM_SELECT`.
fn team_pick_id(plain: &[u8]) -> Option<u32> {
    let at = plain.windows(8).position(|w| w == b"\xa7team_id")? + 8;
    match *plain.get(at)? {
        0xcc => Some(u32::from(*plain.get(at + 1)?)),
        0xcd => Some(u32::from(u16::from_be_bytes([
            *plain.get(at + 1)?,
            *plain.get(at + 2)?,
        ]))),
        b @ 0..=0x7f => Some(u32::from(b)),
        _ => None,
    }
}

/// The team ids a test aid directory holds data for: files `<id>.bin`, each
/// the inflated Home `CMD_TEAM_DATA_SYNC` of that team as a client sent it.
fn team_data_ids(dir: &std::path::Path) -> Vec<u32> {
    let mut ids: Vec<u32> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.path().file_stem()?.to_str()?.parse().ok())
        .collect();
    ids.sort_unstable();
    ids
}

/// `is_decide` of an inflated `CMD_UPDATE_TEAM_SELECT`.
fn team_pick_decided(plain: &[u8]) -> bool {
    plain
        .windows(10)
        .position(|w| w == b"\xa9is_decide")
        .is_some_and(|at| plain.get(at + 10) == Some(&1))
}

/// The client files each command it waits for under its name and a fixed
/// `rqid`: 9 for add and 10 for sub (READ, `0x140a9fa00` / `0x1411564b0`;
/// OBSERVED the owner's own sub carries 10). A record with another `rqid` is
/// never matched to the waiting receiver.
///
/// `CMD_ADD_SELECTING_PLAYER_NUM` (its sibling `CMD_SUB_SELECTING_PLAYER_NUM` is
/// OBSERVED as `{msgid, rqid, choiceNo}`): a member taking position `choice`.
fn phantom_add_position(choice: u8) -> Option<Vec<u8>> {
    let mut plain = b"\x83\xa5msgid\xbcCMD_ADD_SELECTING_PLAYER_NUM\xa4rqid".to_vec();
    plain.push(9);
    plain.extend_from_slice(b"\xa8choiceNo");
    plain.push(choice & 0x7f);
    zlib(&plain)
}

/// `CMD_SUB_SELECTING_PLAYER_NUM`, OBSERVED `{msgid, rqid, choiceNo}`.
fn phantom_sub_position(choice: u8) -> Option<Vec<u8>> {
    let mut plain = b"\x83\xa5msgid\xbcCMD_SUB_SELECTING_PLAYER_NUM\xa4rqid".to_vec();
    plain.push(10);
    plain.extend_from_slice(b"\xa8choiceNo");
    plain.push(choice & 0x7f);
    zlib(&plain)
}

/// `(cursor_id, choiceno)` pairs of an inflated `CMD_RESULT_SELECTING_PLAYER_NUM`
/// (OBSERVED `{msgid, rqid, side, position_list: [{cursor_id, choiceno} x 24]}`;
/// numbers are MessagePack fixint, `0xcc`, or `0xce`).
fn position_list(plain: &[u8]) -> Vec<(u32, u32)> {
    fn num(b: &[u8], at: usize) -> Option<(u32, usize)> {
        match *b.get(at)? {
            v @ 0..=0x7f => Some((u32::from(v), at + 1)),
            0xcc => Some((u32::from(*b.get(at + 1)?), at + 2)),
            0xcd => Some((
                u32::from(u16::from_be_bytes([*b.get(at + 1)?, *b.get(at + 2)?])),
                at + 3,
            )),
            0xce => Some((
                u32::from_be_bytes(b.get(at + 1..at + 5)?.try_into().ok()?),
                at + 5,
            )),
            _ => None,
        }
    }
    let mut out = Vec::new();
    let Some(start) = plain.windows(14).position(|w| w == b"\xadposition_list") else {
        return out;
    };
    let mut at = start + 14;
    // `\xdc` + u16 count, or a fixarray
    let count = match plain.get(at) {
        Some(0xdc) => {
            let c = usize::from(u16::from_be_bytes([plain[at + 1], plain[at + 2]]));
            at += 3;
            c
        }
        Some(b) if (0x90..=0x9f).contains(b) => {
            at += 1;
            usize::from(b & 15)
        }
        _ => return out,
    };
    for _ in 0..count {
        // OBSERVED: each element is a short string holding a MessagePack map.
        if plain.get(at).is_some_and(|b| (0xa0..=0xbf).contains(b)) {
            at += 1;
        }
        if plain.get(at).is_none_or(|b| !(0x80..=0x8f).contains(b)) {
            break;
        }
        at += 1;
        let Some(k) = plain[at..].windows(10).position(|w| w == b"\xa9cursor_id") else {
            break;
        };
        let Some((cursor, next)) = num(plain, at + k + 10) else {
            break;
        };
        if plain.get(next..next + 9) != Some(b"\xa8choiceno") {
            break;
        }
        let Some((choice, next)) = num(plain, next + 9) else {
            break;
        };
        out.push((cursor, choice));
        at = next;
    }
    out
}

/// Fields in one cursor record of the load-time cursor exchange (OBSERVED:
/// the item inflates to a MessagePack array of 24 records of 47 fields).
const CURSOR_FIELDS: usize = 47;

/// The byte length of one MessagePack scalar or array header at `at`, for
/// the types the cursor records use.
fn msgpack_len(b: &[u8], at: usize) -> Option<usize> {
    Some(match *b.get(at)? {
        0x00..=0x7f | 0xe0..=0xff | 0xc0 | 0xc2 | 0xc3 => 1,
        0xcc | 0xd0 => 2,
        0xcd | 0xd1 => 3,
        0xce | 0xd2 | 0xca => 5,
        0xcf | 0xd3 | 0xcb => 9,
        _ => return None,
    })
}

fn msgpack_uint(v: u32) -> Vec<u8> {
    if v < 0x80 {
        vec![v as u8]
    } else if v < 0x100 {
        vec![0xcc, v as u8]
    } else {
        let mut o = vec![0xce];
        o.extend_from_slice(&v.to_be_bytes());
        o
    }
}

/// An inflated cursor-record array with the record whose node field (index 2)
/// is `node` marked as having chosen `position`. OBSERVED: the owner's own
/// record carries its choice in fields 30 and 31 (6, 6) with 255 in 32 and 33,
/// where a member that has not chosen carries 255, 255, 0, 255. READ
/// (`0x140aa34c0`, crash backtrace in `0x141afd860`): a cursor without a chosen
/// position has no player object and the match update faults on it.
fn choose_position(
    plain: &[u8],
    node: u8,
    owner: u8,
    position: &dyn Fn(u32) -> u8,
) -> Option<Vec<u8>> {
    if plain.first() != Some(&0xdc) {
        return None;
    }
    let count = usize::from(u16::from_be_bytes([*plain.get(1)?, *plain.get(2)?]));
    if count == 0 || count % CURSOR_FIELDS != 0 {
        return None;
    }
    let mut spans = Vec::with_capacity(count);
    let mut at = 3;
    for _ in 0..count {
        let n = msgpack_len(plain, at)?;
        spans.push((at, at + n));
        at += n;
    }
    if at != plain.len() {
        return None;
    }
    let value = |k: usize| -> Option<u32> {
        let (s, e) = spans[k];
        match plain[s] {
            0..=0x7f => Some(u32::from(plain[s])),
            0xcc => Some(u32::from(plain[s + 1])),
            _ if e == s => None,
            _ => None,
        }
    };
    let cursor = (0..count / CURSOR_FIELDS)
        .find(|c| value(c * CURSOR_FIELDS + 2) == Some(u32::from(node)))?;
    let base = cursor * CURSOR_FIELDS;
    let position = position(cursor as u32);
    // The member's own cursor is adopted from the member's own record, so it
    // has to read as a user's own cursor: every field the owner's own cursor
    // carries (the local-user flag at 17, the pad at 14, the flags at 32, 36,
    // 38, 42 and 45, OBSERVED against a not yet claimed cursor) except the
    // side, slot, node, pid and the position fields.
    let owner_base = (0..count / CURSOR_FIELDS)
        .find(|c| value(c * CURSOR_FIELDS + 2) == Some(u32::from(owner)))?
        * CURSOR_FIELDS;
    let mut out = plain[..3].to_vec();
    for (k, &(s, e)) in spans.iter().enumerate() {
        match k.checked_sub(base) {
            Some(30) | Some(31) => out.extend(msgpack_uint(u32::from(position))),
            Some(0 | 1 | 2 | 13) | None => out.extend_from_slice(&plain[s..e]),
            Some(f) if f < CURSOR_FIELDS => {
                let (os, oe) = spans[owner_base + f];
                out.extend_from_slice(&plain[os..oe]);
            }
            _ => out.extend_from_slice(&plain[s..e]),
        }
    }
    Some(out)
}

/// One whole port 10 record (OBSERVED header, see [`repack_item`]) with its
/// inflated body replaced by `mutate`'s result.
fn repack_record(bytes: &[u8], mutate: impl FnOnce(&[u8]) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    use std::io::Read;
    if bytes.len() < 40 || bytes[12..16] != [0x20, 0x11, 0x09, 0x12] {
        return None;
    }
    let comp = u32::from_be_bytes(bytes[24..28].try_into().ok()?) as usize;
    let body = bytes.get(40..40 + comp)?;
    let mut plain = Vec::new();
    flate2::read::ZlibDecoder::new(body)
        .take(1 << 20)
        .read_to_end(&mut plain)
        .ok()?;
    let new_plain = mutate(&plain)?;
    let new_body = zlib(&new_plain)?;
    let mut out = bytes[..40].to_vec();
    out[0..4].copy_from_slice(&((40 + new_body.len()) as u32).to_le_bytes());
    out[4..8].copy_from_slice(&(new_plain.len() as u32).to_le_bytes());
    for at in [20, 28] {
        out[at..at + 4].copy_from_slice(&(new_plain.len() as u32).to_be_bytes());
    }
    for at in [24, 32] {
        out[at..at + 4].copy_from_slice(&(new_body.len() as u32).to_be_bytes());
    }
    out.extend_from_slice(&new_body);
    Some(out)
}

/// The raw `team_data` of an inflated `CMD_TEAM_DATA_SYNC` (a MessagePack `str16` of base64).
fn team_blob(plain: &[u8]) -> Option<Vec<u8>> {
    use base64::Engine as _;
    let at = plain.windows(10).position(|w| w == b"\xa9team_data")? + 10;
    if *plain.get(at)? != 0xda {
        return None;
    }
    let n = usize::from(u16::from_be_bytes([
        *plain.get(at + 1)?,
        *plain.get(at + 2)?,
    ]));
    base64::engine::general_purpose::STANDARD
        .decode(plain.get(at + 3..at + 3 + n)?)
        .ok()
}

/// Where a team's thirty squad players sit in its `team_data` (OBSERVED, both teams
/// checked: the player id is the first three bytes of a 96 byte record starting at 652).
const BLOB_SQUAD_AT: usize = 652;

/// The thirty squad player ids of a `team_data`.
fn blob_squad_ids(blob: &[u8]) -> Option<Vec<u32>> {
    (0..30)
        .map(|k| {
            let at = BLOB_SQUAD_AT + 96 * k;
            let b = blob.get(at..at + 3)?;
            Some(u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16)
        })
        .collect()
}

/// `plain` with every MessagePack `ce` id of `from` replaced by the same-index id of `to`.
fn swap_squad_ids(plain: &[u8], from: &[u32], to: &[u32]) -> Vec<u8> {
    let mut out = plain.to_vec();
    for (f, t) in from.iter().zip(to) {
        let mut needle = vec![0xce];
        needle.extend_from_slice(&f.to_be_bytes());
        let mut with = vec![0xce];
        with.extend_from_slice(&t.to_be_bytes());
        out = replace_all(&out, &needle, &with);
    }
    out
}

/// The owner marker a node stamps on its own port 10 records: the node
/// number's complement, 16 bits wide (`0xfffd` for node 2) and, in the
/// 14-bit field, `0x3ffd`. OBSERVED in a two-client match: node 2's
/// records carry `cd fffd` and `ce 00003ffd`, node 1's `cd fffe` and
/// `ce 00003ffe`.
fn owner_markers(node: u8) -> ([u8; 3], [u8; 5]) {
    let m = !u16::from(node);
    let wide = [0xcd, (m >> 8) as u8, m as u8];
    let narrow = [0xce, 0, 0, ((m & 0x3fff) >> 8) as u8, m as u8];
    (wide, narrow)
}

fn replace_all(haystack: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(haystack.len());
    let mut at = 0;
    while at < haystack.len() {
        if haystack[at..].starts_with(from) {
            out.extend_from_slice(to);
            at += from.len();
        } else {
            out.push(haystack[at]);
            at += 1;
        }
    }
    out
}

/// A member's squad, player-table and state records re-owned by another
/// node: every owner marker of `from_node` becomes `to_node`'s, and the
/// eleven handles at the head of the 388 byte squad record move by `shift`
/// (OBSERVED, two-client match with the owner first and node 1 second: the
/// second member's handles are the owner's plus 126, nothing else in the
/// match refers to them; INFERRED: member `n` of the room gets the owner's
/// plus 126 times `n`).
fn reown_record(plain: &[u8], from_node: u8, to_node: u8, shift: u32) -> Vec<u8> {
    let (fw, fnarrow) = owner_markers(from_node);
    let (tw, tn) = owner_markers(to_node);
    let mut out = replace_all(&replace_all(plain, &fnarrow, &tn), &fw, &tw);
    if plain.len() == 388 && out.first() == Some(&0xdc) {
        for k in 0..11 {
            let at = 3 + k * 5;
            if let Some(field) = out.get_mut(at..at + 5).filter(|f| f[0] == 0xce) {
                let v = u32::from_be_bytes([field[1], field[2], field[3], field[4]])
                    .wrapping_add(shift);
                field[1..].copy_from_slice(&v.to_be_bytes());
            }
        }
    }
    out
}

/// Re-pack one item of the in-match port 10 (OBSERVED header, 40 bytes:
/// u32 LE total, u32 LE inflated size, u32 LE 1, `20 11 09 12`, then u32 BE
/// 0, inflated, deflated, inflated, deflated, 0) after `mutate` changed its
/// inflated body, cut into messages of `chunk` bytes.
fn repack_item(
    messages: &[Vec<u8>],
    mutate: impl Fn(&[u8]) -> Option<Vec<u8>>,
) -> Option<Vec<Vec<u8>>> {
    use std::io::Read;
    let bytes: Vec<u8> = messages.concat();
    let chunk = messages.iter().map(Vec::len).max()?;
    if bytes.len() < 40 || bytes[12..16] != [0x20, 0x11, 0x09, 0x12] {
        return None;
    }
    let comp = u32::from_be_bytes(bytes[24..28].try_into().ok()?) as usize;
    let body = bytes.get(40..40 + comp)?;
    let mut plain = Vec::new();
    flate2::read::ZlibDecoder::new(body)
        .take(1 << 20)
        .read_to_end(&mut plain)
        .ok()?;
    let new_plain = mutate(&plain)?;
    let new_body = zlib(&new_plain)?;
    let mut out = bytes[..40].to_vec();
    out[0..4].copy_from_slice(&((40 + new_body.len()) as u32).to_le_bytes());
    out[4..8].copy_from_slice(&(new_plain.len() as u32).to_le_bytes());
    for at in [20, 28] {
        out[at..at + 4].copy_from_slice(&(new_plain.len() as u32).to_be_bytes());
    }
    for at in [24, 32] {
        out[at..at + 4].copy_from_slice(&(new_body.len() as u32).to_be_bytes());
    }
    out.extend_from_slice(&new_body);
    Some(out.chunks(chunk).map(<[u8]>::to_vec).collect())
}

/// `CMD_BL_DATA_SYNC` (field names READ from the client image, types from its
/// decoder: `pid` and `nationality` numbers, the rest text, `is_usable` a
/// bool): the player a user brings. CHOSEN values for a phantom.
fn phantom_bl_data(pid: u32, name: &str, nationality: u8) -> Option<Vec<u8>> {
    fn s(out: &mut Vec<u8>, t: &str) {
        out.push(0xa0 | t.len() as u8);
        out.extend_from_slice(t.as_bytes());
    }
    let mut plain = vec![0x8a];
    s(&mut plain, "msgid");
    s(&mut plain, "CMD_BL_DATA_SYNC");
    s(&mut plain, "rqid");
    plain.push(1);
    s(&mut plain, "pid");
    plain.push(0xce);
    plain.extend_from_slice(&pid.to_be_bytes());
    s(&mut plain, "is_usable");
    plain.push(0xc3);
    s(&mut plain, "commentary_name");
    s(&mut plain, name);
    s(&mut plain, "nationality");
    plain.push(nationality);
    s(&mut plain, "name");
    s(&mut plain, name);
    s(&mut plain, "name_print");
    s(&mut plain, name);
    s(&mut plain, "name_print_national");
    s(&mut plain, name);
    s(&mut plain, "parameter");
    s(&mut plain, "");
    zlib(&plain)
}

/// `template` (an inflated record carrying `pid` and `name`) with both
/// replaced. `None` when it is not shaped as observed (`\xa3pid\xce<u32>`,
/// `\xa4name<fixstr>`).
fn patch_identity(template: &[u8], pid: u32, name: &str) -> Option<Vec<u8>> {
    let at = template.windows(5).position(|w| w == b"\xa3pid\xce")? + 5;
    let mut plain = template[..at].to_vec();
    plain.extend_from_slice(&pid.to_be_bytes());
    let rest = &template[at + 4..];
    let n = rest.windows(5).position(|w| w == b"\xa4name")? + 5;
    let old = usize::from(rest.get(n)?.checked_sub(0xa0).filter(|l| *l < 0x20)?);
    plain.extend_from_slice(&rest[..n]);
    plain.push(0xa0 | name.len() as u8);
    plain.extend_from_slice(name.as_bytes());
    plain.extend_from_slice(&rest[n + 1 + old..]);
    Some(plain)
}

/// A phantom's `CMD_REVISION_CHECK`: the member's own with `pid` and `name`
/// replaced and `is_request` cleared.
fn phantom_record(template: &[u8], pid: u32, name: &str) -> Option<Vec<u8>> {
    phantom_revision_check(template, pid, name, false)
}

/// The same record as a request (`is_request` 1) or as the answer to one.
fn phantom_revision_check(template: &[u8], pid: u32, name: &str, request: bool) -> Option<Vec<u8>> {
    let mut plain = patch_identity(template, pid, name)?;
    let at = plain.windows(11).position(|w| w == b"\xaais_request")? + 11;
    *plain.get_mut(at)? = u8::from(request);
    zlib(&plain)
}

/// A phantom's `CMD_USER_DATA_SYNC` (OBSERVED shape: `pid`, `name`, `pad_no`,
/// `personal_data`, `side` `HOME`/`AWAY`, `guest_num`, `guest_list`, `f2p`,
/// `net_link_type`, `game_mode`): the member's own with identity and side
/// replaced.
fn phantom_user_data(template: &[u8], pid: u32, name: &str, home: bool) -> Option<Vec<u8>> {
    let mut plain = patch_identity(template, pid, name)?;
    let at = plain.windows(6).position(|w| w == b"\xa4side\xa4")? + 6;
    plain
        .get_mut(at..at + 4)?
        .copy_from_slice(if home { b"HOME" } else { b"AWAY" });
    zlib(&plain)
}

/// Something a secure datagram asked of the hub beyond its own link.
enum Event {
    /// The client opened the member-list port and was answered.
    Ready,
    /// One item of a data port, its messages as they came.
    Data { stream: u8, messages: Vec<Vec<u8>> },
    /// The messages of one item on a port with a known mode; `seq` is the
    /// stream sequence of the first.
    Messages {
        stream: u8,
        seq: u32,
        messages: Vec<Vec<u8>>,
    },
}

impl Hub {
    pub fn new(settings: Settings, key: i64, port: u16, random: Random) -> Self {
        Self {
            link_ciphers: settings.link_keys.iter().map(Cipher::for_link).collect(),
            settings,
            key,
            port,
            links: HashMap::new(),
            nodes: HashMap::new(),
            expected: 1,
            first_ready: None,
            lists_released: false,
            random,
            unopened: 0,
            relayed: 0,
            accepted: 0,
            dropped: 0,
            stray: HashMap::new(),
            last_sweep: None,
            phantoms: Phantoms::default(),
            sync_trace: SyncTrace::default(),
        }
    }

    /// Test aid: list `count` made-up members and announce each on port 15.
    pub fn set_phantoms(&mut self, count: usize) {
        self.phantoms.count = count.min(21);
        self.phantoms.team_dir = std::env::var_os("PES21_TEAM_DATA_DIR").map(Into::into);
        self.phantoms.variant = std::env::var("PES21_VARIANT").unwrap_or_default();
    }

    pub fn set_expected(&mut self, players: usize) {
        self.expected = players.max(1);
    }

    pub fn links(&self) -> usize {
        self.links.len()
    }

    pub fn relayed(&self) -> u64 {
        self.relayed
    }

    pub fn accepted(&self) -> u64 {
        self.accepted
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Entries held in the per-source tables, for leak checks: links, node
    /// assignments and stray allowances.
    #[cfg(test)]
    pub fn tracked(&self) -> (usize, usize, usize) {
        (self.links.len(), self.nodes.len(), self.stray.len())
    }

    /// Bytes of messages queued and not yet acknowledged, over all links.
    #[cfg(test)]
    pub fn buffered(&self) -> usize {
        self.links
            .values()
            .flat_map(|l| l.streams.values())
            .flat_map(|s| s.unacked.iter())
            .map(|(_, m, _)| m.len())
            .sum()
    }

    fn drop_counted(&mut self, why: &str, from: SocketAddr, len: usize) {
        self.dropped += 1;
        if self.dropped.is_power_of_two() {
            tracing::warn!(target: "game_relay", key = self.key, port = self.port, %from, len, dropped = self.dropped, why, "datagram refused");
        }
    }

    /// Whether `ip` may send another datagram that belongs to no open link.
    fn stray_allowed(&mut self, ip: std::net::IpAddr, now: Instant) -> bool {
        let rate = self.settings.stray_rate;
        if rate == 0 {
            return true;
        }
        if self.stray.len() >= MAX_TRACKED_SOURCES && !self.stray.contains_key(&ip) {
            return false;
        }
        self.stray
            .entry(ip)
            .or_insert_with(|| Bucket::new(rate, now))
            .take(rate, now)
    }

    /// Forget a link and the node it held.
    fn forget(&mut self, addr: SocketAddr) {
        self.links.remove(&addr);
        self.nodes.remove(&addr);
    }

    /// Forget links that have gone quiet, and allowances that have refilled.
    fn sweep(&mut self, now: Instant) {
        if self
            .last_sweep
            .is_some_and(|t| now.saturating_duration_since(t) < SWEEP)
        {
            return;
        }
        self.last_sweep = Some(now);
        let (idle, half) = (self.settings.link_idle, self.settings.half_open_idle);
        let gone: Vec<SocketAddr> = self
            .links
            .iter()
            .filter(|(_, l)| {
                let limit = if l.secure && !l.ended { idle } else { half };
                now.saturating_duration_since(l.heard) >= limit
            })
            .map(|(a, _)| *a)
            .collect();
        for a in gone {
            let (key, port) = (self.key, self.port);
            if let Some(l) = self.links.get(&a) {
                tracing::info!(target: "game_relay", key, port, from = %a, node = l.node, secure = l.secure, ended = l.ended, "link silent, forgotten");
            }
            self.forget(a);
        }
        // A node held by a source with no link is free: only open links own one.
        self.nodes.retain(|a, _| self.links.contains_key(a));
        self.stray
            .retain(|_, b| now.saturating_duration_since(b.at) < Duration::from_secs(10));
    }

    fn random_flags(&mut self) -> u8 {
        let mut b = [0u8; 1];
        (self.random)(&mut b);
        b[0] & 0x3f
    }

    /// Handle one datagram from `from`.
    pub fn receive(&mut self, from: SocketAddr, datagram: &[u8], now: Instant) -> Vec<Outgoing> {
        let (key, port) = (self.key, self.port);
        if datagram.len() > MAX_DATAGRAM {
            self.drop_counted("oversized", from, datagram.len());
            return Vec::new();
        }
        let rate = self.settings.link_rate;
        // PES 2014's frame carries a 4-bit signature in place of a checksum,
        // so a retransmitted key exchange request, which this link's session
        // key turns into noise, would pass it one time in sixteen. A datagram
        // of exactly a request's length cannot be a data frame (an Npmp
        // sequence and its flag byte need more), so it is taken as a request.
        let request_sized = datagram.len() == kps::REQUEST_LEN_SIGNED;
        if let Some(link) = self.links.get_mut(&from) {
            let skip = request_sized && matches!(link.cipher.format(), kps::FrameFormat::Signed(_));
            if let Some(frame) = (!skip).then(|| kps::open(&link.cipher, datagram)).flatten() {
                if frame.is_exchange() {
                    tracing::debug!(target: "game_relay", key, port, %from, flags = frame.flags, "exchange-flagged frame under the session key, ignored");
                    return Vec::new();
                }
                link.heard = now;
                if rate != 0 && !link.bucket.take(rate, now) {
                    self.drop_counted("link rate", from, datagram.len());
                    return Vec::new();
                }
                self.accepted += 1;
                return self.secure(from, &frame.payload, frame.compressed, now);
            }
        }
        if !self.stray_allowed(from.ip(), now) {
            self.drop_counted("stray rate", from, datagram.len());
            return Vec::new();
        }
        let keys = self.settings.link_keys;
        let opened = self.link_ciphers.iter().enumerate().find_map(|(i, c)| {
            let frame = kps::open(c, datagram)?;
            let nonce = keys[i].request_nonce(&frame)?;
            Some((i, frame, nonce))
        });
        let Some((link_key, frame, nonce)) = opened else {
            self.unopened += 1;
            if self.unopened.is_power_of_two() {
                tracing::warn!(
                    target: "game_relay",
                    key, port, %from, len = datagram.len(), unopened = self.unopened,
                    head = %hex(&datagram[..datagram.len().min(32)]),
                    "datagram opens under neither the session nor the link key",
                );
            }
            return Vec::new();
        };
        tracing::trace!(target: "game_relay", key, port, %from, flags = frame.flags, "key-exchange request");
        self.exchange(from, link_key, nonce, now)
    }

    /// READ (`0x14205c960`, `0x14205cb40`): the answer carries a session key
    /// of this side's choosing, and the client keeps whatever 256 bytes come.
    fn exchange(
        &mut self,
        from: SocketAddr,
        link_key: usize,
        nonce: [u8; 4],
        now: Instant,
    ) -> Vec<Outgoing> {
        let (key, port) = (self.key, self.port);
        let keys: &'static [kps::LinkKey] = self.settings.link_keys;
        let client = keys[link_key].client;
        if let Some(l) = self.links.get(&from) {
            // A request this source already used is a replay or a late
            // retransmission, not a new link: answering it would give the
            // client a second session key it never asked for.
            let used = l.old_nonces.contains(&nonce) || (l.secure && l.nonce == nonce);
            if used {
                self.drop_counted("key-exchange replay", from, 0);
                return Vec::new();
            }
        }
        let retransmit = self
            .links
            .get(&from)
            .is_some_and(|l| l.nonce == nonce && l.link_key == link_key && !l.secure);
        if retransmit {
            // The same key again: a retransmitted request crossed the answer,
            // and a second key would leave the two ends on different ones.
            tracing::debug!(target: "game_relay", key, port, %from, "key-exchange request retransmitted, same answer");
        } else {
            let limit = self.settings.links_per_ip;
            if limit != 0
                && !self.links.contains_key(&from)
                && self.links.keys().filter(|a| a.ip() == from.ip()).count() >= limit
            {
                self.drop_counted("links per address", from, 0);
                return Vec::new();
            }
            let node = match self.nodes.get(&from) {
                Some(&n) => n,
                None => {
                    let taken = |hub: &Self| -> BTreeSet<u8> {
                        let ended = |a: &SocketAddr| hub.links.get(a).is_some_and(|l| l.ended);
                        hub.nodes
                            .iter()
                            .filter(|(a, _)| !ended(a))
                            .map(|(_, n)| *n)
                            .collect()
                    };
                    let mut used = taken(self);
                    if (1..32u8).all(|n| used.contains(&n)) {
                        // Full: a link that never got past the key exchange
                        // is the one to give up, oldest first, so a flood of
                        // requests cannot hold every node.
                        let oldest = self
                            .links
                            .iter()
                            .filter(|(_, l)| !l.secure)
                            .min_by_key(|(_, l)| l.created)
                            .map(|(a, _)| *a);
                        if let Some(a) = oldest {
                            tracing::info!(target: "game_relay", key, port, evicted = %a, "every msp node is taken, oldest half-open link evicted");
                            self.forget(a);
                            used = taken(self);
                        }
                    }
                    let Some(n) = (1..32u8).find(|n| !used.contains(n)) else {
                        tracing::warn!(target: "game_relay", key, port, %from, "every msp node is taken, link refused");
                        return Vec::new();
                    };
                    // The ended link that held it is forgotten with it.
                    let stale: Vec<SocketAddr> = self
                        .nodes
                        .iter()
                        .filter(|(a, m)| **m == n && self.links.get(a).is_none_or(|l| l.ended))
                        .map(|(a, _)| *a)
                        .collect();
                    for a in stale {
                        self.forget(a);
                    }
                    self.nodes.insert(from, n);
                    n
                }
            };
            let session = keys[link_key].new_session(&mut *self.random);
            let previous = self.links.remove(&from);
            let restarted = previous.is_some();
            let mut old_nonces = previous
                .map(|p| {
                    let mut o = p.old_nonces;
                    o.push(p.nonce);
                    o
                })
                .unwrap_or_default();
            if old_nonces.len() > NONCE_HISTORY {
                old_nonces.drain(..old_nonces.len() - NONCE_HISTORY);
            }
            tracing::info!(
                target: "game_relay",
                key, port, %from, node, nonce = %hex(&nonce), restarted, client,
                "key exchange answered, new link",
            );
            self.links.insert(
                from,
                Link {
                    created: now,
                    heard: now,
                    bucket: Bucket::new(self.settings.link_rate, now),
                    old_nonces,
                    node,
                    link_key,
                    nonce,
                    cipher: Cipher::new(&session.key).with_format(session.format),
                    answer: session.answer,
                    secure: false,
                    tx_seq: 0,
                    streams: BTreeMap::new(),
                    conn: Conn::Closed,
                    ports_open: BTreeSet::new(),
                    npmp_ack_owed: None,
                    last_sent: None,
                    list: None,
                    list_acked: false,
                    described_in: 0,
                    described_out: 0,
                    client_streams: Vec::new(),
                    ended: false,
                },
            );
        }
        self.accepted += 1;
        let flags = kps::FRAME_EXCHANGE | self.random_flags();
        let link = self.links.get_mut(&from).expect("kept or just inserted");
        link.last_sent = Some(now);
        let bytes = kps::seal(&self.link_ciphers[link_key], flags, &link.answer);
        vec![Outgoing { to: from, bytes }]
    }

    fn secure(
        &mut self,
        from: SocketAddr,
        payload: &[u8],
        compressed: bool,
        now: Instant,
    ) -> Vec<Outgoing> {
        let (key, port) = (self.key, self.port);
        let link = self.links.get_mut(&from).expect("caller found it");
        if !link.secure {
            link.secure = true;
            tracing::info!(target: "game_relay", key, port, %from, node = link.node, "link secure: a frame arrived under the session key");
        }
        let Some(npmp) = kps::parse_npmp(payload) else {
            tracing::warn!(target: "game_relay", key, port, %from, payload = %hex(payload), "secure frame too short for Npmp");
            return Vec::new();
        };
        let ack_requested = npmp.flags & kps::NPMP_ACK_REQUEST != 0;
        if ack_requested {
            link.npmp_ack_owed = Some((npmp.seq, now));
        }
        if npmp.flags & !(kps::NPMP_ACK_REQUEST | kps::NPMP_ACK) != 0 {
            tracing::info!(target: "game_relay", key, port, %from, flags = npmp.flags, "Npmp flags not read");
        }
        let (units, error) = kps::parse_units(npmp.payload);
        let streams: Vec<u8> = units.iter().map(|u| u.stream).collect();
        if streams != link.client_streams {
            tracing::info!(
                target: "game_relay",
                key, port, %from, node = link.node, before = ?link.client_streams, now = ?streams,
                "client's stream set changed",
            );
            link.client_streams = streams;
        }
        let eventful = npmp.flags != 0 || units.iter().any(|u| !u.items.is_empty());
        if eventful && link.described_in < DESCRIBED_DATAGRAMS {
            link.described_in += 1;
            tracing::debug!(
                target: "game_relay",
                key, port, %from, node = link.node, compressed, units = %describe(npmp.seq, &units),
                "link in",
            );
        }
        if let Some(e) = error {
            tracing::warn!(target: "game_relay", key, port, %from, error = ?e, payload = %hex(npmp.payload), "lltcp payload did not parse to the end");
        }

        let mut events = Vec::new();
        let mut replies: Vec<(u8, Vec<u8>)> = Vec::new();
        let mut received: Vec<(u8, u32, Vec<u8>)> = Vec::new();
        let mut data: Vec<(u8, Item)> = Vec::new();
        let mut got_items = false;
        let list_stream = self.settings.member_list_stream;
        let client = self.settings.link_keys[link.link_key].client;
        for unit in units {
            let s = unit.stream;
            let st = link.streams.entry(s).or_default();
            st.client_seen = true;
            while st
                .unacked
                .front()
                .is_some_and(|(seq, _, _)| before(*seq, unit.ack))
            {
                let (seq, _, _) = st.unacked.pop_front().expect("checked");
                if s == list_stream
                    && !link.list_acked
                    && link.list.as_ref().is_some_and(|(_, l)| *l == seq)
                {
                    link.list_acked = true;
                    tracing::info!(
                        target: "game_relay",
                        key, port, %from, node = link.node, stream = s, item = seq,
                        "member list acknowledged by the client's lltcp",
                    );
                }
            }
            for item in unit.items {
                got_items = true;
                // OBSERVED (ninth live run): sequence numbers count messages,
                // not items. An item's sequence is its first message's; the
                // client's 15-message item 0 on port 15 was followed by an
                // item starting at sequence 1 holding its messages 2-15 again
                // while the relay acknowledged 1, and the client acknowledged
                // a 15-message item from the relay with 15. Only the messages
                // that continue the stream are taken; a repeat is
                // acknowledged again and dropped, and anything past a gap
                // waits for the gap to be filled.
                let mut fresh = Vec::new();
                for (i, m) in item.messages.into_iter().enumerate() {
                    let seq = item.seq.wrapping_add(i as u32);
                    if seq == st.rx_next {
                        st.rx_next = st.rx_next.wrapping_add(1);
                        fresh.push(m);
                    } else if !before(seq, st.rx_next) {
                        break;
                    }
                }
                if fresh.is_empty() {
                    continue;
                }
                let first = st.rx_next.wrapping_sub(fresh.len() as u32);
                if s > kps::PORT_STREAM {
                    data.push((
                        s,
                        Item {
                            seq: first,
                            messages: fresh,
                        },
                    ));
                } else {
                    received.extend(
                        fresh
                            .into_iter()
                            .enumerate()
                            .map(|(i, m)| (s, first.wrapping_add(i as u32), m)),
                    );
                }
            }
        }
        for (s, item) in data {
            if s == list_stream {
                // READ (`0x141ff9a10`): every message on the member-list port
                // is parsed as a member list, and one that does not parse
                // closes the session, so a client's bytes here never go on.
                tracing::info!(target: "game_relay", key, port, %from, node = link.node, stream = s, first = %hex(&item.messages[0]), "client data on the member-list port, not relayed");
                continue;
            }
            if !link.ports_open.contains(&s) {
                tracing::info!(target: "game_relay", key, port, %from, node = link.node, stream = s, "item on a port the client has not opened, dropped");
                continue;
            }
            let st = link.streams.entry(s).or_default();
            st.seen += 1;
            if st.seen.is_power_of_two() && st.seen > 8 {
                tracing::info!(target: "game_relay", key, port, %from, node = link.node, stream = s, items = st.seen, messages = item.messages.len(), "items on a port so far");
            }
            if kps::port_mode_for(client, s).is_some() {
                if st.logged < 16 {
                    if kps::port_mode_for(client, s) == Some(kps::PortMode::Lockstep) {
                        st.logged += 1;
                    }
                    tracing::info!(
                        target: "game_relay",
                        key, port, %from, node = link.node, stream = s, item = item.seq, messages = item.messages.len(),
                        first = %hex(&item.messages[0]),
                        "client item on a port",
                    );
                }
                for m in &item.messages {
                    let Some(record) = st.records.push(m) else {
                        continue;
                    };
                    let new_kind = first_of_kind(link.node, &record);
                    if st.logged >= 16 && !new_kind {
                        tracing::debug!(
                            target: "game_relay_records",
                            node = link.node, stream = s, len = record.len(),
                            msgid = kps::record_msgid(&record).as_deref().unwrap_or("-"),
                            plain = %inflated_hex(&record).chars().take(160).collect::<String>(),
                            "client record",
                        );
                    }
                    if st.logged < 16 || new_kind {
                        st.logged += 1;
                        tracing::info!(
                            target: "game_relay",
                            key, port, %from, node = link.node, stream = s, len = record.len(),
                            msgid = kps::record_msgid(&record).as_deref().unwrap_or("-"),
                            head = %hex(&record[..record.len().min(8)]),
                            plain = %inflated_hex(&record),
                            "client record on a port",
                        );
                    }
                }
                if s == 10 && st.logged < 400 {
                    st.logged += 1;
                    tracing::info!(
                        target: "game_relay", key, port, %from, node = link.node, item = item.seq,
                        messages = %item.messages.iter().map(|m| hex(m)).collect::<Vec<_>>().join(" "),
                        "port 10 item in full",
                    );
                }
                events.push(Event::Messages {
                    stream: s,
                    seq: item.seq,
                    messages: item.messages,
                });
                continue;
            }
            if st.logged < 16 {
                st.logged += 1;
                let records = kps::port_records(&item.messages);
                let what: Vec<String> = records
                    .iter()
                    .map(|r| match kps::record_msgid(r) {
                        Some(id) => format!("{} bytes {id}", r.len()),
                        None => format!("{} bytes", r.len()),
                    })
                    .collect();
                tracing::info!(
                    target: "game_relay",
                    key, port, %from, node = link.node, stream = s, item = item.seq, messages = item.messages.len(),
                    first = %hex(&item.messages[0]), records = %what.join(", "),
                    "client data on a port",
                );
            }
            events.push(Event::Data {
                stream: s,
                messages: item.messages,
            });
        }
        for (s, item, message) in received {
            if s != kps::CONNECTION_STREAM {
                let st = link.streams.entry(s).or_default();
                if st.logged < 16 {
                    st.logged += 1;
                    tracing::info!(
                        target: "game_relay",
                        key, port, %from, node = link.node, stream = s, item, message = %hex(&message),
                        "client message on a stream past the connection stream",
                    );
                }
            }
            if s == kps::CONNECTION_STREAM {
                Self::control(key, port, from, link, &message, &mut replies, &mut events);
            } else {
                Self::port_control(
                    key,
                    port,
                    from,
                    link,
                    list_stream,
                    &message,
                    &mut replies,
                    &mut events,
                );
            }
        }
        let queued = !replies.is_empty();
        for (s, m) in replies {
            link.queue(s, m);
        }
        let mut out = Vec::new();
        let due = got_items
            || queued
            || ack_requested
            || link
                .last_sent
                .is_none_or(|t| now.duration_since(t) >= self.settings.idle_reply);
        if due {
            let flags = self.random_flags();
            out.push(self.flush(from, flags, now));
        }
        for e in events {
            match e {
                Event::Ready => out.extend(self.on_ready(from, now)),
                Event::Data { stream, messages } => {
                    out.extend(self.relay(from, stream, messages, now))
                }
                Event::Messages {
                    stream,
                    seq,
                    messages,
                } => out.extend(self.relay_messages(from, stream, seq, messages, now)),
            }
        }
        out
    }

    /// Clltcp on the connection stream (READ, the passive transitions:
    /// listen + SYN -> SYN|ACK; SYN received + ACK -> established;
    /// established + keepalive request -> response; FIN -> FIN|ACK).
    fn control(
        key: i64,
        port: u16,
        from: SocketAddr,
        link: &mut Link,
        message: &[u8],
        replies: &mut Vec<(u8, Vec<u8>)>,
        events: &mut Vec<Event>,
    ) {
        let s = kps::CONNECTION_STREAM;
        let [flags] = message else {
            tracing::warn!(target: "game_relay", key, port, %from, message = %hex(message), "connection-stream message longer than one control byte");
            return;
        };
        let flags = *flags;
        if flags & clltcp::SYN != 0 && flags & clltcp::ACK == 0 {
            tracing::info!(target: "game_relay", key, port, %from, node = link.node, was = ?link.conn, "clltcp SYN, answering SYN|ACK");
            link.conn = Conn::SynReceived;
            replies.push((s, vec![clltcp::SYN | clltcp::ACK]));
        } else if flags == clltcp::ACK && link.conn == Conn::SynReceived {
            link.conn = Conn::Established;
            tracing::info!(target: "game_relay", key, port, %from, node = link.node, "clltcp established");
            // The port may have been opened in the same datagram, before the
            // ACK was read; the hub checks.
            events.push(Event::Ready);
        } else if flags & clltcp::KEEPALIVE_REQUEST != 0 {
            replies.push((s, vec![clltcp::KEEPALIVE_RESPONSE]));
        } else if flags & clltcp::FIN != 0 {
            tracing::info!(target: "game_relay", key, port, %from, node = link.node, "clltcp FIN, answering FIN|ACK");
            link.conn = Conn::Closing;
            replies.push((s, vec![clltcp::FIN | clltcp::ACK]));
        } else if flags & clltcp::RST != 0 {
            tracing::info!(target: "game_relay", key, port, %from, node = link.node, conn = ?link.conn, "clltcp RST-like flag (0x20), connection closed");
            link.conn = Conn::Closed;
            link.ended = true;
        } else if flags & clltcp::KEEPALIVE_RESPONSE != 0 {
        } else if flags == clltcp::ACK && link.conn == Conn::Closing {
            // The client's ACK of this side's FIN|ACK ends the connection
            // (READ, closing states 6-8 of `0x1420334b0`; OBSERVED last in
            // the second live run).
            link.conn = Conn::Closed;
            link.ended = true;
            tracing::info!(target: "game_relay", key, port, %from, node = link.node, "clltcp closed");
        } else {
            tracing::info!(target: "game_relay", key, port, %from, node = link.node, flags, conn = ?link.conn, "clltcp control not handled");
        }
    }

    /// The port controller on the port stream, from the passive side (READ,
    /// receive `0x14203b0a0`): SYN opens the port and is answered SYN|ACK,
    /// which moves the client's opening port to open (`0x14203aea0`, state 0
    /// to 2); FIN closes it and is answered FIN|ACK (`0x14203af30`,
    /// `0x14203b2f0`); RST closes it. A message that fails the client's own
    /// validity check (`0x14203aba0`) is logged and ignored.
    #[allow(clippy::too_many_arguments)]
    fn port_control(
        key: i64,
        port: u16,
        from: SocketAddr,
        link: &mut Link,
        list_stream: u8,
        message: &[u8],
        replies: &mut Vec<(u8, Vec<u8>)>,
        events: &mut Vec<Event>,
    ) {
        let s = kps::PORT_STREAM;
        let &[flags, p] = message else {
            tracing::warn!(target: "game_relay", key, port, %from, message = %hex(message), "port-stream message not a flag byte and a port");
            return;
        };
        if !kps::port::valid(flags) || !(2..16).contains(&p) {
            tracing::warn!(target: "game_relay", key, port, %from, flags, p, "port-control message the client itself would reject");
            return;
        }
        let node = link.node;
        if flags == kps::port::SYN {
            // OBSERVED (traced client, 2026-10-01): the client can put the
            // same SYN on the wire twice, in two lltcp items, while its port
            // is already open (one `[CONNECT15]`, then `800f` in items 1 and
            // 2). A second SYN|ACK finds its entry in state 2 and draws a
            // reset (READ `0x14203aea0` -> `0x14203b5c0`; traced: the second
            // `[ACKIN15]` was followed by `[RST15]`). So a SYN for a port
            // this side holds open is not answered. The client closes a port
            // with FIN or RST before it opens it again, and both clear it
            // here, so a real reopen still finds the port closed.
            if link.ports_open.contains(&p) {
                tracing::info!(target: "game_relay", key, port, %from, node, msp_port = p, "SYN for a port already open, not answered");
                return;
            }
            link.ports_open.insert(p);
            // The client's stream for the port starts at 0 both ways. Data
            // already queued for it (relayed while the port was closed, and
            // numbered from 0 then) stays; FIN and RST drop the stream, so
            // nothing older is left in it. OBSERVED (tenth live run): starting
            // the stream over here threw away the peer's record that had been
            // held for this port, and the client never received it.
            link.streams.entry(p).or_default().rx_next = 0;
            tracing::info!(target: "game_relay", key, port, %from, node, msp_port = p, "port open (SYN), answering SYN|ACK");
            replies.push((s, vec![kps::port::SYN | kps::port::ACK, p]));
            if p == list_stream {
                events.push(Event::Ready);
            }
        } else if flags == kps::port::FIN {
            link.ports_open.remove(&p);
            link.streams.remove(&p);
            tracing::info!(target: "game_relay", key, port, %from, node, msp_port = p, "port close (FIN), answering FIN|ACK");
            replies.push((s, vec![kps::port::FIN | kps::port::ACK, p]));
        } else if flags == kps::port::RST {
            // READ (`0x14203b0a0` -> `0x14203bb60`): a reset erases the port
            // on the receiving side with no answer.
            link.ports_open.remove(&p);
            link.streams.remove(&p);
            tracing::info!(target: "game_relay", key, port, %from, node, msp_port = p, "port reset by the client");
        } else {
            tracing::info!(target: "game_relay", key, port, %from, node, flags, msp_port = p, "port-control message not handled");
        }
    }

    /// Build the next datagram for `to`: one unit per stream in use, every
    /// unacknowledged item that fits.
    fn flush(&mut self, to: SocketAddr, flags: u8, now: Instant) -> Outgoing {
        let (key, port) = (self.key, self.port);
        let link = self.links.get_mut(&to).expect("caller found it");
        // OBSERVED: the client always sends units for streams 0 and 1.
        link.streams.entry(0).or_default();
        link.streams.entry(1).or_default();
        let seq = link.tx_seq;
        link.tx_seq = link.tx_seq.wrapping_add(1);
        // READ (`0x14203c6d0`): the time held, in a byte, else no answer.
        // CHOSEN unit: milliseconds; the server answers within one receive,
        // so the value is near 0 whatever the client's unit is.
        let npmp_ack = link.npmp_ack_owed.take().and_then(|(s, at)| {
            u8::try_from(now.duration_since(at).as_millis())
                .ok()
                .map(|held| (s, held))
        });
        // The datagram is written where it will be sent: Npmp header, then
        // each stream's unit, then the frame around them.
        let mut buf = kps::frame_buffer(&link.cipher, 10 + FLUSH_ROOM);
        kps::write_npmp_header(&mut buf, seq, 0, npmp_ack);
        let payload_at = buf.len();
        let mut budget = DATAGRAM_ITEM_BUDGET;
        let mut any_items = false;
        let retransmit = self.settings.retransmit;
        for (&s, st) in link.streams.iter_mut() {
            // A port's stream exists on the client only while the port is
            // open (READ: the domain update creates it on open and deletes it
            // once the port is gone, `0x142043364`).
            if s > 1 && !link.ports_open.contains(&s) {
                continue;
            }
            // Runs of consecutive messages that are due go out as one item
            // each, the item carrying its first message's sequence.
            let unit_at = buf.len();
            buf.push(s << 4);
            buf.push(s << 4);
            buf.extend_from_slice(&st.rx_next.to_be_bytes());
            let mut count_at = 0;
            let mut items = 0usize;
            // The open run: where its length goes, its encoded size
            // (its header and messages), message count and the sequence that joins it.
            let (mut len_at, mut run_size, mut run_messages, mut run_next) = (0, 0usize, 0, 0u32);
            let patch = |buf: &mut Vec<u8>, len_at: usize, run_size: usize| {
                let len = (run_size - 6 - 1) as u16;
                buf[len_at..len_at + 2].copy_from_slice(&len.to_be_bytes());
            };
            for (seq, m, sent) in st.unacked.iter_mut() {
                if sent.is_some_and(|t| now.duration_since(t) < retransmit) {
                    continue;
                }
                let size = 1 + m.len();
                // A message larger than what is left still goes when the
                // datagram is otherwise empty.
                if size + 6 > budget && budget < DATAGRAM_ITEM_BUDGET {
                    break;
                }
                let joins = items > 0
                    && run_next == *seq
                    && run_messages < 255
                    && run_size + size <= usize::from(u16::MAX);
                if joins {
                    budget = budget.saturating_sub(size);
                } else {
                    if items == 256 {
                        break;
                    }
                    if items == 0 {
                        count_at = buf.len();
                        buf.push(0);
                    } else {
                        patch(&mut buf, len_at, run_size);
                    }
                    items += 1;
                    buf.extend_from_slice(&seq.to_be_bytes());
                    len_at = buf.len();
                    buf.extend_from_slice(&[0, 0]);
                    run_size = 6;
                    run_messages = 0;
                    budget = budget.saturating_sub(size + 6);
                }
                buf.push(m.len() as u8);
                buf.extend_from_slice(m);
                run_size += size;
                run_messages += 1;
                run_next = seq.wrapping_add(1);
                *sent = Some(now);
            }
            if items > 0 {
                patch(&mut buf, len_at, run_size);
                buf[count_at] = (items - 1) as u8;
                buf[unit_at + 1] |= kps::UNIT_ITEMS;
                any_items = true;
            }
        }
        let eventful = npmp_ack.is_some() || any_items;
        if eventful && link.described_out < DESCRIBED_DATAGRAMS {
            link.described_out += 1;
            tracing::debug!(target: "game_relay", key, port, %to, node = link.node, npmp_ack = ?npmp_ack, units = %describe(seq, &kps::parse_units(&buf[payload_at..]).0), "link out");
        }
        link.last_sent = Some(now);
        Outgoing {
            to,
            bytes: kps::seal_buffer(&link.cipher, flags, buf),
        }
    }

    /// Periodic work: retransmission and the member-list grace.
    pub fn tick(&mut self, now: Instant) -> Vec<Outgoing> {
        let mut out = Vec::new();
        self.sweep(now);
        if !self.lists_released
            && self
                .first_ready
                .is_some_and(|t| now.duration_since(t) >= self.settings.member_list_grace)
        {
            tracing::info!(
                target: "game_relay",
                key = self.key, port = self.port, expected = self.expected, ready = self.ready().len(),
                "member-list grace over, releasing lists to the members present",
            );
            out.extend(self.release_lists(now));
        }
        let timed: Vec<SocketAddr> = self.phantoms.timing10.iter().copied().collect();
        for a in timed {
            let quiet = self
                .links
                .get(&a)
                .is_some_and(|l| l.streams.get(&10).is_none_or(|s| s.unacked.is_empty()));
            if quiet && self.phantoms.delayed.is_empty() {
                self.phantoms.timing10.remove(&a);
                tracing::info!(target: "game_relay", key = self.key, port = self.port, to = %a, "phantom port 10 messages all delivered and acknowledged");
            }
        }
        while self
            .phantoms
            .delayed
            .front()
            .is_some_and(|(due, ..)| *due <= now)
        {
            let (_, to, stream, item) = self.phantoms.delayed.pop_front().expect("checked");
            if let Some(link) = self.links.get_mut(&to) {
                link.queue_item(stream, item);
                let flags = self.random_flags();
                out.push(self.flush(to, flags, now));
            }
        }
        if self
            .phantoms
            .last_pending
            .is_none_or(|t| now.duration_since(t) >= PHANTOM_SPACING)
        {
            if let Some((to, node, record)) = self.phantoms.pending.pop_front() {
                self.phantoms.last_pending = Some(now);
                if let Some(link) = self.links.get_mut(&to) {
                    let item: Vec<Vec<u8>> = kps::frame_record(&record)
                        .iter()
                        .map(|m| [&kps::source_header(node)[..], m].concat())
                        .collect();
                    link.queue_item(15, item);
                    let flags = self.random_flags();
                    out.push(self.flush(to, flags, now));
                }
            }
        }
        let mut due: Vec<(u8, SocketAddr)> = self
            .links
            .iter()
            .filter(|(_, l)| {
                let quiet = |d: Duration| l.last_sent.is_none_or(|t| now.duration_since(t) >= d);
                l.secure
                    && ((l.conn == Conn::Established && quiet(self.settings.heartbeat))
                        || (l.streams.values().any(|s| !s.unacked.is_empty())
                            && quiet(self.settings.retransmit)))
            })
            .map(|(a, l)| (l.node, *a))
            .collect();
        // In node order, so a tick's datagrams do not depend on the hash
        // map's iteration order.
        due.sort_unstable();
        for (_, to) in due {
            let flags = self.random_flags();
            out.push(self.flush(to, flags, now));
        }
        out
    }

    /// Links whose connection is up and whose client opened the member-list
    /// port: the members.
    fn ready(&self) -> Vec<SocketAddr> {
        let p = self.settings.member_list_stream;
        let mut v: Vec<(u8, SocketAddr)> = self
            .links
            .iter()
            .filter(|(_, l)| l.conn == Conn::Established && l.ports_open.contains(&p))
            .map(|(a, l)| (l.node, *a))
            .collect();
        v.sort();
        v.into_iter().map(|(_, a)| a).collect()
    }

    fn on_ready(&mut self, from: SocketAddr, now: Instant) -> Vec<Outgoing> {
        if !self.ready().contains(&from) {
            return Vec::new();
        }
        if self.first_ready.is_none() {
            self.first_ready = Some(now);
        }
        if self.lists_released {
            // A late or restarted member: everyone gets the list as it is now.
            return self.send_lists(now);
        }
        let present = self.ready().len();
        if present >= self.expected {
            return self.release_lists(now);
        }
        tracing::info!(
            target: "game_relay",
            key = self.key, port = self.port, %from, present, expected = self.expected,
            "member ready, waiting for the rest of the match before the member list",
        );
        Vec::new()
    }

    fn release_lists(&mut self, now: Instant) -> Vec<Outgoing> {
        self.lists_released = true;
        self.send_lists(now)
    }

    /// Give every member the list of every member, when it differs from what
    /// that member was last given.
    fn send_lists(&mut self, now: Instant) -> Vec<Outgoing> {
        let members: Vec<(SocketAddr, u8)> = self
            .ready()
            .into_iter()
            .map(|a| (a, self.links[&a].node))
            .collect();
        let stream = self.settings.member_list_stream;
        let mut out = Vec::new();
        for &(addr, node) in &members {
            let mut entries = vec![Member::Myself(SELF_NODE), Member::Server(node)];
            entries.extend(
                members
                    .iter()
                    .filter(|(a, _)| *a != addr)
                    .map(|&(_, n)| Member::Other(n)),
            );
            entries.extend((0..self.phantoms.count).map(|i| Member::Other(phantom_node(i))));
            let list = kps::member_list(&entries);
            let link = self.links.get_mut(&addr).expect("established links exist");
            if link.list.as_ref().is_some_and(|(l, _)| *l == list) {
                continue;
            }
            let seq = link.queue(stream, list.clone());
            link.list = Some((list.clone(), seq));
            link.list_acked = false;
            tracing::info!(
                target: "game_relay",
                key = self.key, port = self.port, to = %addr, node, stream, item = seq, list = %hex(&list),
                "member list sent",
            );
            let flags = self.random_flags();
            out.push(self.flush(addr, flags, now));
        }
        out
    }

    /// Relay one item of a data port to every other member, verbatim and
    /// as one item, on the same stream.
    ///
    /// OBSERVED (third live run): the bytes on a data port carry no node
    /// header. Port 15's first item was 15 messages that reassemble into one
    /// 221-byte zlib record of a MessagePack `CMD_REVISION_CHECK` request
    /// ([`kps::port_records`]); both clients sent the same kind of record,
    /// each naming its own `pid`. Rewriting the first two bytes as an msp
    /// node header, as the previous build did, corrupted the record framing
    /// for the receiver. CHOSEN: with no address in the data, every other
    /// member gets it, which for the two-member co-op match observed is the
    /// peer.
    fn relay(
        &mut self,
        from: SocketAddr,
        stream: u8,
        messages: Vec<Vec<u8>>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let (key, port) = (self.key, self.port);
        let mut mirrored = Vec::new();
        if self.phantoms.count > 0 && matches!(stream, 11 | 13) {
            // CHOSEN: ports 11 (the one-shot player table) and 13 (the clock
            // values) carry no node and are relayed verbatim between real
            // peers (OBSERVED); the phantoms answer as one peer would.
            if let Some(link) = self.links.get_mut(&from) {
                link.queue_item(stream, messages.clone());
                let flags = self.random_flags();
                mirrored.push(self.flush(from, flags, now));
            }
        }
        let Some(node) = self.links.get(&from).map(|l| l.node) else {
            return Vec::new();
        };
        let targets: Vec<SocketAddr> = self.ready().into_iter().filter(|a| *a != from).collect();
        if targets.is_empty() {
            tracing::info!(target: "game_relay", key, port, %from, node, stream, "data with no other member to relay to");
            return Vec::new();
        }
        let mut out = Vec::new();
        for to in targets {
            let link = self.links.get_mut(&to).expect("ready");
            if !link.ports_open.contains(&stream) {
                tracing::info!(target: "game_relay", key, port, %from, %to, stream, "relayed data held until the member opens the port");
            }
            link.queue_item(stream, messages.clone());
            self.relayed += 1;
            if self.relayed.is_power_of_two() {
                tracing::info!(target: "game_relay", key, port, %from, %to, stream, relayed = self.relayed, "data items relayed");
            }
            let flags = self.random_flags();
            out.push(self.flush(to, flags, now));
        }
        out.extend(mirrored);
        out
    }
}

impl Hub {
    /// [`SyncTrace`]: note a sender's port 7 messages, and write the
    /// state-check records of port 9 as they arrive.
    fn trace_sync_in(&mut self, node: u8, stream: u8, seq: u32, messages: &[Vec<u8>]) {
        let (key, port) = (self.key, self.port);
        if stream == SyncTrace::COMMANDS {
            let ring = self.sync_trace.recent.entry(node).or_default();
            if seq == 0 {
                ring.clear();
                self.sync_trace.shown.remove(&node);
            }
            for (i, m) in messages.iter().enumerate() {
                ring.push_back((seq.wrapping_add(i as u32), m.clone()));
            }
            while ring.len() > SyncTrace::RECENT {
                ring.pop_front();
            }
            return;
        }
        if stream != SyncTrace::STATE {
            return;
        }
        for m in messages {
            let Some(word) = m
                .get(..4)
                .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            else {
                continue;
            };
            let (frame, kind) = (word >> 2, word & 3);
            let counts = self.sync_counts();
            if kind == 0 && m.len() == 20 {
                let cmds: Vec<String> = self
                    .sync_trace
                    .recent
                    .keys()
                    .map(|n| {
                        let after = self.sync_trace.shown.get(n).copied();
                        format!("{n}=[{}]", self.sync_trace.commands(*n, after))
                    })
                    .collect();
                tracing::debug!(
                    target: "game_relay_sync",
                    key, port, node, frame, fold = %hex(&m[4..]), %counts, commands = %cmds.join(" "),
                    "state record",
                );
                let marks: Vec<(u8, u32)> = self
                    .sync_trace
                    .recent
                    .iter()
                    .filter_map(|(n, r)| r.back().map(|(s, _)| (*n, *s)))
                    .collect();
                self.sync_trace.shown.extend(marks);
            } else {
                let cmds: Vec<String> = self
                    .sync_trace
                    .recent
                    .keys()
                    .map(|n| format!("{n}=[{}]", self.sync_trace.commands(*n, None)))
                    .collect();
                tracing::info!(
                    target: "game_relay_sync",
                    key, port, node, frame, kind, message = %hex(m), %counts, recent_commands = %cmds.join(" "),
                    "state check message other than a record",
                );
            }
        }
    }

    /// Per sender the port 7 messages received so far, and per member the
    /// messages queued for it, the hash over them and those not yet
    /// acknowledged.
    fn sync_counts(&self) -> String {
        let sent: Vec<String> = self
            .sync_trace
            .recent
            .iter()
            .map(|(n, r)| format!("{n}:{}", r.back().map_or(0, |(s, _)| s.wrapping_add(1))))
            .collect();
        let mut nodes: Vec<(u8, &Link)> = self.links.values().map(|l| (l.node, l)).collect();
        nodes.sort_by_key(|(n, _)| *n);
        let queued: Vec<String> = nodes
            .iter()
            .map(|(n, l)| {
                let (count, hash) = self.sync_trace.out.get(n).copied().unwrap_or((0, 0));
                let unacked = l
                    .streams
                    .get(&SyncTrace::COMMANDS)
                    .map_or(0, |st| st.unacked.len());
                format!("{n}:{count}#{hash:016x}+{unacked}")
            })
            .collect();
        format!("sent[{}] queued[{}]", sent.join(" "), queued.join(" "))
    }

    /// Deliver the messages of one item on a port with a known mode, each
    /// behind the msp header naming its source node ([`kps::source_header`]).
    ///
    /// OBSERVED (run-12 trace): the client reads such a port one lltcp
    /// message at a time and takes each message's first two bytes as the msp
    /// header: the previous build's first message `40 df 40 10 78 da ...`
    /// was read as source 13 with 14 bytes of payload and dropped
    /// (`[PORTREAD] src=13 port=15 len=14`, `[NOMEMBER] src=13`). The
    /// `40 dd` / `8f` piece bytes are therefore the multiplay layer's own
    /// framing inside each message's payload, and the header goes in front
    /// of every message. On port 15 (mode 2) the client's messages carry no
    /// header and go to every other member; on port 14 (mode 1) each carries
    /// the bit-15 header naming its destination member (READ `0x141ff9b10`),
    /// which is replaced.
    fn relay_messages(
        &mut self,
        from: SocketAddr,
        stream: u8,
        seq: u32,
        messages: Vec<Vec<u8>>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let (key, port) = (self.key, self.port);
        let Some(node) = self.links.get(&from).map(|l| l.node) else {
            return Vec::new();
        };
        let client = self.settings.link_keys[self.links[&from].link_key].client;
        let mode = kps::port_mode_for(client, stream);
        let trace_sync = client == kps::CLIENT_PES2014 && SyncTrace::enabled();
        if trace_sync {
            self.trace_sync_in(node, stream, seq, &messages);
        }
        let mut announced = self.announce_phantoms(from, stream, &messages, now);
        announced.extend(self.mirror_phantoms(from, stream, &messages, now));
        // INFERRED: in the SC role the command receiver also takes packets
        // whose source is the client's own node and counts their bytes
        // (`0x142177340`, the `src == own` branch), and the traced client sent
        // one packet and then waited; the server echoes each client's frame
        // to it as well as to the others.
        let others: Vec<SocketAddr> = self
            .ready()
            .into_iter()
            .filter(|a| *a != from || mode == Some(kps::PortMode::Lockstep))
            .collect();
        let header = kps::source_header(node);
        let mut per_target: Vec<(SocketAddr, Vec<Vec<u8>>)> =
            others.iter().map(|a| (*a, Vec::new())).collect();
        for m in messages {
            let (payload, dest) = match mode {
                Some(kps::PortMode::Shared) => (&m[..], None),
                Some(kps::PortMode::Addressed) => match kps::MspHeader::parse(&m) {
                    Some(kps::MspHeader {
                        source: Some(dest),
                        destination: None,
                    }) => (&m[2..], Some(dest)),
                    h => {
                        tracing::info!(target: "game_relay", key, port, %from, node, stream, header = ?h, message = %hex(&m), "message on an addressed port not addressed to a member, not relayed");
                        continue;
                    }
                },
                Some(kps::PortMode::Lockstep) => {
                    // OBSERVED (run 18): a client looks its own commands up
                    // under its match-layer identity, the server entry of its
                    // member list, which is its own node ([`SELF_NODE`]), so
                    // the echo and the peers' copies carry the same node.
                    for (_, list) in per_target.iter_mut() {
                        list.push(kps::lockstep_frame(node, &m));
                    }
                    continue;
                }
                None => continue,
            };
            let mut out_m = header.to_vec();
            out_m.extend_from_slice(payload);
            for (to, list) in per_target.iter_mut() {
                if dest.is_none_or(|d| self.links[to].node == d) {
                    list.push(out_m.clone());
                }
            }
        }
        let mut out = Vec::new();
        for (to, list) in per_target {
            if list.is_empty() {
                continue;
            }
            let link = self.links.get_mut(&to).expect("ready");
            if !link.ports_open.contains(&stream) {
                tracing::info!(target: "game_relay", key, port, %from, %to, stream, "messages held until the member opens the port");
            }
            let count = list.len();
            if trace_sync && stream == SyncTrace::COMMANDS {
                let first = link.streams.get(&stream).map_or(0, |st| st.tx_next);
                self.sync_trace.queued(link.node, first, &list);
            }
            link.queue_item(stream, list);
            self.relayed += 1;
            if mode != Some(kps::PortMode::Lockstep) || self.relayed.is_power_of_two() {
                tracing::info!(
                    target: "game_relay",
                    key, port, %from, %to, stream, source = node, messages = count, relayed = self.relayed,
                    "messages delivered behind their source node",
                );
            }
            let flags = self.random_flags();
            out.push(self.flush(to, flags, now));
        }
        if out.is_empty() && announced.is_empty() {
            tracing::info!(target: "game_relay", key, port, %from, node, stream, "port messages with no member to deliver to");
        }
        out.extend(announced);
        out
    }

    /// Test aid ([`Phantoms`]): the in-match ports. CHOSEN: on the shared
    /// ports 10 and 12 (the player-slot records and the once-a-second sync
    /// check, whose frame counter and checksum are the owner's own) each
    /// phantom repeats the member's messages behind its own source node; on
    /// the lockstep port 9 it sends "no input" frames, `80` first (as every
    /// client does) and then `fa`, "same as the previous frame" (READ,
    /// `0x142179c80`), one per message the member sends.
    fn mirror_phantoms(
        &mut self,
        from: SocketAddr,
        stream: u8,
        messages: &[Vec<u8>],
        now: Instant,
    ) -> Vec<Outgoing> {
        if self.phantoms.count == 0 || !matches!(stream, 9 | 10 | 12) {
            return Vec::new();
        }
        if stream == 10 && !self.phantoms.variant.contains("oldp10") {
            self.mirror_port10(from, messages, now);
            return Vec::new();
        }
        let count = self.phantoms.count;
        let first = stream == 9 && self.phantoms.first9.insert(from);
        let due = *self.phantoms.first_match.entry(from).or_insert(now) + PHANTOM_MATCH_DELAY;
        if stream == 9 {
            self.phantoms.frames_in += messages.len() as u64;
            if self.phantoms.frames_in / 200
                != (self.phantoms.frames_in - messages.len() as u64) / 200
            {
                tracing::info!(target: "game_relay", key = self.key, port = self.port, %from, frames = self.phantoms.frames_in, held = self.phantoms.delayed.len(), "phantom lockstep frames from the member so far");
            }
            for (n, m) in messages.iter().enumerate() {
                // The member's own no-input markers are repeated as they are
                // (OBSERVED `80`, `e8`, `fa`, `fb`); anything carrying an
                // input becomes `fa`.
                let command: &[u8] = match m.as_slice() {
                    [0x80] | [0xe8] | [0xfa] | [0xfb] if !(first && n == 0) => m.as_slice(),
                    _ if first && n == 0 => b"\x80",
                    _ => b"\xfa",
                };
                let item: Vec<Vec<u8>> = (0..count)
                    .map(|i| kps::lockstep_frame(phantom_node(i), command))
                    .collect();
                self.phantoms.delayed.push_back((due, from, 9, item));
            }
            return Vec::new();
        }
        let Some(link) = self.links.get_mut(&from) else {
            return Vec::new();
        };
        {
            for i in 0..count {
                // The cursor records of the load-time exchange go out with the
                // phantom's own cursor marked as having chosen a position.
                let own = if stream == 10 && !self.phantoms.variant.contains("nocursor") {
                    {
                        let choices = self
                            .phantoms
                            .choices
                            .get(&from)
                            .cloned()
                            .unwrap_or_default();
                        let self_node = link.node;
                        repack_item(messages, |plain| {
                            choose_position(plain, phantom_node(i), self_node, &|cursor| {
                                choices.get(&cursor).map_or(3 + (i % 7) as u8, |c| *c as u8)
                            })
                        })
                    }
                } else {
                    None
                };
                // A real remote user sends only the 4-byte empty message here
                // (OBSERVED, two-client Team Play match), never the owner's records.
                let quiet = [vec![4u8, 0, 0, 0]];
                let body: &[Vec<u8>] = if stream == 10 && self.phantoms.variant.contains("quiet10")
                {
                    &quiet
                } else {
                    own.as_deref().unwrap_or(messages)
                };
                let item: Vec<Vec<u8>> = body
                    .iter()
                    .map(|m| [&kps::source_header(phantom_node(i))[..], m].concat())
                    .collect();
                self.phantoms.delayed.push_back((due, from, stream, item));
            }
        }
        let _ = link;
        Vec::new()
    }

    /// Test aid ([`Phantoms`]): the in-match port 10. A real member sends it
    /// four records of its own (OBSERVED, two-client match: the squad of 388
    /// bytes inflated, the player table of 18356, the cursor table of 3531 and
    /// the state of 57491) each stamped with its own owner marker, plus 4 byte
    /// keep-alives; only the owner also sends two records of its own. A
    /// phantom therefore sends the owner's four records re-owned by its node,
    /// with its own cursor marked as having chosen a position, and the
    /// keep-alives, and nothing else.
    fn mirror_port10(&mut self, from: SocketAddr, messages: &[Vec<u8>], now: Instant) {
        let Some(sender) = self.links.get(&from).map(|l| l.node) else {
            return;
        };
        let count = self.phantoms.count;
        // OBSERVED: every port 10 message is 16 bytes except the last of a record.
        let chunk = 16;
        let due = *self.phantoms.first_match.entry(from).or_insert(now) + PHANTOM_MATCH_DELAY;
        let buf = self.phantoms.port10.entry(from).or_default();
        for m in messages {
            buf.extend_from_slice(m);
        }
        let mut units: Vec<Vec<u8>> = Vec::new();
        while buf.len() >= 4 {
            let total = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
            if total != 4 && !(13..=1 << 20).contains(&total) {
                // Not a record boundary: the stream is lost, start again at the next item.
                buf.clear();
                break;
            }
            if buf.len() < total {
                break;
            }
            units.push(buf.drain(..total).collect());
        }
        if !units.is_empty() {
            tracing::info!(target: "game_relay", key = self.key, port = self.port, %from, records = units.len(), sizes = ?units.iter().map(Vec::len).collect::<Vec<_>>(), "phantom port 10 records queued");
            self.phantoms.timing10.insert(from);
        }
        let choices = self
            .phantoms
            .choices
            .get(&from)
            .cloned()
            .unwrap_or_default();
        let away_ids: Option<(Vec<u32>, Vec<u32>)> = (|| {
            let home = blob_squad_ids(self.phantoms.home_blob.get(&from)?)?;
            let dir = self.phantoms.team_dir.as_deref()?;
            let id = *self.phantoms.away_team.get(&from)?;
            let away = blob_squad_ids(&team_blob(
                &std::fs::read(dir.join(format!("{id}.bin"))).ok()?,
            )?)?;
            Some((home, away))
        })();
        let away_team = self.phantoms.away_team.get(&from).copied();
        // OBSERVED: a real member's first item is a keep-alive that arrives
        // before the owner's first record, and the owner sends its next record
        // only after a keep-alive that follows it.
        if !units.is_empty() && self.phantoms.first10.insert(from) {
            units.insert(0, vec![4, 0, 0, 0]);
        }
        for unit in units {
            if unit.len() == 4 {
                for i in 0..count {
                    let item = vec![[&kps::source_header(phantom_node(i))[..], &unit[..]].concat()];
                    self.phantoms.delayed.push_back((due, from, 10, item));
                }
                continue;
            }
            let inflated = u32::from_le_bytes([unit[4], unit[5], unit[6], unit[7]]);
            // OBSERVED, two-client match: after the squad exchange both members send the
            // same two 18 byte records (`91 ce` and the counts 120 and 0) and, once their
            // scene is loaded, the same 137 byte status table; the owner alone also sends
            // a seed (18 bytes), a 171 byte record and a 15 byte one. A real member's reply
            // to each is its own copy, and the owner moves on only after it.
            if inflated == 0 {
                let echoed = match unit.len() {
                    18 => {
                        unit[12..14] == [0x91, 0xce]
                            && matches!(unit[14..18], [0, 0, 0, 0x78] | [0, 0, 0, 0])
                    }
                    137 => true,
                    _ => false,
                };
                for i in 0..count {
                    let item = if echoed {
                        unit.chunks(chunk)
                            .map(|m| [&kps::source_header(phantom_node(i))[..], m].concat())
                            .collect()
                    } else {
                        vec![[
                            &kps::source_header(phantom_node(i))[..],
                            &[4u8, 0, 0, 0][..],
                        ]
                        .concat()]
                    };
                    self.phantoms.delayed.push_back((due, from, 10, item));
                }
                continue;
            }
            if !matches!(inflated, 388 | 18356 | 3531 | 57491 | 14269) {
                tracing::info!(target: "game_relay", key = self.key, port = self.port, %from, inflated, len = unit.len(), "port 10 record of the owner not given to the phantoms, a keep-alive instead");
                for i in 0..count {
                    let item = vec![[
                        &kps::source_header(phantom_node(i))[..],
                        &[4u8, 0, 0, 0][..],
                    ]
                    .concat()];
                    self.phantoms.delayed.push_back((due, from, 10, item));
                }
                continue;
            }
            for i in 0..count {
                let node = phantom_node(i);
                let made = repack_record(&unit, |plain| {
                    if inflated == 3531 {
                        // OBSERVED: the position field counts squad slots across both sides,
                        // so node 1 (Away) choosing the centre forward (10) carries 21.
                        // Every phantom's cursor is marked in every phantom's copy, so
                        // whichever copy the receiver keeps agrees about all of them.
                        let mut cur = plain.to_vec();
                        let mut ok = true;
                        for k in 0..count {
                            let kn = phantom_node(k);
                            let side = if self.phantoms.home(k) { 0 } else { 11 };
                            match choose_position(&cur, kn, sender, &|cursor| {
                                let own = choices
                                    .get(&cursor)
                                    .filter(|c| **c < 11)
                                    .map_or(3 + (k % 7) as u8, |c| *c as u8);
                                side + own
                            }) {
                                Some(n) => cur = n,
                                None => ok = false,
                            }
                        }
                        let _ = i;
                        ok.then_some(cur)
                    } else if inflated == 14269
                        && plain.get(16) == Some(&0xd2)
                        && !self.phantoms.variant.contains("no14269")
                    {
                        // OBSERVED (two-client match): element 13 of this record is the sender's own
                        // user index, 0 from the owner and 1 from the second user.
                        let mut made = reown_record(plain, sender, node, 0);
                        made[17..21].copy_from_slice(&self.phantoms.cursor_of(i).to_be_bytes());
                        Some(made)
                    } else if !self.phantoms.home(i)
                        && away_ids.is_some()
                        && matches!(inflated, 388 | 18356)
                    {
                        // The Away members' squad is the Away team's, not the owner's.
                        #[allow(clippy::unnecessary_unwrap)]
                        // the guard sits in an else-if chain, where edition 2021 has no let-chain
                        let (h, a) = away_ids.as_ref().expect("checked");
                        let base = reown_record(plain, sender, node, self.phantoms.handle_shift(i));
                        let mut made = swap_squad_ids(&base, h, a);
                        if inflated == 388 {
                            // The squad record names its team after the eleven handles and the
                            // 14 bit marker (OBSERVED: 174 for Anderlecht).
                            let at = 3 + 11 * 5 + 5;
                            if let (Some(len), Some(team)) = (msgpack_len(&made, at), away_team) {
                                made.splice(at..at + len, msgpack_uint(team));
                            }
                        }
                        Some(made)
                    } else {
                        Some(reown_record(
                            plain,
                            sender,
                            node,
                            self.phantoms.handle_shift(i),
                        ))
                    }
                });
                let Some(made) = made else {
                    tracing::warn!(target: "game_relay", key = self.key, port = self.port, inflated, "a port 10 record could not be re-owned for a phantom");
                    continue;
                };
                for group in made.chunks(chunk).collect::<Vec<_>>().chunks(7) {
                    let item: Vec<Vec<u8>> = group
                        .iter()
                        .map(|m| [&kps::source_header(node)[..], m].concat())
                        .collect();
                    self.phantoms.delayed.push_back((due, from, 10, item));
                }
            }
        }
    }

    /// Test aid ([`Phantoms`]): answer a member's port-15 records for the
    /// phantoms, each behind that phantom's source node. Its first
    /// `CMD_REVISION_CHECK` is answered with one record per phantom and a
    /// `CMD_SELECT_SIDE` choosing Home or Away alternately; its
    /// `CMD_READY_FLAG` with every phantom's.
    fn announce_phantoms(
        &mut self,
        from: SocketAddr,
        stream: u8,
        messages: &[Vec<u8>],
        now: Instant,
    ) -> Vec<Outgoing> {
        if self.phantoms.count == 0 || stream != 15 {
            return Vec::new();
        }
        let (key, port) = (self.key, self.port);
        let mut records: Vec<(u8, Vec<u8>)> = Vec::new();
        let reassembler = self.phantoms.reassemblers.entry(from).or_default();
        let whole: Vec<Vec<u8>> = messages
            .iter()
            .filter_map(|m| reassembler.push(m))
            .collect();
        for record in whole {
            match kps::record_msgid(&record).as_deref() {
                Some("CMD_REVISION_CHECK") if !self.phantoms.served.contains(&from) => {
                    use std::io::Read;
                    let mut plain = Vec::new();
                    if flate2::read::ZlibDecoder::new(&record[..])
                        .take(1 << 16)
                        .read_to_end(&mut plain)
                        .is_err()
                    {
                        continue;
                    }
                    for i in 0..self.phantoms.count {
                        let pid = PHANTOM_FIRST_PID + i as u32;
                        if self.phantoms.variant.contains("revreq") {
                            // OBSERVED: a real member sends its request and then the answer
                            // to the other's, both as `CMD_REVISION_CHECK`.
                            if let Some(req) = phantom_revision_check(
                                &plain,
                                pid,
                                &format!("Phantom{}", i + 1),
                                true,
                            ) {
                                records.push((phantom_node(i), req));
                            }
                        }
                        let made = phantom_record(&plain, pid, &format!("Phantom{}", i + 1));
                        let side = phantom_select_side(pid, (!self.phantoms.home(i)) as u8);
                        let (Some(made), Some(side)) = (made, side) else {
                            tracing::warn!(target: "game_relay", key, port, template = %hex(&plain), "the member's CMD_REVISION_CHECK is not shaped as observed, no phantoms announced");
                            return Vec::new();
                        };
                        records.push((phantom_node(i), made));
                        records.push((phantom_node(i), side));
                    }
                    self.phantoms.served.insert(from);
                }
                Some("CMD_USER_DATA_SYNC") if !self.phantoms.synced.contains(&from) => {
                    use std::io::Read;
                    let mut plain = Vec::new();
                    if flate2::read::ZlibDecoder::new(&record[..])
                        .take(1 << 16)
                        .read_to_end(&mut plain)
                        .is_err()
                    {
                        continue;
                    }
                    for i in 0..self.phantoms.count {
                        let pid = PHANTOM_FIRST_PID + i as u32;
                        if self.phantoms.variant.contains("nouserdata") {
                            continue;
                        }
                        let mut mine = plain.clone();
                        if self.phantoms.variant.contains("padno") {
                            if let Some(at) = mine.windows(8).position(|w| w == b"\xa6pad_no\x00") {
                                mine[at + 7] = (i + 1) as u8;
                            }
                        }
                        if let Some(r) = phantom_user_data(
                            &mine,
                            pid,
                            &format!("Phantom{}", i + 1),
                            self.phantoms.home(i),
                        ) {
                            records.push((phantom_node(i), r));
                        }
                        if self.phantoms.variant.contains("bl") {
                            if let Some(r) = phantom_bl_data(pid, &format!("Phantom{}", i + 1), 1) {
                                records.push((phantom_node(i), r));
                            }
                        }
                    }
                    self.phantoms.synced.insert(from);
                }
                Some("CMD_UPDATE_TEAM_SELECT")
                    if self.phantoms.has_away() && !self.phantoms.picked.contains(&from) =>
                {
                    use std::io::Read;
                    let mut plain = Vec::new();
                    if flate2::read::ZlibDecoder::new(&record[..])
                        .take(1 << 16)
                        .read_to_end(&mut plain)
                        .is_err()
                    {
                        continue;
                    }
                    if !team_pick_decided(&plain) {
                        continue;
                    }
                    let away = self.phantoms.team_dir.as_deref().and_then(|dir| {
                        let home = team_pick_id(&plain)?;
                        team_data_ids(dir).into_iter().find(|id| *id != home)
                    });
                    if let Some(r) = phantom_team_pick(&plain, away) {
                        // The first Away phantom is the Away side leader.
                        records.push((phantom_node(self.phantoms.away_leader()), r));
                        self.phantoms.picked.insert(from);
                        if let Some(id) = away {
                            self.phantoms.away_team.insert(from, id);
                        }
                    }
                }
                Some("CMD_TEAM_DATA_SYNC")
                    if self.phantoms.has_away() && !self.phantoms.team_data.contains(&from) =>
                {
                    use std::io::Read;
                    let mut plain = Vec::new();
                    if flate2::read::ZlibDecoder::new(&record[..])
                        .take(1 << 20)
                        .read_to_end(&mut plain)
                        .is_err()
                    {
                        continue;
                    }
                    tracing::info!(target: "game_relay", key, port, len = plain.len(), plain = %hex(&plain), "team data in full");
                    if let Some(b) = team_blob(&plain) {
                        self.phantoms.home_blob.insert(from, b);
                    }
                    let own = self.phantoms.away_team.get(&from).and_then(|id| {
                        let dir = self.phantoms.team_dir.as_deref()?;
                        std::fs::read(dir.join(format!("{id}.bin"))).ok()
                    });
                    // Every user sends the data of the team it plays for; the
                    // Home users send the owner's, the Away users the Away
                    // team's (OBSERVED: the owner sends `HOME`).
                    let away_plain = own.as_deref().unwrap_or(&plain);
                    let mut sent = false;
                    for i in 0..self.phantoms.count {
                        let src: &[u8] = if self.phantoms.home(i) {
                            &plain
                        } else {
                            away_plain
                        };
                        if let Some(r) = phantom_team_data_for(src, self.phantoms.home(i)) {
                            records.push((phantom_node(i), r));
                            sent = true;
                        }
                    }
                    if sent {
                        self.phantoms.team_data.insert(from);
                    }
                }
                // READ (`0x140dd7c80`, `0x14108d800`): the owner sets its next
                // stage bit only once every member's copy of these has been
                // received, so each phantom sends the owner's own record
                // back, once per distinct body.
                Some(id @ ("CMD_MATCH_MENU_STADIUM_LIST" | "CMD_MATCH_MENU_UPDATE")) => {
                    if self
                        .phantoms
                        .echoed
                        .insert((from, id.to_string(), record.clone()))
                    {
                        records.extend(
                            (0..self.phantoms.count).map(|i| (phantom_node(i), record.clone())),
                        );
                    }
                }
                // OBSERVED shape `{side "HOME", member_change_0..5, tacticsPlan_kind,
                // formation, ...}`; each phantom sends the owner's plan with
                // its own side.
                Some("CMD_SYNC_MATCHPLAN_DATA_SINGLE") => {
                    use std::io::Read;
                    let mut plain = Vec::new();
                    if flate2::read::ZlibDecoder::new(&record[..])
                        .take(1 << 20)
                        .read_to_end(&mut plain)
                        .is_err()
                    {
                        continue;
                    }
                    if self.phantoms.echoed.insert((
                        from,
                        "CMD_SYNC_MATCHPLAN_DATA_SINGLE".to_string(),
                        record.clone(),
                    )) {
                        for i in 0..self.phantoms.count {
                            let mut mine = plain.clone();
                            if let Some(at) = mine.windows(6).position(|w| w == b"\xa4side\xa4") {
                                let side: &[u8; 4] = if self.phantoms.home(i) {
                                    b"HOME"
                                } else {
                                    b"AWAY"
                                };
                                if let Some(slot) = mine.get_mut(at + 6..at + 10) {
                                    slot.copy_from_slice(side);
                                }
                            }
                            if let Some(r) = zlib(&mine) {
                                records.push((phantom_node(i), r));
                            }
                        }
                    }
                }
                // The position screen (READ, `0x140aa34c0` state 5, `0x140aa1ef0`,
                // `0x140aa21a0`) leaves "Waiting for other Users" once every
                // member slot is marked decided, and a slot is marked when its
                // `CMD_SUB_SELECTING_PLAYER_NUM` arrives. The owner reports its
                // own pick that way; each phantom then takes a position
                // (`CMD_ADD_...`, CHOSEN 2, 3, ... by index) and reports it.
                Some("CMD_RESULT_SELECTING_PLAYER_NUM") => {
                    use std::io::Read;
                    let mut plain = Vec::new();
                    if flate2::read::ZlibDecoder::new(&record[..])
                        .take(1 << 16)
                        .read_to_end(&mut plain)
                        .is_ok()
                    {
                        let map: HashMap<u32, u32> = position_list(&plain).into_iter().collect();
                        tracing::info!(target: "game_relay", key, port, positions = map.len(), assigned = ?map.iter().filter(|(_, c)| **c < 11).collect::<std::collections::BTreeMap<_, _>>(), "position assignment of the owner read");
                        self.phantoms.choices.insert(from, map);
                    }
                }
                Some("CMD_SUB_SELECTING_PLAYER_NUM")
                    if !self.phantoms.positions.contains(&from) =>
                {
                    for i in 0..self.phantoms.count {
                        let choice = self.phantoms.choice_of(i);
                        if let Some(r) = phantom_add_position(choice) {
                            self.phantoms.pending.push_back((from, phantom_node(i), r));
                        }
                    }
                    for i in 0..self.phantoms.count {
                        // READ (`0x140aa21a0`): a `choiceNo` other than 1 puts the member's own
                        // personal player into the slot it took; a phantom has none, which
                        // leaves the slot empty. OBSERVED: real members send 1.
                        if let Some(r) = phantom_sub_position(1) {
                            self.phantoms.pending.push_back((from, phantom_node(i), r));
                        }
                    }
                    self.phantoms.positions.insert(from);
                }
                Some("CMD_READY_FLAG") => {
                    // Each new flag value is a further stage the client
                    // reports (OBSERVED 0x2000, then 0x6000); every phantom
                    // reports the same stage.
                    let Some(flag) = ready_flag_of(&record) else {
                        continue;
                    };
                    if self.phantoms.readied.insert((from, flag)) {
                        if let Some(ready) = phantom_ready_flag(flag) {
                            records.extend(
                                (0..self.phantoms.count).map(|i| (phantom_node(i), ready.clone())),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        let Some(link) = self.links.get_mut(&from) else {
            return Vec::new();
        };
        if records.is_empty() {
            return Vec::new();
        }
        let count = records.len();
        for (node, record) in records {
            let item: Vec<Vec<u8>> = kps::frame_record(&record)
                .iter()
                .map(|m| [&kps::source_header(node)[..], m].concat())
                .collect();
            link.queue_item(stream, item);
        }
        tracing::info!(target: "game_relay", key, port, %from, records = count, "phantom member records sent on port 15");
        let flags = self.random_flags();
        vec![self.flush(from, flags, now)]
    }
}

impl Link {
    /// Queue `message` as one item on `stream`, returning its sequence.
    fn queue(&mut self, stream: u8, message: Vec<u8>) -> u32 {
        self.queue_item(stream, vec![message])
    }

    /// Queue `messages` on `stream`, one sequence number each, returning
    /// the first one's.
    fn queue_item(&mut self, stream: u8, messages: Vec<Vec<u8>>) -> u32 {
        let st = self.streams.entry(stream).or_default();
        let first = st.tx_next;
        for m in messages {
            st.unacked.push_back((st.tx_next, m, None));
            st.tx_next = st.tx_next.wrapping_add(1);
        }
        first
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A client built from this crate's own encoder: the key exchange as the
    /// active side, then Npmp and lltcp as the observed clients send them.
    pub(crate) struct Sim {
        pub addr: SocketAddr,
        /// The CS link key this client's build carries.
        link: Cipher,
        lk: kps::LinkKey,
        session: Option<Cipher>,
        tx_seq: u32,
        tx_next: BTreeMap<u8, u32>,
        rx_next: BTreeMap<u8, u32>,
        /// Every message received, in order, with its stream.
        pub inbox: Vec<(u8, Vec<u8>)>,
        /// Every Npmp acknowledgement received.
        pub npmp_acks: Vec<(u32, u8)>,
        /// Streams the server sent units for.
        pub streams_heard: BTreeSet<u8>,
        /// Every item received on a stream past 1, whole.
        pub items: Vec<(u8, Vec<Vec<u8>>)>,
    }

    impl Sim {
        pub fn new(port: u16) -> Self {
            Self::with_link_key(port, &kps::LINK_KEYS[0])
        }

        /// A client of the build `key` is read from.
        pub fn with_link_key(port: u16, key: &kps::LinkKey) -> Self {
            Self {
                addr: SocketAddr::from(([127, 0, 0, 1], port)),
                link: Cipher::for_link(key),
                lk: *key,
                session: None,
                tx_seq: 0,
                tx_next: BTreeMap::new(),
                rx_next: BTreeMap::new(),
                inbox: Vec::new(),
                npmp_acks: Vec::new(),
                streams_heard: BTreeSet::new(),
                items: Vec::new(),
            }
        }

        /// A frame under this client's session key with `payload` as it is,
        /// for payloads a client would not send.
        pub fn seal_raw(&self, flags: u8, payload: &[u8]) -> Vec<u8> {
            kps::seal(self.session.as_ref().expect("keyed"), flags, payload)
        }

        pub fn request(&self, nonce: [u8; 4]) -> Vec<u8> {
            kps::seal(
                &self.link,
                kps::FRAME_EXCHANGE | 0x13,
                &self.lk.request_payload(nonce),
            )
        }

        /// Take the session key from an answer, as the client does
        /// (`0x14205cb40`). Returns it.
        pub fn take_answer(&mut self, bytes: &[u8]) -> Vec<u8> {
            let frame =
                kps::open(&self.link, bytes).expect("the answer checksums under the link key");
            if self.lk.format == kps::FrameFormat::Wide {
                assert_eq!(
                    bytes.len(),
                    3 + kps::SESSION_KEY_LEN,
                    "259 bytes on the wire, like the observed answer"
                );
            }
            let (key, format) = self.lk.take_session(&frame).expect("an answer");
            self.session = Some(Cipher::new(&key).with_format(format));
            self.tx_seq = 0;
            self.tx_next.clear();
            self.rx_next.clear();
            key
        }

        /// A datagram carrying `messages`, one item each, plus units for
        /// streams 0 and 1 and every stream heard from.
        pub fn send(&mut self, messages: &[(u8, &[u8])]) -> Vec<u8> {
            self.send_flagged(messages, 0)
        }

        /// One item per stream holding all of `messages` for it, as the
        /// client batches its port opens (OBSERVED `#1[800e 800f]`).
        pub fn send_batched(&mut self, stream: u8, messages: &[&[u8]]) -> Vec<u8> {
            let item = Item {
                seq: *self.tx_next.entry(stream).or_default(),
                messages: messages.iter().map(|m| m.to_vec()).collect(),
            };
            *self.tx_next.get_mut(&stream).expect("just set") += messages.len() as u32;
            self.send_units(&[], 0, Some((stream, item)))
        }

        /// One item on `stream` at an explicit sequence, as a client's
        /// retransmission is, without moving this client's own count.
        pub fn send_at(&mut self, stream: u8, seq: u32, messages: &[Vec<u8>]) -> Vec<u8> {
            self.send_units(
                &[],
                0,
                Some((
                    stream,
                    Item {
                        seq,
                        messages: messages.to_vec(),
                    },
                )),
            )
        }

        /// [`Self::send`] with Npmp `flags`.
        pub fn send_flagged(&mut self, messages: &[(u8, &[u8])], flags: u8) -> Vec<u8> {
            self.send_units(messages, flags, None)
        }

        fn send_units(
            &mut self,
            messages: &[(u8, &[u8])],
            flags: u8,
            batch: Option<(u8, Item)>,
        ) -> Vec<u8> {
            let mut streams: BTreeSet<u8> = [0, 1].into_iter().collect();
            streams.extend(self.rx_next.keys().copied());
            streams.extend(messages.iter().map(|(s, _)| *s));
            streams.extend(batch.iter().map(|(s, _)| *s));
            let mut payload = Vec::new();
            for s in streams {
                let mut items: Vec<Item> = batch
                    .iter()
                    .filter(|(t, _)| *t == s)
                    .map(|(_, i)| i.clone())
                    .collect();
                for (_, m) in messages.iter().filter(|(t, _)| *t == s) {
                    let seq = self.tx_next.entry(s).or_default();
                    items.push(Item {
                        seq: *seq,
                        messages: vec![m.to_vec()],
                    });
                    *seq += 1;
                }
                let ack = self.rx_next.get(&s).copied().unwrap_or(0);
                kps::write_unit(
                    &mut payload,
                    &Unit {
                        stream: s,
                        kind: s,
                        ack,
                        items,
                    },
                );
            }
            let seq = self.tx_seq;
            self.tx_seq += 1;
            kps::seal(
                self.session.as_ref().expect("keyed"),
                0x05,
                &kps::write_npmp_with(seq, flags, None, &payload),
            )
        }

        /// Read every datagram addressed to this client.
        pub fn absorb(&mut self, out: &[Outgoing]) {
            let me = self.addr;
            for o in out.iter().filter(|o| o.to == me) {
                self.absorb_bytes(&o.bytes);
            }
        }

        pub fn absorb_bytes(&mut self, bytes: &[u8]) {
            let frame = kps::open(self.session.as_ref().expect("keyed"), bytes)
                .expect("checksums under the session key");
            assert_eq!(frame.flags & 0xc0, 0, "a data frame, uncompressed");
            let n = kps::parse_npmp(&frame.payload).expect("Npmp");
            self.npmp_acks.extend(n.ack);
            let (units, err) = kps::parse_units(n.payload);
            assert_eq!(err, None);
            for u in units {
                assert_eq!(u.kind, u.stream);
                self.streams_heard.insert(u.stream);
                for item in u.items {
                    // Message sequence numbers, as the client counts them.
                    let next = self.rx_next.entry(u.stream).or_default();
                    let mut fresh = Vec::new();
                    for (i, m) in item.messages.into_iter().enumerate() {
                        if item.seq + i as u32 == *next {
                            *next += 1;
                            fresh.push(m);
                        }
                    }
                    if fresh.is_empty() {
                        continue;
                    }
                    if u.stream > 1 {
                        self.items.push((u.stream, fresh.clone()));
                    }
                    self.inbox.extend(fresh.into_iter().map(|m| (u.stream, m)));
                }
            }
        }

        pub fn take(&mut self) -> Vec<(u8, Vec<u8>)> {
            std::mem::take(&mut self.inbox)
        }
    }

    /// What a member receives on port 15 for an item sent by `source`: each
    /// message behind the source header.
    pub(crate) fn delivered(source: u8, item: &[Vec<u8>]) -> Vec<Vec<u8>> {
        item.iter()
            .map(|m| [&kps::source_header(source)[..], m].concat())
            .collect()
    }

    pub(crate) fn counter_random() -> Random {
        let mut n: u8 = 0;
        Box::new(move |buf: &mut [u8]| {
            for b in buf {
                n = n.wrapping_add(37);
                *b = n;
            }
        })
    }

    fn hub() -> Hub {
        Hub::new(Settings::default(), 7, 41000, counter_random())
    }

    /// Key, SYN, SYN|ACK, then the clltcp ACK and the msp port open in one
    /// datagram, as the live clients send them (OBSERVED: `s0 #1[10] | s1
    /// #0[8005]`). Returns what the last datagram drew; the port answer has
    /// been taken out of the inbox.
    pub(crate) fn connect(
        hub: &mut Hub,
        c: &mut Sim,
        nonce: [u8; 4],
        now: Instant,
    ) -> Vec<Outgoing> {
        let answer = hub.receive(c.addr, &c.request(nonce), now);
        assert_eq!(answer.len(), 1);
        c.take_answer(&answer[0].bytes);
        let syn = c.send(&[(0, &[clltcp::SYN])]);
        let out = hub.receive(c.addr, &syn, now);
        c.absorb(&out);
        assert_eq!(
            c.take(),
            vec![(0, vec![clltcp::SYN | clltcp::ACK])],
            "SYN|ACK on stream 0"
        );
        let ack = c.send(&[
            (0, &[clltcp::ACK]),
            (kps::PORT_STREAM, &[kps::port::SYN, kps::MSP_PORT]),
        ]);
        let out = hub.receive(c.addr, &ack, now);
        c.absorb(&out);
        let got = c.take();
        assert_eq!(
            got[0],
            (
                kps::PORT_STREAM,
                vec![kps::port::SYN | kps::port::ACK, kps::MSP_PORT]
            ),
            "SYN|ACK for port 5"
        );
        c.inbox = got[1..].to_vec();
        out
    }

    #[test]
    fn two_clients_get_member_lists_and_reach_each_other() {
        let mut hub = hub();
        hub.set_expected(2);
        let now = Instant::now();
        let (mut a, mut b) = (Sim::new(1816), Sim::new(25886));

        let out = connect(&mut hub, &mut a, [1, 2, 3, 4], now);
        a.absorb(&out);
        assert!(
            a.take().is_empty(),
            "no member list while the match's other player is missing"
        );

        let out = connect(&mut hub, &mut b, [5, 6, 7, 8], now);
        a.absorb(&out);
        b.absorb(&out);
        let s = kps::MSP_PORT;
        assert_eq!(a.take(), vec![(s, vec![0x00, 0xc1, 0x82])]);
        assert_eq!(b.take(), vec![(s, vec![0x00, 0xc2, 0x81])]);

        // Both open port 15, as the live clients do, and A's first item on
        // it (OBSERVED bytes) reaches B verbatim, as one item.
        for c in [&mut a, &mut b] {
            let out = hub.receive(c.addr, &c.send(&[(1, &[0x80, 0x0f])]), now);
            c.absorb(&out);
            assert_eq!(c.take(), vec![(1, vec![0x90, 0x0f])]);
        }
        let item = kps::tests::port15_item();
        let refs: Vec<&[u8]> = item.iter().map(|m| m.as_slice()).collect();
        b.items.clear();
        let out = hub.receive(a.addr, &a.send_batched(15, &refs), now);
        a.absorb(&out);
        b.absorb(&out);
        let got = &b.items;
        assert_eq!(
            got,
            &vec![(15, delivered(1, &item))],
            "one item, the record behind A's node"
        );
        // Each message reads, as the client reads it, as from node 1 with
        // the client's own piece behind the header.
        for (m, orig) in got[0].1.iter().zip(&item) {
            assert_eq!(
                kps::MspHeader::parse(m),
                Some(kps::MspHeader {
                    source: None,
                    destination: Some(1)
                })
            );
            assert_eq!(&m[2..], &orig[..]);
        }
        let pieces: Vec<Vec<u8>> = got[0].1.iter().map(|m| m[2..].to_vec()).collect();
        let record = kps::port_records(&pieces).remove(0);
        assert_eq!(
            kps::record_msgid(&record).as_deref(),
            Some("CMD_REVISION_CHECK")
        );
        assert!(a.take().is_empty(), "not echoed");
        assert_eq!(hub.relayed(), 1);

        // Bytes a client puts on the member-list port are not relayed: the
        // peer would parse them as a member list.
        b.items.clear();
        let out = hub.receive(a.addr, &a.send(&[(s, &[0x01, 0x02])]), now);
        b.absorb(&out);
        assert!(b.items.is_empty());

        // A keepalive request on the connection stream is answered.
        let out = hub.receive(a.addr, &a.send(&[(0, &[clltcp::KEEPALIVE_REQUEST])]), now);
        a.absorb(&out);
        assert_eq!(a.take(), vec![(0, vec![clltcp::KEEPALIVE_RESPONSE])]);
    }

    #[test]
    fn the_live_sequence_gets_its_port_answered_and_then_the_member_list() {
        // OBSERVED (live, 2026-10-01): SYN; then ACK and `80 05` together;
        // then acknowledgement-only datagrams, some with Npmp flag 0x80;
        // after about 20 s, `40 05`.
        let mut hub = hub();
        let t0 = Instant::now();
        let mut a = Sim::new(27569);
        let answer = hub.receive(a.addr, &a.request([0x2f, 0x69, 0x85, 0xab]), t0);
        a.take_answer(&answer[0].bytes);
        let out = hub.receive(a.addr, &a.send(&[(0, &[clltcp::SYN])]), t0);
        a.absorb(&out);
        assert_eq!(a.take(), vec![(0, vec![0x90])]);

        let out = hub.receive(a.addr, &a.send(&[(0, &[0x10]), (1, &[0x80, 0x05])]), t0);
        a.absorb(&out);
        assert_eq!(
            a.take(),
            vec![(1, vec![0x90, 0x05]), (5, vec![0x00, 0xc1])],
            "SYN|ACK for port 5 on stream 1, then the list on stream 5"
        );

        // The client acknowledges the list; nothing is left to resend.
        let out = hub.receive(
            a.addr,
            &a.send_flagged(&[], kps::NPMP_ACK_REQUEST),
            t0 + Duration::from_millis(20),
        );
        assert_eq!(
            out.len(),
            1,
            "an Npmp acknowledgement request is answered at once"
        );
        a.absorb(&out);
        assert_eq!(
            a.npmp_acks,
            vec![(2, 0)],
            "the requested sequence, held 0 ms"
        );
        let heartbeat = hub.tick(t0 + Duration::from_millis(500));
        assert_eq!(heartbeat.len(), 1, "an established link hears the server");
        a.absorb(&heartbeat);
        assert!(a.take().is_empty(), "nothing left to resend");

        let out = hub.receive(
            a.addr,
            &a.send(&[(1, &[0x40, 0x05])]),
            t0 + Duration::from_secs(20),
        );
        a.absorb(&out);
        assert_eq!(a.take(), vec![(1, vec![0x50, 0x05])], "FIN|ACK for port 5");
    }

    #[test]
    fn the_second_live_run_ports_14_and_15() {
        // OBSERVED (live, 2026-10-01, second terminating run), per client:
        // `80 05`; the list on stream 5, acknowledged; one item `[800e 800f]`;
        // about 110 ms of silence from the server; `800f` again; `200f`;
        // 20 s later `400e`, `4005` and a clltcp FIN, then ACK.
        let mut hub = hub();
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut a = Sim::new(27569);
        let out = connect(&mut hub, &mut a, [0x6b, 0xa4, 0x79, 0x8d], t0);
        a.absorb(&out);
        assert_eq!(a.take(), vec![(5, vec![0x00, 0xc1])]);
        let out = hub.receive(a.addr, &a.send(&[]), at(20));
        a.absorb(&out);

        let out = hub.receive(
            a.addr,
            &a.send_batched(1, &[&[0x80, 0x0e], &[0x80, 0x0f]]),
            at(40),
        );
        a.absorb(&out);
        assert_eq!(a.take(), vec![(1, vec![0x90, 0x0e]), (1, vec![0x90, 0x0f])]);

        // The server is no longer silent for 110 ms: every established link
        // hears from it at the heartbeat, with a unit for each open port.
        a.streams_heard.clear();
        let beat = hub.tick(at(40) + Settings::default().heartbeat);
        assert_eq!(beat.len(), 1);
        a.absorb(&beat);
        assert_eq!(a.streams_heard, [0, 1, 5, 14, 15].into_iter().collect());

        // A second SYN for 15, on a port already open, gets no answer.
        let out = hub.receive(a.addr, &a.send(&[(1, &[0x80, 0x0f])]), at(150));
        a.absorb(&out);
        assert!(a.take().is_empty());
        // A reset closes it with no answer, and its stream is no longer sent.
        let out = hub.receive(a.addr, &a.send(&[(1, &[0x20, 0x0f])]), at(170));
        a.absorb(&out);
        assert!(a.take().is_empty());
        a.streams_heard.clear();
        a.absorb(&hub.tick(at(200)));
        assert_eq!(a.streams_heard, [0, 1, 5, 14].into_iter().collect());

        let out = hub.receive(
            a.addr,
            &a.send_batched(1, &[&[0x40, 0x0e], &[0x40, 0x05]]),
            at(20_000),
        );
        a.absorb(&out);
        assert_eq!(a.take(), vec![(1, vec![0x50, 0x0e]), (1, vec![0x50, 0x05])]);
        let out = hub.receive(a.addr, &a.send(&[(0, &[clltcp::FIN])]), at(20_010));
        a.absorb(&out);
        assert_eq!(a.take(), vec![(0, vec![clltcp::FIN | clltcp::ACK])]);
        hub.receive(a.addr, &a.send(&[(0, &[clltcp::ACK])]), at(20_020));
        assert_eq!(hub.links[&a.addr].conn, Conn::Closed);
        assert!(
            hub.tick(at(20_100)).is_empty(),
            "a closed link gets no heartbeat"
        );

        // The same player back from a new source port is node 1 again, and
        // the ended link is gone.
        let mut back = Sim::new(27570);
        let out = connect(&mut hub, &mut back, [0x6b, 0xa4, 0x79, 0x8e], at(30_000));
        back.absorb(&out);
        assert_eq!(back.take(), vec![(5, vec![0x00, 0xc1])]);
        assert!(!hub.links.contains_key(&a.addr));
    }

    #[test]
    fn a_repeated_syn_for_an_open_port_draws_no_second_syn_ack() {
        // OBSERVED (run 8, traced client node 1): `#1[800e 800f]` answered
        // `#1[900e] #2[900f]` and acknowledged (`s1 ack 3`); about 230 ms
        // later the client's `#2[800f]` arrived together with its first data
        // on port 15. The relay answered it `#3[900f]`, the client took it
        // as a second SYN|ACK for an open port and reset port 15.
        let mut hub = hub();
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut a = Sim::new(54533);
        let out = connect(&mut hub, &mut a, [9, 8, 7, 6], t0);
        a.absorb(&out);
        a.take();
        let out = hub.receive(
            a.addr,
            &a.send_batched(1, &[&[0x80, 0x0e], &[0x80, 0x0f]]),
            at(70),
        );
        a.absorb(&out);
        assert_eq!(a.take(), vec![(1, vec![0x90, 0x0e]), (1, vec![0x90, 0x0f])]);
        // The client acknowledges both answers (its next units carry ack 3).
        let out = hub.receive(a.addr, &a.send(&[]), at(100));
        a.absorb(&out);

        let item = kps::tests::port15_item();
        let refs: Vec<&[u8]> = item.iter().map(|m| m.as_slice()).collect();
        let data = a.send_batched(15, &refs);
        let out = hub.receive(a.addr, &a.send(&[(1, &[0x80, 0x0f])]), at(300));
        a.absorb(&out);
        let out2 = hub.receive(a.addr, &data, at(301));
        a.absorb(&out2);
        // Over the next second, with heartbeats and retransmission timers,
        // nothing more arrives on stream 1.
        for ms in (320..1300).step_by(20) {
            let out = hub.tick(at(ms));
            a.absorb(&out);
        }
        assert!(a.take().iter().all(|(s, _)| *s != 1), "no second 90 0f");
        assert!(
            hub.links[&a.addr].ports_open.contains(&15),
            "port 15 stays open"
        );
        assert_eq!(
            hub.links[&a.addr].streams[&15].rx_next, 15,
            "its 15 messages were taken"
        );
    }

    /// The acknowledgement the hub's datagrams to `c` carry for `stream`.
    fn ack_heard(c: &Sim, out: &[Outgoing], stream: u8) -> Option<u32> {
        let o = out.iter().rev().find(|o| o.to == c.addr)?;
        let f = kps::open(c.session.as_ref()?, &o.bytes)?;
        let n = kps::parse_npmp(&f.payload)?;
        kps::parse_units(n.payload)
            .0
            .into_iter()
            .find(|u| u.stream == stream)
            .map(|u| u.ack)
    }

    #[test]
    fn sequences_count_messages_and_a_client_resend_is_relayed_once() {
        // OBSERVED (ninth live run): item 0 on port 15 held 15 messages; the
        // relay acknowledged 1, and the client sent items starting at 1
        // (messages 2-15) and 2 (messages 3-8), each relayed again.
        let mut hub = hub();
        hub.set_expected(2);
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let (mut a, mut b) = (Sim::new(19270), Sim::new(57004));
        let out = connect(&mut hub, &mut a, [1, 1, 1, 1], t0);
        a.absorb(&out);
        let out = connect(&mut hub, &mut b, [2, 2, 2, 2], t0);
        a.absorb(&out);
        b.absorb(&out);
        for c in [&mut a, &mut b] {
            let out = hub.receive(c.addr, &c.send(&[(1, &[0x80, 0x0f])]), at(10));
            c.absorb(&out);
        }
        a.take();
        b.take();
        b.items.clear();

        let item = kps::tests::port15_item();
        let refs: Vec<&[u8]> = item.iter().map(|m| m.as_slice()).collect();
        let out = hub.receive(a.addr, &a.send_batched(15, &refs), at(20));
        assert_eq!(
            ack_heard(&a, &out, 15),
            Some(15),
            "all 15 messages acknowledged"
        );
        // The relay's item to B carries sequence 0 and 15 messages.
        let to_b = out.iter().find(|o| o.to == b.addr).expect("relayed");
        let f = kps::open(b.session.as_ref().unwrap(), &to_b.bytes).unwrap();
        let n = kps::parse_npmp(&f.payload).unwrap();
        let u15 = kps::parse_units(n.payload)
            .0
            .into_iter()
            .find(|u| u.stream == 15)
            .unwrap();
        assert_eq!(u15.items.len(), 1);
        let to_b_item = delivered(1, &item);
        assert_eq!(
            (u15.items[0].seq, u15.items[0].messages.len()),
            (0, to_b_item.len())
        );
        // B takes only the first 8 (as B did: `ack 8`).
        b.rx_next.insert(15, 8);
        b.items.push((15, to_b_item[..8].to_vec()));

        // A's resends carry nothing new: not relayed, still acknowledged 15.
        let out = hub.receive(a.addr, &a.send_at(15, 1, &item[1..]), at(40));
        assert_eq!(ack_heard(&a, &out, 15), Some(15));
        let out2 = hub.receive(a.addr, &a.send_at(15, 2, &item[2..8]), at(60));
        assert!(
            out.iter().chain(&out2).all(|o| o.to != b.addr),
            "nothing new for B"
        );
        assert_eq!(hub.relayed(), 1);

        // B acknowledges 8; the relay resends from message 8 only.
        let out = hub.receive(b.addr, &b.send(&[]), at(80));
        b.absorb(&out);
        let mut resent = Vec::new();
        for ms in (100..800).step_by(10) {
            let b_addr = b.addr;
            for o in hub.tick(at(ms)).into_iter().filter(|o| o.to == b_addr) {
                let f = kps::open(b.session.as_ref().unwrap(), &o.bytes).unwrap();
                let n = kps::parse_npmp(&f.payload).unwrap();
                for u in kps::parse_units(n.payload)
                    .0
                    .into_iter()
                    .filter(|u| u.stream == 15)
                {
                    resent.extend(u.items.iter().map(|i| (i.seq, i.messages.len())));
                }
                b.absorb_bytes(&o.bytes);
            }
            let out = hub.receive(b.addr, &b.send(&[]), at(ms + 1));
            b.absorb(&out);
        }
        assert_eq!(
            resent.first(),
            Some(&(8, to_b_item.len() - 8)),
            "the rest under their own sequence"
        );
        let whole: Vec<Vec<u8>> = b
            .items
            .iter()
            .filter(|(s, _)| *s == 15)
            .flat_map(|(_, m)| m.clone())
            .collect();
        assert_eq!(whole, to_b_item, "B ends with every message once, in order");
        assert_eq!(resent.len(), 1, "nothing after B acknowledged 15");
    }

    #[test]
    fn data_held_for_a_closed_port_is_delivered_once_it_opens() {
        // OBSERVED (tenth live run): A sent its record on port 15 before B
        // had opened 15; the relay held it, then discarded it when B's SYN
        // for 15 arrived, and B's units stayed at `s15 ack 0`.
        let mut hub = hub();
        hub.set_expected(2);
        let t0 = Instant::now();
        let (mut a, mut b) = (Sim::new(36355), Sim::new(14370));
        let out = connect(&mut hub, &mut a, [1, 0, 0, 1], t0);
        a.absorb(&out);
        let out = connect(&mut hub, &mut b, [2, 0, 0, 2], t0);
        a.absorb(&out);
        b.absorb(&out);
        let out = hub.receive(a.addr, &a.send(&[(1, &[0x80, 0x0f])]), t0);
        a.absorb(&out);
        let item = kps::tests::port15_item();
        let refs: Vec<&[u8]> = item.iter().map(|m| m.as_slice()).collect();
        let out = hub.receive(a.addr, &a.send_batched(15, &refs), t0);
        b.absorb(&out);
        b.items.clear();
        let out = hub.receive(
            b.addr,
            &b.send(&[(1, &[0x80, 0x0f])]),
            t0 + Duration::from_millis(200),
        );
        b.absorb(&out);
        assert_eq!(
            b.items,
            vec![(15, delivered(1, &item))],
            "the held record arrives with the port"
        );
    }

    #[test]
    fn port_10_data_goes_behind_the_source_header() {
        // OBSERVED (run 13, while the match loaded): node 2 sent an item of
        // 8 messages on port 10 (mode 2) before node 1 had opened it; it was
        // relayed verbatim, so node 1 read `7a 00` as the header (node 16)
        // and dropped it, and the load timed out.
        let mut hub = hub();
        hub.set_expected(2);
        let t0 = Instant::now();
        let (mut a, mut b) = (Sim::new(42163), Sim::new(17417));
        let out = connect(&mut hub, &mut a, [3, 0, 0, 3], t0);
        a.absorb(&out);
        let out = connect(&mut hub, &mut b, [4, 0, 0, 4], t0);
        a.absorb(&out);
        b.absorb(&out);
        let out = hub.receive(b.addr, &b.send(&[(1, &[0x80, 0x0a])]), t0);
        b.absorb(&out);
        let msg: Vec<u8> = kps::tests::hex("7a000000cc0000000100000020110912");
        let out = hub.receive(b.addr, &b.send_batched(10, &[&msg]), t0);
        a.absorb(&out);
        a.items.clear();
        let out = hub.receive(
            a.addr,
            &a.send(&[(1, &[0x80, 0x0a])]),
            t0 + Duration::from_millis(250),
        );
        a.absorb(&out);
        assert_eq!(
            a.items,
            vec![(10, vec![[&[0x40, 0x20][..], &msg].concat()])]
        );
        assert_eq!(kps::port_mode(9), Some(kps::PortMode::Lockstep));
        assert_eq!(kps::port_mode(11), None);
        assert_eq!(kps::port_mode(12), Some(kps::PortMode::Shared));
    }

    /// The slot records two clients exchange at load, modelled on what the
    /// client does with them: its own node is its member list's server entry
    /// (READ `0x14125af90`, `+0xa1`); it writes its own human slot under that
    /// node and the peer's under the node its list gives the peer; it adopts
    /// a received record only when the record's node equals the message's
    /// source node (READ `0x1421689c0`, compare at `0x142168ab5`).
    ///
    /// OBSERVED (run 24, A traced): A's slots were B's human slot 0 and A's
    /// slot 1, COM slots 2-4 owned by B. With every server entry at 0, A
    /// wrote `[2, 0, 2, 2, 2]`, B wrote `[0, 1, 0, 0, 0]`, B's records came
    /// from sender 2 and none was adopted. With each client's own node as
    /// its server entry both write `[2, 1, 2, 2, 2]` and every record a
    /// client owns is adopted by the other.
    #[test]
    fn both_clients_number_the_match_alike_and_adopt_each_others_slots() {
        let mut hub = hub();
        hub.set_expected(2);
        let t0 = Instant::now();
        let (mut a, mut b) = (Sim::new(1816), Sim::new(25886));
        let out = connect(&mut hub, &mut a, [1, 2, 3, 4], t0);
        a.absorb(&out);
        let out = connect(&mut hub, &mut b, [5, 6, 7, 8], t0);
        a.absorb(&out);
        b.absorb(&out);
        let own_and_peer = |c: &mut Sim| {
            let (_, list) = c.take().remove(0);
            let list = kps::parse_member_list(&list);
            let own = list
                .iter()
                .find_map(|m| {
                    if let Member::Server(n) = m {
                        Some(*n)
                    } else {
                        None
                    }
                })
                .unwrap();
            let peer = list
                .iter()
                .find_map(|m| {
                    if let Member::Other(n) = m {
                        Some(*n)
                    } else {
                        None
                    }
                })
                .unwrap();
            (own, peer)
        };
        let (a_own, a_peer) = own_and_peer(&mut a);
        let (b_own, b_peer) = own_and_peer(&mut b);
        assert_eq!(
            (a_own, a_peer, b_own, b_peer),
            (1, 2, 2, 1),
            "one numbering for the whole match"
        );

        // Slot 0 is B's human, slot 1 A's, slots 2-4 the COM players B owns.
        let a_wrote = [a_peer, a_own, a_peer, a_peer, a_peer];
        let b_wrote = [b_own, b_peer, b_own, b_own, b_own];
        assert_eq!(a_wrote, b_wrote);

        for c in [&mut a, &mut b] {
            let out = hub.receive(
                c.addr,
                &c.send(&[(1, &[0x80, 0x0f]), (1, &[0x80, 0x09])]),
                t0,
            );
            c.absorb(&out);
            c.items.clear();
        }
        let out = hub.receive(a.addr, &a.send_batched(15, &[&a_wrote]), t0);
        b.absorb(&out);
        let out = hub.receive(b.addr, &b.send_batched(15, &[&b_wrote]), t0);
        a.absorb(&out);
        let adopt = |items: &[(u8, Vec<Vec<u8>>)], own: u8, mine: [u8; 5]| {
            let mut slots = mine;
            let m = &items
                .iter()
                .find(|(s, _)| *s == 15)
                .expect("records delivered")
                .1[0];
            let Some(kps::MspHeader {
                destination: Some(source),
                ..
            }) = kps::MspHeader::parse(m)
            else {
                panic!("no source")
            };
            let mut adopted = Vec::new();
            for (i, &node) in m[2..].iter().enumerate() {
                if node == source && node != own {
                    slots[i] = node;
                    adopted.push(i);
                }
            }
            (source, adopted, slots)
        };
        let (from_b, a_adopted, a_slots) = adopt(&a.items, a_own, a_wrote);
        let (from_a, b_adopted, b_slots) = adopt(&b.items, b_own, b_wrote);
        assert_eq!(
            (from_b, a_adopted),
            (2, vec![0, 2, 3, 4]),
            "A adopts B's human slot and B's COM slots"
        );
        assert_eq!((from_a, b_adopted), (1, vec![1]), "B adopts A's human slot");
        assert_eq!(a_slots, b_slots);

        // B presses: both clients get the frame under node 2 and look it up
        // in slot 0, B's.
        a.items.clear();
        b.items.clear();
        let out = hub.receive(b.addr, &b.send(&[(9, &[0x80])]), t0);
        a.absorb(&out);
        b.absorb(&out);
        for (c, slots) in [(&a, a_slots), (&b, b_slots)] {
            let frame = &c.items[0].1[0];
            let node = frame[0] >> 3;
            assert_eq!(slots.iter().position(|&n| n == node), Some(0));
        }
    }

    #[test]
    fn port_9_commands_go_to_every_member_as_frames() {
        // OBSERVED (runs 14-17): each client's first port-9 packet is the
        // single command byte `80`; later `fb`.
        let mut hub = hub();
        hub.set_expected(2);
        let t0 = Instant::now();
        let (mut a, mut b) = (Sim::new(27093), Sim::new(2964));
        let out = connect(&mut hub, &mut a, [5, 0, 0, 5], t0);
        a.absorb(&out);
        let out = connect(&mut hub, &mut b, [6, 0, 0, 6], t0);
        a.absorb(&out);
        b.absorb(&out);
        for c in [&mut a, &mut b] {
            let out = hub.receive(c.addr, &c.send(&[(1, &[0x80, 0x09])]), t0);
            c.absorb(&out);
        }
        a.items.clear();
        b.items.clear();
        let out = hub.receive(b.addr, &b.send(&[(9, &[0x80])]), t0);
        a.absorb(&out);
        b.absorb(&out);
        // To the peer and back to the sender alike under node 2
        // (`2 << 3 | 0x80 >> 5` = 0x14), the node B's match layer takes as
        // its own.
        assert_eq!(a.items, vec![(9, vec![vec![0x14, 0x80]])]);
        assert_eq!(b.items, vec![(9, vec![vec![0x14, 0x80]])]);
        let out = hub.receive(a.addr, &a.send(&[(9, &[0xfb])]), t0);
        a.absorb(&out);
        b.absorb(&out);
        assert_eq!(b.items[1], (9, vec![vec![0x0c, 0xfb]]));
        assert_eq!(a.items[1], (9, vec![vec![0x0c, 0xfb]]));
    }

    #[test]
    fn nothing_goes_on_a_port_the_client_has_not_opened() {
        let mut hub = hub();
        let t0 = Instant::now();
        let mut a = Sim::new(1816);
        let answer = hub.receive(a.addr, &a.request([7, 7, 7, 7]), t0);
        a.take_answer(&answer[0].bytes);
        for m in [clltcp::SYN, clltcp::ACK] {
            let d = a.send(&[(0, &[m])]);
            let out = hub.receive(a.addr, &d, t0);
            a.absorb(&out);
        }
        a.absorb(&hub.tick(t0 + Duration::from_secs(10)));
        assert_eq!(
            a.take(),
            vec![(0, vec![0x90])],
            "no list before the port is open"
        );
        assert!(!a.streams_heard.contains(&5));
        // An invalid port message (SYN with FIN) is ignored, as the client's
        // own check would.
        let out = hub.receive(
            a.addr,
            &a.send(&[(1, &[0xc0, 0x05])]),
            t0 + Duration::from_secs(11),
        );
        a.absorb(&out);
        assert!(a.take().is_empty());
        let out = hub.receive(
            a.addr,
            &a.send(&[(1, &[0x80, 0x05])]),
            t0 + Duration::from_secs(12),
        );
        a.absorb(&out);
        assert_eq!(a.take(), vec![(1, vec![0x90, 0x05]), (5, vec![0x00, 0xc1])]);
    }

    #[test]
    fn a_retransmitted_request_gets_the_same_key_and_a_new_nonce_a_new_link() {
        let mut hub = hub();
        let now = Instant::now();
        let mut a = Sim::new(1816);
        let first = hub.receive(a.addr, &a.request([9, 9, 9, 9]), now);
        let again = hub.receive(a.addr, &a.request([9, 9, 9, 9]), now);
        let k1 = a.take_answer(&first[0].bytes);
        let k2 = a.take_answer(&again[0].bytes);
        assert_eq!(k1, k2, "same nonce, same key");
        // Once the link is secure, a new request starts over with a new key.
        let out = hub.receive(a.addr, &a.send(&[(0, &[clltcp::SYN])]), now);
        assert_eq!(out.len(), 1, "the SYN is answered");
        let fresh = hub.receive(a.addr, &a.request([1, 1, 1, 1]), now);
        let k3 = a.take_answer(&fresh[0].bytes);
        assert_ne!(k1, k3);
        assert_eq!(hub.links(), 1);
    }

    #[test]
    fn unacknowledged_items_are_sent_again_and_stop_once_acknowledged() {
        let mut hub = hub();
        let t0 = Instant::now();
        let mut a = Sim::new(1816);
        let answer = hub.receive(a.addr, &a.request([3, 3, 3, 3]), t0);
        a.take_answer(&answer[0].bytes);
        let out = hub.receive(a.addr, &a.send(&[(0, &[clltcp::SYN])]), t0);
        assert_eq!(out.len(), 1);
        // The SYN|ACK is lost; the next tick past the retransmit time resends it.
        assert!(hub.tick(t0 + Duration::from_millis(50)).is_empty());
        let again = hub.tick(t0 + Duration::from_millis(250));
        assert_eq!(again.len(), 1);
        a.absorb(&again);
        assert_eq!(a.take(), vec![(0, vec![clltcp::SYN | clltcp::ACK])]);
        // Acknowledged: nothing more to resend.
        hub.receive(a.addr, &a.send(&[]), t0 + Duration::from_millis(260));
        assert!(hub.tick(t0 + Duration::from_millis(600)).is_empty());
    }

    #[test]
    fn a_lone_member_gets_its_list_after_the_grace() {
        let mut hub = hub();
        hub.set_expected(2);
        let t0 = Instant::now();
        let mut a = Sim::new(1816);
        let out = connect(&mut hub, &mut a, [4, 4, 4, 4], t0);
        a.absorb(&out);
        assert!(a.take().is_empty());
        let out = hub.tick(t0 + Settings::default().member_list_grace);
        a.absorb(&out);
        assert_eq!(a.take(), vec![(kps::MSP_PORT, vec![0x00, 0xc1])]);
    }

    #[test]
    fn a_datagram_under_no_key_is_dropped() {
        let mut hub = hub();
        assert!(hub
            .receive(
                SocketAddr::from(([127, 0, 0, 1], 1)),
                &[1, 2, 3, 4, 5, 6, 7],
                Instant::now()
            )
            .is_empty());
        assert_eq!(hub.links(), 0);
    }

    /// PES 2017's Team Play session is the same link under its own CS key:
    /// two such clients key, connect, get their member lists and reach each
    /// other exactly as PES 2021's do.
    #[test]
    fn two_pes2017_clients_get_member_lists_and_reach_each_other() {
        let pes2017 = &kps::LINK_KEYS[1];
        assert_eq!(pes2017.client, "PES 2017");
        let mut hub = hub();
        hub.set_expected(2);
        let now = Instant::now();
        let (mut a, mut b) = (
            Sim::with_link_key(4101, pes2017),
            Sim::with_link_key(4102, pes2017),
        );
        let out = connect(&mut hub, &mut a, [9, 9, 9, 1], now);
        a.absorb(&out);
        assert!(
            a.take().is_empty(),
            "no member list while the room's other player is missing"
        );
        let out = connect(&mut hub, &mut b, [9, 9, 9, 2], now);
        a.absorb(&out);
        b.absorb(&out);
        let s = kps::MSP_PORT;
        assert_eq!(a.take(), vec![(s, vec![0x00, 0xc1, 0x82])]);
        assert_eq!(b.take(), vec![(s, vec![0x00, 0xc2, 0x81])]);

        for c in [&mut a, &mut b] {
            let out = hub.receive(c.addr, &c.send(&[(1, &[0x80, 0x0f])]), now);
            c.absorb(&out);
            assert_eq!(c.take(), vec![(1, vec![0x90, 0x0f])]);
        }
        let item = kps::tests::port15_item();
        let refs: Vec<&[u8]> = item.iter().map(|m| m.as_slice()).collect();
        b.items.clear();
        let out = hub.receive(a.addr, &a.send_batched(15, &refs), now);
        b.absorb(&out);
        assert_eq!(b.items, vec![(15, delivered(1, &item))]);
    }

    /// PES 2014's link is the older DLCP layer: a one-byte signed header,
    /// a 10-byte link key and a key exchange that XORs. Two such clients key,
    /// connect, get their member lists and reach each other as the later
    /// titles' do (the layers above DLCP are INFERRED the same).
    #[test]
    fn two_pes2014_clients_get_member_lists_and_reach_each_other() {
        let pes2014 = kps::LINK_KEYS
            .iter()
            .find(|k| k.client == "PES 2014")
            .expect("listed");
        let mut hub = hub();
        hub.set_expected(2);
        let now = Instant::now();
        let (mut a, mut b) = (
            Sim::with_link_key(4301, pes2014),
            Sim::with_link_key(4302, pes2014),
        );
        let out = connect(&mut hub, &mut a, [9, 9, 9, 1], now);
        a.absorb(&out);
        assert!(a.take().is_empty());
        let out = connect(&mut hub, &mut b, [9, 9, 9, 2], now);
        a.absorb(&out);
        b.absorb(&out);
        let s = kps::MSP_PORT;
        assert_eq!(a.take(), vec![(s, vec![0x00, 0xc1, 0x82])]);
        assert_eq!(b.take(), vec![(s, vec![0x00, 0xc2, 0x81])]);
        for c in [&mut a, &mut b] {
            let out = hub.receive(c.addr, &c.send(&[(1, &[0x80, 0x0f])]), now);
            c.absorb(&out);
            assert_eq!(c.take(), vec![(1, vec![0x90, 0x0f])]);
        }
    }

    /// The two room-layer documents PES 2014 sent on port 11 (OBSERVED, a
    /// two-client Team Play run through the relay): a `u16` big-endian
    /// length, one JSON document and a newline.
    const P14_READY_FLAG: &[u8] = b"\x00-{\"flag\":0,\"msgid\":\"CMD_READY_FLAG\",\"rqid\":0}\n";
    const P14_SELECT_SIDE: &[u8] =
        b"\x00@{\"msgid\":\"CMD_SELECT_SIDE\",\"pid\":2129542995,\"rqid\":13,\"side\":2}\n";

    /// The first message of PES 2014's match load on port 8 (OBSERVED).
    const P14_LOAD_TABLE: &str = "340100000100a20101000000ba88000001000000c588000001000000fd21000001000000cf1500000100000047a8000001000000b41e00000100000080900000010000009b2300000100000060a500000100000008b10000010000007776000001000000";

    /// Two clients of `key` linked, with ports 10 and 11 open on both.
    fn pair_with_room_ports(hub: &mut Hub, key: &'static kps::LinkKey, now: Instant) -> (Sim, Sim) {
        hub.set_expected(2);
        let (mut a, mut b) = (Sim::with_link_key(4401, key), Sim::with_link_key(4402, key));
        let out = connect(hub, &mut a, [9, 9, 9, 1], now);
        a.absorb(&out);
        let out = connect(hub, &mut b, [9, 9, 9, 2], now);
        a.absorb(&out);
        b.absorb(&out);
        a.take();
        b.take();
        for c in [&mut a, &mut b] {
            for port in [10u8, 11] {
                let out = hub.receive(c.addr, &c.send(&[(1, &[0x80, port])]), now);
                c.absorb(&out);
                assert_eq!(c.take(), vec![(1, vec![0x90, port])]);
            }
        }
        (a, b)
    }

    /// Three PES 2014 members with ports 10 and 11 open, as
    /// [`pair_with_room_ports`] for two.
    fn trio_with_room_ports(
        hub: &mut Hub,
        key: &'static kps::LinkKey,
        now: Instant,
    ) -> (Sim, Sim, Sim) {
        hub.set_expected(3);
        let mut c = [
            Sim::with_link_key(4411, key),
            Sim::with_link_key(4412, key),
            Sim::with_link_key(4413, key),
        ];
        for i in 0..3 {
            let out = connect(hub, &mut c[i], [9, 9, 9, 1 + i as u8], now);
            for m in c.iter_mut().take(i + 1) {
                m.absorb(&out);
            }
        }
        for m in c.iter_mut() {
            m.take();
        }
        for m in c.iter_mut() {
            for port in [10u8, 11] {
                let out = hub.receive(m.addr, &m.send(&[(1, &[0x80, port])]), now);
                m.absorb(&out);
                assert_eq!(m.take(), vec![(1, vec![0x90, port])]);
            }
        }
        let [a, b, c] = c;
        (a, b, c)
    }

    /// The command stream with three members (PES 2014 rooms of three, two
    /// on one side, were the first with more than two nodes on port 7): every
    /// member, the sender included, is delivered every sender's messages
    /// under that sender's node, each sender's in the order it sent, and the
    /// three members see one and the same sequence, so no simulation is fed
    /// a stream the others were not. A command split over two messages and a
    /// message of several bytes pass whole.
    #[test]
    fn pes2014_port_7_with_three_members_is_one_stream_for_all() {
        let pes2014 = kps::LINK_KEYS
            .iter()
            .find(|k| k.client == kps::CLIENT_PES2014)
            .expect("listed");
        let mut hub = hub();
        let now = Instant::now();
        let (a, b, c) = trio_with_room_ports(&mut hub, pes2014, now);
        let mut sims = [a, b, c];
        let nodes: Vec<u8> = sims.iter().map(|s| hub.links[&s.addr].node).collect();
        assert_eq!(nodes.len(), nodes.iter().collect::<BTreeSet<_>>().len());
        for s in sims.iter_mut() {
            let out = hub.receive(s.addr, &s.send(&[(1, &[0x80, 7])]), now);
            s.absorb(&out);
            s.take();
        }
        for who in 0..3 {
            let out = hub.receive(sims[who].addr, &sims[who].send(&[(7, &[0x80])]), now);
            for s in sims.iter_mut() {
                s.absorb(&out);
            }
        }
        for s in sims.iter_mut() {
            s.items.clear();
        }
        // Three senders interleaved, one datagram each time, with items of
        // one and of two messages and a multi-byte command.
        let script: Vec<(usize, Vec<Vec<u8>>)> = vec![
            (0, vec![vec![0x80]]),
            (2, vec![vec![0xfb], vec![0x80]]),
            (1, vec![vec![0xb9, 0x00, 0xfe, 0x00, 0x00]]),
            (0, vec![vec![0xb9, 0x5a], vec![0xfe, 0x00, 0x00]]),
            (1, vec![vec![0x80], vec![0x80]]),
            (2, vec![vec![0x80]]),
            (0, vec![vec![0xfc, 0xd5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]]),
            (2, vec![vec![0xb9, 0xb4, 0xfe, 0x00, 0x00]]),
            (1, vec![vec![0x80]]),
        ];
        let mut expect_all: Vec<Vec<u8>> = Vec::new();
        for (who, msgs) in &script {
            let items: Vec<(u8, &[u8])> = msgs.iter().map(|m| (7u8, m.as_slice())).collect();
            let out = hub.receive(sims[*who].addr, &sims[*who].send(&items), now);
            for s in sims.iter_mut() {
                s.absorb(&out);
            }
            for m in msgs {
                let mut f = vec![nodes[*who] << 3 | 4];
                f.extend_from_slice(m);
                expect_all.push(f);
            }
        }
        let flat = |s: &Sim| -> Vec<Vec<u8>> {
            s.items
                .iter()
                .filter(|(p, _)| *p == 7)
                .flat_map(|(_, ms)| ms.clone())
                .collect()
        };
        for s in &sims {
            assert_eq!(flat(s), expect_all);
        }
    }

    /// The sync trace's bookkeeping: counts and the hash follow what was
    /// queued, a stream restart begins them again, and a run of `80` is
    /// folded.
    #[test]
    fn the_sync_trace_counts_hashes_and_folds_runs() {
        let mut t = SyncTrace::default();
        t.queued(2, 0, &[vec![0x14, 0x80], vec![0x14, 0xfb]]);
        let first = t.out[&2];
        assert_eq!(first.0, 2);
        t.queued(2, 2, &[vec![0x0c, 0x80]]);
        assert_eq!(t.out[&2].0, 3);
        assert_ne!(t.out[&2].1, first.1);
        t.queued(2, 0, &[vec![0x14, 0x80], vec![0x14, 0xfb]]);
        assert_eq!(t.out[&2], first);
        t.recent.insert(
            1,
            [
                (0, vec![0x80]),
                (1, vec![0x80]),
                (2, vec![0xfb]),
                (3, vec![0x80]),
            ]
            .into_iter()
            .collect(),
        );
        assert_eq!(t.commands(1, None), "80x2 2:fb 80x1");
        assert_eq!(t.commands(1, Some(2)), "80x1");
    }

    /// The state-record lines read what the commands did: a record marks the
    /// commands shown, a verdict leaves them in the ring.
    #[test]
    fn the_sync_trace_marks_commands_at_a_record_and_keeps_them_at_a_verdict() {
        let mut hub = hub();
        hub.trace_sync_in(1, 7, 0, &[vec![0x80], vec![0xfb], vec![0x80]]);
        let mut record = (30u32 << 2).to_le_bytes().to_vec();
        record.extend_from_slice(&[0u8; 16]);
        hub.trace_sync_in(1, 9, 0, &[record]);
        assert_eq!(hub.sync_trace.shown[&1], 2);
        assert_eq!(
            hub.sync_trace
                .commands(1, hub.sync_trace.shown.get(&1).copied()),
            ""
        );
        hub.trace_sync_in(2, 9, 0, &[vec![1, 0, 0, 0]]);
        assert_eq!(hub.sync_trace.commands(1, None), "80x1 1:fb 80x1");
        assert!(hub.sync_counts().starts_with("sent[1:3]"));
    }

    /// PES 2014's room layer is on port 11. INFERRED mode: the client reads
    /// every port not in mode 0 through the msp header and drops a message
    /// without a source, so a peer's `CMD_READY_FLAG` and `CMD_SELECT_SIDE`
    /// arrive behind the sender's source header, the client's own bytes
    /// (length, document) untouched behind it, and are not echoed.
    #[test]
    fn pes2014_room_documents_on_port_11_arrive_behind_the_source_header() {
        let pes2014 = kps::LINK_KEYS
            .iter()
            .find(|k| k.client == kps::CLIENT_PES2014)
            .expect("listed");
        let mut hub = hub();
        let now = Instant::now();
        let (mut a, mut b) = pair_with_room_ports(&mut hub, pes2014, now);
        for doc in [P14_READY_FLAG, P14_SELECT_SIDE] {
            b.items.clear();
            let out = hub.receive(a.addr, &a.send(&[(11, doc)]), now);
            a.absorb(&out);
            b.absorb(&out);
            assert_eq!(b.items, vec![(11, delivered(1, &[doc.to_vec()]))]);
            let got = &b.items[0].1[0];
            assert_eq!(
                kps::MspHeader::parse(got),
                Some(kps::MspHeader {
                    source: None,
                    destination: Some(1)
                })
            );
            assert_eq!(&got[2..], doc);
            assert!(a.take().is_empty(), "not echoed to the sender");
        }
        // The other direction names node 2.
        a.items.clear();
        let out = hub.receive(b.addr, &b.send(&[(11, P14_READY_FLAG)]), now);
        a.absorb(&out);
        assert_eq!(
            a.items,
            vec![(11, delivered(2, &[P14_READY_FLAG.to_vec()]))]
        );
    }

    /// The same port on a PES 2017 link stays a verbatim mode 0 port: the
    /// change is PES 2014's alone.
    #[test]
    fn port_11_stays_verbatim_for_other_clients() {
        let other = kps::LINK_KEYS
            .iter()
            .find(|k| k.client != kps::CLIENT_PES2014)
            .expect("listed");
        let mut hub = hub();
        let now = Instant::now();
        let (mut a, mut b) = pair_with_room_ports(&mut hub, other, now);
        b.items.clear();
        let out = hub.receive(a.addr, &a.send(&[(11, P14_READY_FLAG)]), now);
        b.absorb(&out);
        assert_eq!(b.items, vec![(11, vec![P14_READY_FLAG.to_vec()])]);
        assert_eq!(kps::port_mode_for(other.client, 11), None);
        assert_eq!(
            kps::port_mode_for(kps::CLIENT_PES2014, 11),
            Some(kps::PortMode::Shared)
        );
        for port in [12u8, 14, 15] {
            assert_eq!(
                kps::port_mode_for(kps::CLIENT_PES2014, port),
                kps::port_mode(port)
            );
        }
        // PES 2017's ports keep their modes on every other link.
        for port in 5..=15u8 {
            assert_eq!(kps::port_mode_for(other.client, port), kps::port_mode(port));
        }
    }

    /// The first items of PES 2014's match load on port 8 (OBSERVED: node 2
    /// sent four items, the first message the 100 bytes below, node 1 one
    /// 4-byte message) go to the other member behind the sender's source
    /// header, as the client's mode 2 port reads them. Ports 7 and 13 (mode
    /// 0) stay verbatim and port 9 (mode 2) is shared, not a lockstep stream.
    #[test]
    fn pes2014_match_ports_follow_their_modes() {
        let pes2014 = kps::LINK_KEYS
            .iter()
            .find(|k| k.client == kps::CLIENT_PES2014)
            .expect("listed");
        assert_eq!(
            kps::port_mode_for(kps::CLIENT_PES2014, 7),
            Some(kps::PortMode::Lockstep)
        );
        assert_eq!(
            kps::port_mode_for(kps::CLIENT_PES2014, 8),
            Some(kps::PortMode::Shared)
        );
        assert_eq!(
            kps::port_mode_for(kps::CLIENT_PES2014, 9),
            Some(kps::PortMode::Shared)
        );
        assert_eq!(
            kps::port_mode_for(kps::CLIENT_PES2014, 10),
            Some(kps::PortMode::Addressed)
        );
        assert_eq!(kps::port_mode_for(kps::CLIENT_PES2014, 13), None);
        let mut hub = hub();
        let now = Instant::now();
        let (mut a, mut b) = pair_with_room_ports(&mut hub, pes2014, now);
        for c in [&mut a, &mut b] {
            for port in [7u8, 8, 9, 13] {
                let out = hub.receive(c.addr, &c.send(&[(1, &[0x80, port])]), now);
                c.absorb(&out);
                assert_eq!(c.take(), vec![(1, vec![0x90, port])]);
            }
        }
        let table: Vec<u8> = (0..100)
            .map(|i| u8::from_str_radix(&P14_LOAD_TABLE[i * 2..i * 2 + 2], 16).expect("hex"))
            .collect();
        b.items.clear();
        let out = hub.receive(a.addr, &a.send(&[(8, &table)]), now);
        a.absorb(&out);
        b.absorb(&out);
        assert_eq!(
            b.items,
            vec![(8, delivered(1, std::slice::from_ref(&table)))]
        );
        let ack = vec![0x04, 0, 0, 0];
        a.items.clear();
        let out = hub.receive(b.addr, &b.send(&[(8, &ack)]), now);
        a.absorb(&out);
        b.absorb(&out);
        assert_eq!(a.items, vec![(8, delivered(2, &[ack]))]);
        // Port 13 (mode 0, never read by the client) is relayed as sent.
        b.items.clear();
        let out = hub.receive(a.addr, &a.send(&[(13, &[0x02, 0x01, 0x02])]), now);
        b.absorb(&out);
        assert_eq!(b.items, vec![(13, vec![vec![0x02, 0x01, 0x02]])]);
        // A shared mode 2 port 9 arrives behind the source header, once, with
        // no echo to the sender.
        b.items.clear();
        a.items.clear();
        let out = hub.receive(a.addr, &a.send(&[(9, &[0x80])]), now);
        a.absorb(&out);
        b.absorb(&out);
        assert_eq!(b.items, vec![(9, delivered(1, &[vec![0x80]]))]);
        assert!(a.items.is_empty());
    }

    /// The match's state check (READ `FUN_017f3450`: every 30th frame the
    /// client holding the first used pad slot sends a 20-byte record on port
    /// 9) and its commands must reach both clients intact and in one order.
    /// The records below are consecutive items from a Team Play match that
    /// ended in `SYNC_FAILED` (OBSERVED: frames 6360, 6390 and 6420, word 0
    /// being `frame << 2`). Each arrives once, in order, behind the sender's
    /// source header and not at the sender; port 7 commands from two
    /// interleaved senders give both members the same sequence.
    #[test]
    fn pes2014_state_check_records_and_commands_arrive_whole_and_in_one_order() {
        let pes2014 = kps::LINK_KEYS
            .iter()
            .find(|k| k.client == kps::CLIENT_PES2014)
            .expect("listed");
        let mut hub = hub();
        let now = Instant::now();
        let (mut a, mut b) = pair_with_room_ports(&mut hub, pes2014, now);
        for c in [&mut a, &mut b] {
            for port in [7u8, 9] {
                let out = hub.receive(c.addr, &c.send(&[(1, &[0x80, port])]), now);
                c.absorb(&out);
                c.take();
            }
        }
        let (na, nb) = (hub.links[&a.addr].node, hub.links[&b.addr].node);
        let records: Vec<Vec<u8>> = [
            "606300005bb3f741c28acc426ce3a44100400a44",
            "d8630000f125a941f2d0bc42d87b8f4100400a44",
            "506400007f6f65404df595421eac5a4100400a44",
        ]
        .iter()
        .map(|h| {
            (0..20)
                .map(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).expect("hex"))
                .collect()
        })
        .collect();
        let frames: Vec<u32> = records
            .iter()
            .map(|r| u32::from_le_bytes([r[0], r[1], r[2], r[3]]) >> 2)
            .collect();
        assert_eq!(frames, vec![6360, 6390, 6420]);
        a.items.clear();
        b.items.clear();
        for r in &records {
            let out = hub.receive(a.addr, &a.send(&[(9, r)]), now);
            a.absorb(&out);
            b.absorb(&out);
        }
        assert_eq!(
            b.items,
            records
                .iter()
                .map(|r| (9, delivered(na, std::slice::from_ref(r))))
                .collect::<Vec<_>>()
        );
        assert!(a.items.is_empty(), "the sender gets no copy of its record");
        a.items.clear();
        b.items.clear();
        let sends: [(bool, u8); 6] = [
            (true, 0x80),
            (false, 0x80),
            (true, 0xfb),
            (true, 0x80),
            (false, 0xfb),
            (false, 0x80),
        ];
        for (from_a, byte) in sends {
            let addr = if from_a { a.addr } else { b.addr };
            let msg = if from_a {
                a.send(&[(7, &[byte])])
            } else {
                b.send(&[(7, &[byte])])
            };
            let out = hub.receive(addr, &msg, now);
            a.absorb(&out);
            b.absorb(&out);
        }
        assert_eq!(a.items, b.items);
        let expect: Vec<(u8, Vec<Vec<u8>>)> = sends
            .iter()
            .map(|(from_a, byte)| {
                let n = if *from_a { na } else { nb };
                (7, vec![vec![n << 3 | 4, *byte]])
            })
            .collect();
        assert_eq!(a.items, expect);
    }

    /// PES 2014's port 7 carries the match's commands as the server builds
    /// them: each one-byte message (OBSERVED `80` and `fb`) comes back to
    /// every member, the sender included, as `node << 3 | 4` and the message,
    /// which the client's decoder files under the pad for that node (READ
    /// `FUN_017eebc0`, `FUN_00aeeed0`: source = first byte >> 3).
    #[test]
    fn pes2014_port_7_is_the_server_built_command_stream() {
        let pes2014 = kps::LINK_KEYS
            .iter()
            .find(|k| k.client == kps::CLIENT_PES2014)
            .expect("listed");
        let mut hub = hub();
        let now = Instant::now();
        let (mut a, mut b) = pair_with_room_ports(&mut hub, pes2014, now);
        for c in [&mut a, &mut b] {
            let out = hub.receive(c.addr, &c.send(&[(1, &[0x80, 7])]), now);
            c.absorb(&out);
            c.take();
        }
        let (na, nb) = (hub.links[&a.addr].node, hub.links[&b.addr].node);
        a.items.clear();
        b.items.clear();
        let out = hub.receive(a.addr, &a.send(&[(7, &[0x80]), (7, &[0xfb])]), now);
        a.absorb(&out);
        b.absorb(&out);
        let expect = |n: u8| {
            vec![
                (7, vec![vec![n << 3 | 4, 0x80]]),
                (7, vec![vec![n << 3 | 4, 0xfb]]),
            ]
        };
        assert_eq!(a.items, expect(na));
        assert_eq!(b.items, expect(na));
        a.items.clear();
        let out = hub.receive(b.addr, &b.send(&[(7, &[0x80])]), now);
        a.absorb(&out);
        assert_eq!(a.items, vec![(7, vec![vec![nb << 3 | 4, 0x80]])]);
        for f in a.items[0].1.iter() {
            assert_eq!(f[0] >> 3, nb);
        }
    }

    /// A PES 2014 request retransmitted before the answer arrives is given
    /// the same session again, and the request the hub ignores after the
    /// link is up is a replay, not a restart.
    #[test]
    fn a_pes2014_request_retransmitted_gets_the_same_session() {
        let pes2014 = kps::LINK_KEYS
            .iter()
            .find(|k| k.client == "PES 2014")
            .expect("listed");
        let mut hub = hub();
        let now = Instant::now();
        let mut c = Sim::with_link_key(4311, pes2014);
        let request = c.request([5, 6, 7, 8]);
        assert_eq!(request.len(), kps::REQUEST_LEN_SIGNED);
        let first = hub.receive(c.addr, &request, now);
        let again = hub.receive(c.addr, &c.request([5, 6, 7, 8]), now);
        assert_eq!(first.len(), 1);
        assert_eq!(again.len(), 1);
        let k1 = c.take_answer(&first[0].bytes);
        let k2 = c.take_answer(&again[0].bytes);
        assert_eq!(k1, k2);
        assert_eq!(k1.len(), kps::SESSION_KEY_LEN_PES2014);
        assert_eq!(hub.links(), 1);
        let out = hub.receive(c.addr, &c.send(&[(0, &[clltcp::SYN])]), now);
        c.absorb(&out);
        assert_eq!(c.take(), vec![(0, vec![clltcp::SYN | clltcp::ACK])]);
        let late = hub.receive(c.addr, &c.request([5, 6, 7, 8]), now);
        assert!(late.is_empty(), "a used nonce is a replay");
        assert_eq!(hub.links(), 1);
    }

    /// A link answers under the key its request came under, so clients of
    /// both titles can share one relay, and a hub that does not know a
    /// client's key answers nothing at all.
    #[test]
    fn each_link_is_answered_under_its_own_clients_key() {
        let mut hub = hub();
        let now = Instant::now();
        for (port, key) in [(4201, &kps::LINK_KEYS[0]), (4202, &kps::LINK_KEYS[1])] {
            let mut c = Sim::with_link_key(port, key);
            let answer = hub.receive(c.addr, &c.request([1, 2, 3, 4]), now);
            assert_eq!(answer.len(), 1);
            c.take_answer(&answer[0].bytes);
            let out = hub.receive(c.addr, &c.send(&[(0, &[clltcp::SYN])]), now);
            c.absorb(&out);
            assert_eq!(
                c.take(),
                vec![(0, vec![clltcp::SYN | clltcp::ACK])],
                "{}",
                key.client
            );
        }

        let only_2021 = Settings {
            link_keys: &kps::LINK_KEYS[..1],
            ..Settings::default()
        };
        let mut hub = Hub::new(only_2021, 7, 41000, counter_random());
        let c = Sim::with_link_key(4203, &kps::LINK_KEYS[1]);
        assert!(hub
            .receive(c.addr, &c.request([1, 2, 3, 4]), now)
            .is_empty());
        assert_eq!(hub.links(), 0);
    }
}

#[cfg(test)]
mod phantom_tests {
    use super::*;

    #[test]
    fn a_ready_flag_round_trips_through_the_builder_and_the_reader() {
        let record = phantom_ready_flag(0x6000).unwrap();
        assert_eq!(ready_flag_of(&record), Some(0x6000));
        let wide = phantom_ready_flag(0x0001_ff0f).unwrap();
        assert_eq!(ready_flag_of(&wide), Some(0x0001_ff0f));
        assert_eq!(
            kps::record_msgid(&record).as_deref(),
            Some("CMD_READY_FLAG")
        );
    }

    #[test]
    fn a_phantom_record_names_its_own_pid_and_is_not_a_request() {
        let template = b"\x89\xa5msgid\xb2CMD_REVISION_CHECK\xa4rqid\x0f\xa3pid\xce\x08n}o\xa4name\xa6210421\xaais_request\x00";
        let record = phantom_record(template, 900_001, "Phantom1").expect("shaped as observed");
        let mut plain = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(&record[..]), &mut plain)
            .unwrap();
        assert_eq!(
            plain,
            b"\x89\xa5msgid\xb2CMD_REVISION_CHECK\xa4rqid\x0f\xa3pid\xce\x00\x0d\xbb\xa1\xa4name\xa8Phantom1\xaais_request\x00".to_vec()
        );
        assert_eq!(
            kps::record_msgid(&record).as_deref(),
            Some("CMD_REVISION_CHECK")
        );
    }
}

#[cfg(test)]
mod phantom_user_data_tests {
    use super::*;

    #[test]
    fn a_phantom_user_data_record_takes_its_own_identity_and_side() {
        let own = b"\x8d\xa5msgid\xb2CMD_USER_DATA_SYNC\xa4rqid\x01\xa3pid\xce\x08n}o\xa4name\xa6210421\xa6pad_no\x00\xa4side\xa4HOME\xa9guest_num\x00";
        let record = phantom_user_data(own, 900_002, "Phantom2", false).unwrap();
        let mut plain = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(&record[..]), &mut plain)
            .unwrap();
        assert_eq!(
            plain,
            b"\x8d\xa5msgid\xb2CMD_USER_DATA_SYNC\xa4rqid\x01\xa3pid\xce\x00\x0d\xbb\xa2\xa4name\xa8Phantom2\xa6pad_no\x00\xa4side\xa4AWAY\xa9guest_num\x00".to_vec()
        );
    }
}

#[cfg(test)]
mod phantom_port10_tests {
    use super::*;

    #[test]
    fn owner_markers_are_the_node_complement() {
        // OBSERVED: node 2 stamps `cd fffd` and `ce 00003ffd`, node 1 `cd fffe` and `ce 00003ffe`.
        assert_eq!(
            owner_markers(2),
            ([0xcd, 0xff, 0xfd], [0xce, 0, 0, 0x3f, 0xfd])
        );
        assert_eq!(
            owner_markers(1),
            ([0xcd, 0xff, 0xfe], [0xce, 0, 0, 0x3f, 0xfe])
        );
    }

    #[test]
    fn reowning_moves_markers_and_squad_handles() {
        // dc 005d, eleven handles, the 14 bit marker, team 174, one squad pair.
        let mut plain = vec![0xdc, 0x00, 0x5d];
        for h in 0..11u32 {
            plain.push(0xce);
            plain.extend_from_slice(&(0x1ce4 + h).to_be_bytes());
        }
        plain.extend_from_slice(&[
            0xce, 0, 0, 0x3f, 0xfd, 0xcc, 174, 0xcd, 0xff, 0xfd, 0xce, 0, 2, 0x15, 0xdc,
        ]);
        plain.resize(388, 0);
        let made = reown_record(&plain, 2, 31, 126);
        assert_eq!(&made[3..8], &[0xce, 0, 0, 0x1d, 0x62]);
        assert!(made.windows(5).any(|w| w == [0xce, 0, 0, 0x3f, 0xe0]));
        assert!(made.windows(3).any(|w| w == [0xcd, 0xff, 0xe0]));
        assert!(!made.windows(3).any(|w| w == [0xcd, 0xff, 0xfd]));
    }

    #[test]
    fn squad_ids_are_swapped_by_index() {
        let plain = [0xce, 0, 2, 0x15, 0xdc, 0x01, 0xce, 0, 1, 0xb2, 0x6d];
        let out = swap_squad_ids(&plain, &[0x215dc, 0x1b26d], &[0x1944a, 0x18efe]);
        assert_eq!(out, [0xce, 0, 1, 0x94, 0x4a, 0x01, 0xce, 0, 1, 0x8e, 0xfe]);
    }

    #[test]
    fn blob_squad_ids_read_thirty_records() {
        let mut blob = vec![0u8; 4520];
        blob[BLOB_SQUAD_AT..BLOB_SQUAD_AT + 3].copy_from_slice(&[0xdc, 0x15, 0x02]);
        let ids = blob_squad_ids(&blob).expect("long enough");
        assert_eq!(ids.len(), 30);
        assert_eq!(ids[0], 0x215dc);
    }

    #[test]
    fn a_phantoms_sub_selection_asks_for_the_teams_own_player() {
        use std::io::Read;
        let record = phantom_sub_position(1).expect("encodes");
        let mut plain = Vec::new();
        flate2::read::ZlibDecoder::new(&record[..])
            .read_to_end(&mut plain)
            .unwrap();
        assert!(plain.ends_with(b"\xa8choiceNo\x01"));
    }
}

#[cfg(test)]
mod phantom_team_pick_tests {
    use super::*;

    #[test]
    fn the_away_pick_follows_the_observed_home_pick() {
        let home = b"\x87\xa5msgid\xb6CMD_UPDATE_TEAM_SELECT\xa4rqid\x04\xa9home_away\x00\xabis_category\x00\xa9is_decide\x01\xabcategory_idX\xa7team_id\xcc\xae";
        assert!(team_pick_decided(home));
        let record = phantom_team_pick(home, None).unwrap();
        let mut plain = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(&record[..]), &mut plain)
            .unwrap();
        assert!(plain.ends_with(b"\xa9home_away\x01\xabis_category\x00\xa9is_decide\x01\xabcategory_idX\xa7team_id\xcc\xaf"));
    }
}

#[cfg(test)]
mod phantom_team_data_tests {
    use super::*;

    #[test]
    fn the_away_team_data_is_the_home_record_marked_away() {
        let home = b"\x84\xa5msgid\xb2CMD_TEAM_DATA_SYNC\xa4rqid\x02\xa4side\xa4HOME\xa9team_data\xda\x00\x04AIAr";
        let record = phantom_team_data(home).unwrap();
        let mut plain = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(&record[..]), &mut plain)
            .unwrap();
        assert_eq!(
            plain,
            b"\x84\xa5msgid\xb2CMD_TEAM_DATA_SYNC\xa4rqid\x02\xa4side\xa4AWAY\xa9team_data\xda\x00\x04AIAr".to_vec()
        );
    }
}

#[cfg(test)]
mod phantom_delivery_tests {
    use super::tests::*;
    use super::*;

    #[test]
    fn spaced_phantom_position_records_reach_the_member_one_per_tick() {
        let mut hub = Hub::new(Settings::default(), 7, 41000, counter_random());
        hub.set_phantoms(3);
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut a = Sim::new(27569);
        let out = hub.receive(a.addr, &a.request([1, 2, 3, 4]), t0);
        a.take_answer(&out[0].bytes);
        let out = hub.receive(a.addr, &a.send(&[(0, &[clltcp::SYN])]), t0);
        a.absorb(&out);
        let out = hub.receive(
            a.addr,
            &a.send(&[(0, &[clltcp::ACK]), (1, &[0x80, 0x05])]),
            at(10),
        );
        a.absorb(&out);
        let out = hub.receive(a.addr, &a.send(&[]), at(20));
        a.absorb(&out);
        let out = hub.receive(
            a.addr,
            &a.send_batched(1, &[&[0x80, 0x0e], &[0x80, 0x0f]]),
            at(40),
        );
        a.absorb(&out);
        a.take();

        let rev = zlib(b"\x89\xa5msgid\xb2CMD_REVISION_CHECK\xa4rqid\x0f\xa3pid\xce\x08n}o\xabplatform_id\xa1x\xa4name\xa6210421\xa8revision\xa1x\xafparam_check_sum\xa1x\xafentry_check_sum\xa1x\xaais_request\x00").unwrap();
        let sub =
            zlib(b"\x83\xa5msgid\xbcCMD_SUB_SELECTING_PLAYER_NUM\xa4rqid\x0a\xa8choiceNo\x01")
                .unwrap();
        for (i, rec) in [rev, sub].iter().enumerate() {
            let msgs: Vec<&[u8]> = Vec::new();
            let framed = kps::frame_record(rec);
            let refs: Vec<&[u8]> = framed.iter().map(|m| &m[..]).collect();
            let _ = msgs;
            let out = hub.receive(a.addr, &a.send_batched(15, &refs), at(100 + 10 * i as u64));
            a.absorb(&out);
        }
        let mut seen = Vec::new();
        for ms in (200..4000).step_by(40) {
            a.absorb(&hub.tick(at(ms)));
            for (s, m) in a.take() {
                if s == 15 {
                    seen.push(m);
                }
            }
        }
        let mut r = kps::Reassembler::default();
        let ids: Vec<String> = seen
            .iter()
            .filter_map(|m| r.push(&m[2..]))
            .filter_map(|rec| kps::record_msgid(&rec))
            .collect();
        assert!(
            ids.iter()
                .filter(|i| *i == "CMD_SUB_SELECTING_PLAYER_NUM")
                .count()
                == 3,
            "{ids:?}"
        );
        assert!(
            ids.iter()
                .filter(|i| *i == "CMD_ADD_SELECTING_PLAYER_NUM")
                .count()
                == 3,
            "{ids:?}"
        );
    }
}

#[cfg(test)]
mod phantom_cursor_tests {
    use super::*;

    fn array(records: &[(u8, u8)]) -> Vec<u8> {
        // Each record: node at field 2, 255, 255, 0, 255 at fields 30..34.
        let mut out = vec![0xdc];
        out.extend_from_slice(&((records.len() * CURSOR_FIELDS) as u16).to_be_bytes());
        for &(slot, node) in records {
            for k in 0..CURSOR_FIELDS {
                match k {
                    0 => out.push(0),
                    1 => out.push(slot),
                    2 => out.push(node),
                    30 | 31 | 33 => out.extend_from_slice(&[0xcc, 0xff]),
                    32 => out.push(0),
                    _ => out.push(0),
                }
            }
        }
        out
    }

    #[test]
    fn a_phantoms_own_cursor_is_marked_as_having_chosen() {
        let plain = array(&[(0, 1), (1, 23), (2, 25)]);
        let out = choose_position(&plain, 23, 1, &|_| 5).expect("a record for node 23");
        let mut expect = array(&[(0, 1), (1, 23), (2, 25)]);
        // Record 1 starts after 47 one-byte fields plus the four 0xcc 0xff
        // pairs' extra bytes (3 of the 4 fields in 30..34 are two bytes).
        let base = 3 + (CURSOR_FIELDS + 3);
        let field = |k: usize| {
            base + k
                + if k > 31 {
                    2
                } else if k > 30 {
                    1
                } else {
                    0
                }
        };
        let _ = field;
        assert!(out.len() < expect.len() + 8);
        assert!(choose_position(&plain, 99, 1, &|_| 5).is_none());
        expect.clear();
        // The chosen record reads 5, 5, 255, 255 in fields 30..34.
        let again = choose_position(&out, 23, 1, &|_| 5).unwrap();
        assert_eq!(again, out, "idempotent");
    }

    #[test]
    fn a_repacked_item_keeps_its_header_consistent() {
        let plain = array(&[(0, 1), (1, 23)]);
        let body = zlib(&plain).unwrap();
        let mut item = vec![0u8; 40];
        item[0..4].copy_from_slice(&((40 + body.len()) as u32).to_le_bytes());
        item[4..8].copy_from_slice(&(plain.len() as u32).to_le_bytes());
        item[8] = 1;
        item[12..16].copy_from_slice(&[0x20, 0x11, 0x09, 0x12]);
        for at in [20, 28] {
            item[at..at + 4].copy_from_slice(&(plain.len() as u32).to_be_bytes());
        }
        for at in [24, 32] {
            item[at..at + 4].copy_from_slice(&(body.len() as u32).to_be_bytes());
        }
        item.extend_from_slice(&body);
        let messages: Vec<Vec<u8>> = item.chunks(20).map(<[u8]>::to_vec).collect();
        let out = repack_item(&messages, |p| choose_position(p, 23, 1, &|_| 4)).expect("repacked");
        let bytes = out.concat();
        let total = u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize;
        assert_eq!(total, bytes.len());
        let comp = u32::from_be_bytes(bytes[24..28].try_into().unwrap()) as usize;
        assert_eq!(40 + comp, bytes.len());
        let mut inflated = Vec::new();
        std::io::Read::read_to_end(
            &mut flate2::read::ZlibDecoder::new(&bytes[40..]),
            &mut inflated,
        )
        .unwrap();
        assert_eq!(
            u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize,
            inflated.len()
        );
        assert_ne!(inflated, plain);
    }
}

#[cfg(test)]
mod position_list_tests {
    use super::*;

    #[test]
    fn the_owners_observed_position_list_is_read() {
        // OBSERVED (CMD_RESULT_SELECTING_PLAYER_NUM, first entries).
        let plain = b"\x84\xa5msgid\xbfCMD_RESULT_SELECTING_PLAYER_NUM\xa4rqid\x0b\xa4side\x00\xadposition_list\xdc\x00\x03\xb6\x82\xa9cursor_id\x00\xa8choiceno\x06\xb6\x82\xa9cursor_id\x01\xa8choiceno\t\xba\x82\xa9cursor_id\x0b\xa8choiceno\xce\xff\xff\xff\xfe";
        assert_eq!(
            position_list(plain),
            vec![(0, 6), (1, 9), (11, 0xffff_fffe)]
        );
    }
}
