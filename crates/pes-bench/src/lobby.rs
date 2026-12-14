//! The lobby workload: players that log in, sit in a lobby, and chat.
//!
//! A request/reply swarm (`main.rs`) says how fast the codec answers one
//! stateless command. A lobby is the near-quadratic path: every chat line is
//! delivered to everyone in it, so the World task's serialization and the
//! outbox fan-out show up here and nowhere else. Each player logs in over one
//! connection, creates a profile, enters the lobby, then sends a chat line
//! every `--chat-interval-ms` carrying a send timestamp; every delivery of
//! that line to any player (the sender included, when the server echoes it)
//! gives one latency sample.
//!
//! What it needs from the server: PES6 takes any token as a new account
//! (`auth.mode = "open"`, the default) and PES 2013 takes any `uname` without a
//! hash, which `pes-era-keyvalue/tests/konami_login.rs` shows for a deployment
//! with no Konami ID table bound to the name. Raise `[limits]
//! max_connections_per_ip`, since every player comes from one address.
//!
//! The PES6 sequence is the one `room_and_login_wire.rs` drives (READ from
//! the profile's parse arms): `0x3003` login, `0x3020` profile create, `0x3010`
//! profile list for the id, `0x3040` select, `0x4202` lobby select, `0x4400`
//! chat. PES 2013's is `MSG_REQAUTH`, `CMD_CREATE_PLAYER`,
//! `CMD_SET_CURRENTPLAYER`, `CMD_JOIN_BLOCK`, `CMD_SEND_TEXTCHAT`, with
//! `CMD_WATCH_TEXTCHAT` delivered (`bridge.rs`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pes_proto::{Decoder, Framing, KvMessage, LoginCipher, DEFAULT_MAX_BODY};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;

use crate::Histogram;

/// What the players of one run share.
pub struct Shared {
    pub started: Instant,
    /// Players that finished entering the lobby.
    pub held: AtomicU64,
    /// Players that failed to enter, or whose connection ended.
    pub failed: AtomicU64,
    pub dropped: AtomicU64,
    /// The World's id for the lobby to enter. Ids run across every title in
    /// the configuration's order, so with one title configured it is 1.
    pub lobby_id: String,
    pub chats_sent: AtomicU64,
    pub deliveries: AtomicU64,
    /// Time to enter the lobby, from connect.
    pub entry: Histogram,
    /// Send to delivery of a chat line.
    pub chat: Histogram,
    /// Samples are kept only while this is set, so warm-up and ramp-down do
    /// not count.
    pub counting: std::sync::atomic::AtomicBool,
    /// Microseconds since `started` at which counting began. A line sent
    /// before it (lobby history replayed to a new arrival, or a line from the
    /// warm-up) is not a sample.
    pub window_start: AtomicU64,
    /// Under `--workload match`: pairs of players play matches in a room
    /// instead of chatting.
    pub match_mode: bool,
    /// Seconds one match lasts, from start to the final whistle.
    pub match_secs: f64,
    /// Rooms are created one at a time under this lock so the World's room
    /// ids (sequential from 1, INFERRED and checked by the join reply) can be
    /// computed instead of read from the lobby's room list.
    pub room_gate: tokio::sync::Mutex<i32>,
    /// Pair number to the room its host made.
    pub rooms: std::sync::Mutex<std::collections::HashMap<usize, i32>>,
    pub matches_started: AtomicU64,
    pub matches_finished: AtomicU64,
    pub reports_sent: AtomicU64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pes6,
    Pes2013,
}

impl Shared {
    pub fn new(lobby_id: u32) -> Self {
        Self {
            started: Instant::now(),
            held: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            lobby_id: lobby_id.to_string(),
            chats_sent: AtomicU64::new(0),
            deliveries: AtomicU64::new(0),
            entry: Histogram::new(),
            chat: Histogram::new(),
            counting: std::sync::atomic::AtomicBool::new(false),
            window_start: AtomicU64::new(u64::MAX),
            match_mode: false,
            match_secs: 30.0,
            room_gate: tokio::sync::Mutex::new(1),
            rooms: std::sync::Mutex::new(std::collections::HashMap::new()),
            matches_started: AtomicU64::new(0),
            matches_finished: AtomicU64::new(0),
            reports_sent: AtomicU64::new(0),
        }
    }

    pub fn for_matches(mut self, match_secs: f64) -> Self {
        self.match_mode = true;
        self.match_secs = match_secs;
        self
    }
}

/// One wire: frames out, whole messages in.
struct Wire {
    rd: OwnedReadHalf,
    wr: OwnedWriteHalf,
    decoder: Decoder,
    framing: Framing,
    count: u32,
    buf: Vec<u8>,
}

impl Wire {
    async fn connect(addr: &str, framing: Framing) -> Option<Self> {
        let stream = TcpStream::connect(addr).await.ok()?;
        stream.set_nodelay(true).ok();
        let (rd, wr) = stream.into_split();
        Some(Self {
            rd,
            wr,
            decoder: Decoder::with_framing(framing, DEFAULT_MAX_BODY),
            framing,
            count: 1,
            buf: vec![0u8; 16 * 1024],
        })
    }

    async fn send(&mut self, id: u16, body: &[u8]) -> bool {
        let wire = pes_proto::encode_with(&self.framing, id, self.count, body);
        self.count = self.count.wrapping_add(1);
        self.wr.write_all(&wire).await.is_ok()
    }

    /// The next packet, or `None` when the connection ended or `within` passed.
    async fn next(&mut self, within: Duration) -> Option<pes_proto::Packet> {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            match self.decoder.next_packet() {
                Ok(Some(p)) => return Some(p),
                Ok(None) => {}
                Err(e) => {
                    why_ended(&format!("decode error {e:?}"));
                    return None;
                }
            }
            let n = match tokio::time::timeout_at(deadline, self.rd.read(&mut self.buf)).await {
                Err(_) => {
                    why_ended("read timed out");
                    return None;
                }
                Ok(Err(e)) => {
                    why_ended(&format!("read error {e}"));
                    return None;
                }
                Ok(Ok(n)) => n,
            };
            if n == 0 {
                why_ended("server closed the connection");
                return None;
            }
            self.decoder.feed(&self.buf[..n]);
        }
    }
}

/// Name why a connection ended, when `SWARM_DEBUG` is set. Without it a dropped
/// player is a count with no cause, and the server's own log cannot say whether
/// it closed first.
fn why_ended(why: &str) {
    if std::env::var_os("SWARM_DEBUG").is_some() {
        eprintln!("connection ended: {why}");
    }
}

/// The microsecond stamp a chat line carries, and the player who sent it.
fn stamp(shared: &Shared, player: usize) -> String {
    format!(
        "t={};f={player}",
        shared.started.elapsed().as_micros() as u64
    )
}

/// The send time inside a delivered line, if it is one of ours.
fn stamped(text: &[u8]) -> Option<u64> {
    let at = text.windows(2).position(|w| w == b"t=")?;
    let digits: Vec<u8> = text[at + 2..]
        .iter()
        .copied()
        .take_while(u8::is_ascii_digit)
        .collect();
    std::str::from_utf8(&digits).ok()?.parse().ok()
}

fn deliver(shared: &Shared, sent_micros: u64) {
    if !shared.counting.load(Ordering::Relaxed)
        || sent_micros < shared.window_start.load(Ordering::Relaxed)
    {
        return;
    }
    let now = shared.started.elapsed().as_micros() as u64;
    shared.deliveries.fetch_add(1, Ordering::Relaxed);
    shared
        .chat
        .record(now.saturating_sub(sent_micros).saturating_mul(1_000));
}

/// One PES6 player, from connect until `stop`.
pub async fn pes6_player(
    addr: String,
    player: usize,
    chat_every: Duration,
    shared: Arc<Shared>,
    stop: Arc<std::sync::atomic::AtomicBool>,
) {
    use pes_era_fixedbinary::ids;
    let began = Instant::now();
    let Some(mut wire) = Wire::connect(&addr, Framing::PES6).await else {
        shared.failed.fetch_add(1, Ordering::Relaxed);
        return;
    };
    let fail = |shared: &Shared| {
        shared.failed.fetch_add(1, Ordering::Relaxed);
    };

    // Login: a 64-byte body whose bytes 32..48 are the credential. Distinct per
    // player so each is a new account.
    let mut login = vec![0u8; 64];
    login[32..40].copy_from_slice(&(player as u64 + 1).to_be_bytes());
    login[40..48].copy_from_slice(b"swarmpes");
    if !wire.send(ids::LOGIN_AUTH, &login).await || !expect(&mut wire, ids::LOGIN_AUTH_REPLY).await
    {
        return fail(&shared);
    }

    // Slot 0, a unique name.
    let mut create = vec![0u8; 17];
    let name = format!("sw{player:05}");
    create[1..1 + name.len()].copy_from_slice(name.as_bytes());
    if !wire.send(ids::PROFILE_CREATE, &create).await {
        return fail(&shared);
    }
    // The creation is answered with a bare status; the id comes from the list.
    let _ = expect(&mut wire, 0x3022).await;
    if !wire.send(ids::PROFILES_GET, &[]).await {
        return fail(&shared);
    }
    let Some(list) = expect_body(&mut wire, 0x3012).await else {
        return fail(&shared);
    };
    // Four status bytes, then per slot a slot byte and the profile id.
    let Some(id) = list.get(5..9) else {
        return fail(&shared);
    };
    if !wire.send(ids::PROFILE_SELECT, id).await || !expect(&mut wire, 0x3042).await {
        return fail(&shared);
    }

    let mut select = vec![0u8; 39];
    select[0] = 0;
    select[1..10].copy_from_slice(b"127.0.0.1");
    select[19..28].copy_from_slice(b"127.0.0.1");
    if !wire.send(ids::LOBBY_SELECT, &select).await {
        return fail(&shared);
    }
    // The reply id is the request's plus one.
    if !expect(&mut wire, 0x4203).await {
        return fail(&shared);
    }
    shared.held.fetch_add(1, Ordering::Relaxed);
    shared.entry.record(began.elapsed().as_nanos() as u64);

    if shared.match_mode {
        pes6_match(&mut wire, player, &shared, &stop).await;
        shared.held.fetch_sub(1, Ordering::Relaxed);
        if !stop.load(Ordering::Relaxed) {
            shared.dropped.fetch_add(1, Ordering::Relaxed);
        }
        return;
    }

    let mut next_chat = tokio::time::Instant::now() + jitter(chat_every, player);
    while !stop.load(Ordering::Relaxed) {
        tokio::select! {
            packet = wire.next(Duration::from_secs(3600)) => {
                let Some(packet) = packet else { break };
                if player == 1 && std::env::var_os("SWARM_DEBUG").is_some() {
                    eprintln!("{:#06x} {:?}", packet.id, String::from_utf8_lossy(&packet.body[..packet.body.len().min(60)]));
                }
                if packet.id == ids::CHAT_REPLY {
                    if let Some(sent) = stamped(&packet.body) {
                        deliver(&shared, sent);
                    }
                }
            }
            _ = tokio::time::sleep_until(next_chat) => {
                let line = stamp(&shared, player);
                let mut body = Vec::with_capacity(11 + line.len());
                body.extend_from_slice(&0x0001u16.to_be_bytes());
                body.extend_from_slice(&[0, 0, 0, 0]);
                body.extend_from_slice(&0i32.to_be_bytes());
                body.extend_from_slice(line.as_bytes());
                body.push(0);
                if !wire.send(ids::CHAT, &body).await { break }
                if shared.counting.load(Ordering::Relaxed) {
                    shared.chats_sent.fetch_add(1, Ordering::Relaxed);
                }
                next_chat += chat_every;
            }
        }
    }
    shared.held.fetch_sub(1, Ordering::Relaxed);
    if !stop.load(Ordering::Relaxed) {
        shared.dropped.fetch_add(1, Ordering::Relaxed);
    }
}

/// Play matches in a room, forever: even players host, odd players join the
/// room of the host one below. One cycle is create or join, start, team
/// selection, kickoff, goals and clock reports, the final whistle, return to
/// the menu. Every step is a command the retail client sends (READ from the
/// profile's parse arms); results are the goal and state reports.
async fn pes6_match(
    wire: &mut Wire,
    player: usize,
    shared: &Shared,
    stop: &std::sync::atomic::AtomicBool,
) {
    use pes_era_fixedbinary::ids;
    use pes_era_fixedbinary::{MATCH_STATE_FINISHED, MATCH_STATE_FIRST_HALF};
    let host = player.is_multiple_of(2);
    let pair = player / 2;
    let debug = std::env::var_os("SWARM_DEBUG").is_some() && player < 2;
    if host {
        let mut gate = shared.room_gate.lock().await;
        let mut create = vec![0u8; 150];
        let name = format!("Rm{pair}");
        create[..name.len()].copy_from_slice(name.as_bytes());
        if !wire.send(ids::ROOM_CREATE, &create).await {
            return;
        }
        if !expect(wire, ids::ROOM_CREATE_REPLY).await {
            return;
        }
        shared.rooms.lock().unwrap().insert(pair, *gate);
        *gate += 1;
    } else {
        let room = loop {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            if let Some(r) = shared.rooms.lock().unwrap().get(&pair).copied() {
                break r;
            }
            // Keep reading so the outbox drains while the host makes the room.
            let _ = wire.next(Duration::from_millis(100)).await;
        };
        if !wire.send(ids::ROOM_JOIN, &room.to_be_bytes()).await {
            return;
        }
        match expect_body(wire, ids::ROOM_JOIN_REPLY).await {
            Some(b) if debug => eprintln!("join reply {b:?}"),
            Some(_) => {}
            None => return,
        }
    }
    let secs = shared.match_secs;
    let step = |f: f64| Duration::from_secs_f64(secs * f);
    // Both sides wait here for the other to be in, then run the same timeline.
    let mut cycle_start = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut seq = 0usize;
    // (offset as a fraction of the match, action) in order.
    let script: [(f64, u8); 9] = [
        (0.00, 0), // host: start
        (0.03, 1), // both: pick a team
        (0.06, 2), // host: first half
        (0.07, 3), // both: ask for peer addresses
        (0.30, 4), // host: goal home
        (0.55, 5), // host: clock
        (0.70, 6), // host: goal away
        (0.97, 7), // host: final whistle
        (1.00, 8), // both: back to the menu
    ];
    let mut next = cycle_start + step(script[0].0);
    loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        tokio::select! {
            packet = wire.next(Duration::from_secs(3600)) => {
                let Some(packet) = packet else { return };
                if debug { eprintln!("p{player} <- {:#06x} {:?}", packet.id, &packet.body[..packet.body.len().min(24)]); }
            }
            _ = tokio::time::sleep_until(next) => {
                let ok = match script[seq].1 {
                    0 if host => { shared.matches_started.fetch_add(1, Ordering::Relaxed); wire.send(ids::MATCH_START, &[]).await }
                    1 => wire.send(ids::TEAM_SELECTED, &[0, 10 + (player % 2) as u8]).await,
                    2 if host => wire.send(ids::MATCH_STATE_UPDATE, &[MATCH_STATE_FIRST_HALF]).await,
                    3 => wire.send(ids::PEER_ADDR_REQUEST, &[]).await,
                    4 if host => { shared.reports_sent.fetch_add(1, Ordering::Relaxed); wire.send(ids::GOAL_SCORED, &[0]).await }
                    5 if host => { shared.reports_sent.fetch_add(1, Ordering::Relaxed); wire.send(ids::MATCH_CLOCK_UPDATE, &[45]).await }
                    6 if host => { shared.reports_sent.fetch_add(1, Ordering::Relaxed); wire.send(ids::GOAL_SCORED, &[1]).await }
                    7 if host => {
                        shared.reports_sent.fetch_add(1, Ordering::Relaxed);
                        shared.matches_finished.fetch_add(1, Ordering::Relaxed);
                        wire.send(ids::MATCH_STATE_UPDATE, &[MATCH_STATE_FINISHED]).await
                    }
                    8 => wire.send(ids::MATCH_MENU_RETURN, &[]).await,
                    _ => true,
                };
                if !ok { return }
                seq += 1;
                if seq == script.len() {
                    seq = 0;
                    cycle_start += step(1.0) + Duration::from_secs(2);
                }
                next = cycle_start + step(script[seq].0);
            }
        }
    }
}

/// Read until a packet with `id` arrives, within a few seconds.
async fn expect(wire: &mut Wire, id: u16) -> bool {
    expect_body(wire, id).await.is_some()
}

async fn expect_body(wire: &mut Wire, id: u16) -> Option<Vec<u8>> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        let packet = wire.next(left).await?;
        if packet.id == id {
            return Some(packet.body);
        }
    }
}

/// Spread first chat lines over one interval, so the players do not all speak
/// on the same tick. Deterministic in the player number.
fn jitter(every: Duration, player: usize) -> Duration {
    let slot = (player as u64).wrapping_mul(2_654_435_761) % 1000;
    every.mul_f64(0.2 + slot as f64 / 1000.0 * 0.8)
}

/// One PES 2013 player.
pub async fn pes2013_player(
    addr: String,
    player: usize,
    chat_every: Duration,
    shared: Arc<Shared>,
    stop: Arc<std::sync::atomic::AtomicBool>,
) {
    let began = Instant::now();
    let Some(mut wire) = Wire::connect(&addr, Framing::PES2013).await else {
        shared.failed.fetch_add(1, Ordering::Relaxed);
        return;
    };
    let Ok(cipher) = LoginCipher::pes2013() else {
        return;
    };
    let name = format!("sw{player:05}");
    // Not the player name: a login claims its name, and creating a player of
    // the same name is then refused as taken.
    let uname = format!("swu{player:05}");

    let mut rqid = 1i64;
    let ask = |msg: &str, fields: &[(&str, &str)], rqid: &mut i64| -> Vec<u8> {
        let mut kv = KvMessage::new();
        kv.set_num("rqid", *rqid);
        *rqid += 1;
        kv.set_text("svrtype", "MENU");
        kv.set_text("lang", "EN");
        kv.set_text("msg", msg);
        for (k, v) in fields {
            // The server reads `block_id` as a number.
            match (*k, v.parse::<i64>()) {
                ("block_id", Ok(n)) => kv.set_num(k, n),
                _ => kv.set_text(k, v),
            };
        }
        let mut inner = kv.to_inner_body(0);
        cipher
            .encrypt(&mut inner)
            .expect("padded to a block boundary");
        inner
    };

    // A retail client creates its player on one connection, drops it and logs
    // in again before selecting it (OBSERVED, `bridge.rs`: the selection by name
    // after a reconnect), so two sessions here too.
    type Step<'a> = (&'a str, Vec<(&'a str, &'a str)>, &'a str);
    let login: Step = (
        "MSG_REQAUTH",
        vec![("uname", uname.as_str())],
        "MSG_AUTHRESULT",
    );
    let phases: [Vec<Step>; 2] = [
        vec![
            login.clone(),
            (
                "CMD_CREATE_PLAYER",
                vec![("name", name.as_str())],
                "CMD_CREATE_PLAYER",
            ),
        ],
        vec![
            login,
            (
                "CMD_SET_CURRENTPLAYER",
                vec![("name", name.as_str())],
                "CMD_SET_CURRENTPLAYER",
            ),
            (
                "CMD_JOIN_BLOCK",
                vec![("block_id", shared.lobby_id.as_str())],
                "CMD_JOIN_BLOCK",
            ),
        ],
    ];
    for (phase, steps) in phases.into_iter().enumerate() {
        if phase == 1 {
            let Some(again) = Wire::connect(&addr, Framing::PES2013).await else {
                shared.failed.fetch_add(1, Ordering::Relaxed);
                return;
            };
            wire = again;
            rqid = 1;
        }
        for (msg, fields, wait_for) in steps {
            let body = ask(msg, &fields, &mut rqid);
            if !wire.send(0x0060, &body).await {
                shared.failed.fetch_add(1, Ordering::Relaxed);
                return;
            }
            if !expect_kv(&mut wire, &cipher, wait_for, msg == "CMD_CREATE_PLAYER").await {
                if player == 0 {
                    eprintln!("player 0 stopped at {msg}, waiting for {wait_for}");
                }
                shared.failed.fetch_add(1, Ordering::Relaxed);
                return;
            }
        }
    }
    // A retail client arms the lobby player list watch as soon as it is in the
    // lobby (OBSERVED), which gets it the whole lobby at once and makes its
    // list the same as every other occupant's. Without it each player's list
    // starts at its own arrival. The reply is a list push and is skipped below.
    let watch = ask("CMD_REQWATCHL_BLOCKPLAYERLIST", &[], &mut rqid);
    if !wire.send(0x0060, &watch).await {
        shared.failed.fetch_add(1, Ordering::Relaxed);
        return;
    }
    shared.held.fetch_add(1, Ordering::Relaxed);
    shared.entry.record(began.elapsed().as_nanos() as u64);

    let mut chunks: Vec<u8> = Vec::new();
    let mut next_chat = tokio::time::Instant::now() + jitter(chat_every, player);
    while !stop.load(Ordering::Relaxed) {
        tokio::select! {
            packet = wire.next(Duration::from_secs(3600)) => {
                let Some(packet) = packet else { break };
                // A split frame is a list push (the lobby's player list goes to
                // every occupant on every arrival). Chat lines are small and
                // never split, and decrypting and parsing each push costs the
                // swarm as much as it costs the server to build it, which made
                // the generator the bottleneck at a few hundred players.
                if pes_era_keyvalue::envelope::Chunk::of(packet.id).is_some() {
                    continue;
                }
                if let Some(m) = message_of(&cipher, &mut chunks, &packet) {
                    if m.command() == Some("CMD_WATCH_TEXTCHAT") {
                        if let Some(sent) = m.text("statement").and_then(|t| stamped(t.as_bytes())) {
                            deliver(&shared, sent);
                        }
                    }
                }
            }
            _ = tokio::time::sleep_until(next_chat) => {
                let line = stamp(&shared, player);
                let body = ask("CMD_SEND_TEXTCHAT", &[("statement", line.as_str())], &mut rqid);
                if !wire.send(0x0060, &body).await { break }
                if shared.counting.load(Ordering::Relaxed) {
                    shared.chats_sent.fetch_add(1, Ordering::Relaxed);
                }
                next_chat += chat_every;
            }
        }
    }
    shared.held.fetch_sub(1, Ordering::Relaxed);
    if !stop.load(Ordering::Relaxed) {
        shared.dropped.fetch_add(1, Ordering::Relaxed);
    }
}

/// The message a packet completes, reassembling a split one in `pieces`. Large
/// replies (the player's record after selecting it) arrive in chunks, and a
/// reader that skips them never sees the answer.
fn message_of(
    cipher: &LoginCipher,
    pieces: &mut Vec<u8>,
    packet: &pes_proto::Packet,
) -> Option<KvMessage> {
    use pes_era_keyvalue::envelope;
    let Some(kind) = envelope::Chunk::of(packet.id) else {
        return envelope::decode_body(cipher, &packet.body);
    };
    let plain = envelope::decrypt_body(cipher, &packet.body).ok()?;
    let (slice, _) = envelope::chunk_slice(kind, &plain)?;
    pieces.extend_from_slice(slice);
    if kind != envelope::Chunk::Last {
        return None;
    }
    let text = String::from_utf8_lossy(pieces)
        .trim_end_matches('\0')
        .to_string();
    pieces.clear();
    Some(KvMessage::parse_payload(&text))
}

/// Read until a message named `command` arrives and succeeds. A refusal to
/// create a player is fine when the name already exists, which is what a
/// second run against the same database sees.
async fn expect_kv(
    wire: &mut Wire,
    cipher: &LoginCipher,
    command: &str,
    refusal_is_fine: bool,
) -> bool {
    let mut pieces = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            return false;
        };
        let Some(packet) = wire.next(left).await else {
            return false;
        };
        if let Some(m) = message_of(cipher, &mut pieces, &packet) {
            if std::env::var_os("SWARM_DEBUG").is_some() {
                eprintln!(
                    "{:?} {:?} {:?}",
                    m.command(),
                    m.text("result"),
                    m.text("reason")
                );
            }
            if m.command() == Some(command) {
                return refusal_is_fine || m.text("result").is_none_or(|r| r == "NOERR");
            }
        }
    }
}
