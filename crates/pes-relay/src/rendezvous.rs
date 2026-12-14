//! Pairing two players by a code they share, and handing them a relayed pair.
//!
//! # Why this exists
//!
//! A title whose client has no server of its own to ask (PES4: peer to peer,
//! a Direct IP field and nothing else, `docs/pes4-network.md`) still needs
//! somebody to tell each player where the other one is. The hook running in
//! each client (`tools/dnshook`, its `[pes4]` table) asks here instead. Both
//! players name the same code and their role; once both have asked, they are
//! given the two ends of one [`Relay`] pair: the host the address it will see
//! the joiner at, the joiner the address it dials.
//!
//! The code is the whole agreement, and it is CHOSEN as the smallest thing that
//! lets two people meet before a lobby exists. The lobby on the web panel
//! (`pes-server`'s `web_pes4`) hands out codes of its own making; this
//! service treats them like any other.
//!
//! # The protocol (CHOSEN)
//!
//! One UDP datagram each way, ASCII, space-separated, so a log line or a
//! packet capture reads as itself:
//!
//! | Datagram | Meaning |
//! |-|-|
//! | `PAIR1 host <code>`, `PAIR1 join <code>` | a request |
//! | `PAIR1 wait` | the other player has not asked yet; ask again |
//! | `PAIR1 relay <ipv4>:<port>` | your end of the pair |
//! | `PAIR1 error <reason>` | refused; the reason is for the log |
//!
//! A client asks again until it has an answer, and keeps asking now and then
//! after that, because a pair the relay reclaimed for being idle is replaced
//! on the next request from both sides. Asking is idempotent: a paired code
//! answers the same endpoint for as long as the pair lives.
//!
//! # Who may claim a side
//!
//! The address each side asked from is recorded, and the pair is allocated
//! [`Expected`] from those addresses when `expect_source` is on, so the relay
//! accepts each side only from the public address that asked for it. That
//! assumes the NAT maps the hook's pairing socket and the game's socket to the
//! same public address (RFC 4787 "paired" pooling, INFERRED for these players'
//! NATs as in [`Expected`]). A request for a live paired code from any other
//! address is refused, so a third party who learns a code learns no endpoint.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;

use crate::allocation::{AllocationId, AllocationStats, Expected};
use crate::relay::Relay;

/// First word of every datagram, both ways. A version, so a later protocol
/// can be told apart from this one.
pub const MAGIC: &str = "PAIR1";

/// Longest code accepted. CHOSEN: long enough for a phrase two people agree
/// on, short enough that a request fits any datagram.
pub const MAX_CODE_LEN: usize = 32;

/// Which side of the match a request is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// Hosts the match and is reached through the pair's host end.
    Host,
    /// Dials the host, through the pair's joiner end.
    Join,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Host => "host",
            Role::Join => "join",
        }
    }
}

/// One parsed request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub role: Role,
    pub code: String,
}

/// Whether `code` is one this accepts: 1 to [`MAX_CODE_LEN`] letters, digits,
/// `-`, `_` or `.`. Case matters.
pub fn valid_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= MAX_CODE_LEN
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Parse a request datagram, or say what is wrong with it.
pub fn parse_request(datagram: &[u8]) -> Result<Request, &'static str> {
    let text = std::str::from_utf8(datagram).map_err(|_| "not text")?;
    let mut words = text.split(' ');
    if words.next() != Some(MAGIC) {
        return Err("not a pairing request");
    }
    let role = match words.next() {
        Some("host") => Role::Host,
        Some("join") => Role::Join,
        _ => return Err("role is neither host nor join"),
    };
    let code = words.next().ok_or("no code")?;
    if words.next().is_some() {
        return Err("trailing words");
    }
    if !valid_code(code) {
        return Err("code is not 1-32 letters, digits, '-', '_' or '.'");
    }
    Ok(Request {
        role,
        code: code.to_string(),
    })
}

/// What the service answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Wait,
    Relay(SocketAddr),
    Error(String),
}

impl Reply {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Reply::Wait => format!("{MAGIC} wait"),
            Reply::Relay(endpoint) => format!("{MAGIC} relay {endpoint}"),
            Reply::Error(reason) => format!("{MAGIC} error {reason}"),
        }
        .into_bytes()
    }
}

/// Limits. Every value is CHOSEN; none is measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// How long a code one side asked for waits for the other.
    pub pending_ttl: Duration,
    /// Codes held at once, waiting or paired. A new code past this is refused,
    /// which bounds what a stranger spraying codes can make this hold.
    pub max_codes: usize,
    /// Allocate each side [`Expected`] from the address it asked from.
    pub expect_source: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            pending_ttl: Duration::from_secs(10 * 60),
            max_codes: 1024,
            expect_source: true,
        }
    }
}

struct Pending {
    host: Option<IpAddr>,
    join: Option<IpAddr>,
    since: Instant,
}

struct Paired {
    id: AllocationId,
    host: IpAddr,
    join: IpAddr,
    host_endpoint: SocketAddr,
    joiner_endpoint: SocketAddr,
    /// The pair's counters when they were last logged.
    reported: Option<AllocationStats>,
}

/// The pairing state and the relay it hands pairs out of.
pub struct Rendezvous {
    relay: Relay,
    settings: Settings,
    pending: HashMap<String, Pending>,
    paired: HashMap<String, Paired>,
    /// When set, only a code it accepts is paired; any other is refused.
    code_filter: Option<CodeFilter>,
    /// Requests seen from each source address in its current second.
    seen: HashMap<IpAddr, (Instant, u32)>,
    last_sweep: Instant,
}

/// Requests one source address may make per second (CHOSEN). A player asks
/// again every few seconds while it waits; a whole carrier-grade NAT address
/// of them stays far below this. Past it a request is answered "busy"
/// without being parsed.
pub const REQUESTS_PER_SEC: u32 = 100;
/// Source addresses counted at once (CHOSEN); past it a new address is
/// refused until a window lapses.
const MAX_TRACKED_SOURCES: usize = 4096;
/// The least time between sweeps of every held code (CHOSEN). A sweep visits
/// each code, so doing one per request let a stranger's stream of well-formed
/// requests cost the server a full pass each. A request for a code whose pair
/// was reclaimed is still checked on its own, immediately.
const SWEEP_EVERY: Duration = Duration::from_millis(100);

/// Decides whether a code may be paired. See [`Rendezvous::with_code_filter`].
pub type CodeFilter = std::sync::Arc<dyn Fn(&str) -> bool + Send + Sync>;

impl Rendezvous {
    pub fn new(relay: Relay, settings: Settings) -> Self {
        Self {
            relay,
            settings,
            pending: HashMap::new(),
            paired: HashMap::new(),
            code_filter: None,
            seen: HashMap::new(),
            last_sweep: Instant::now(),
        }
    }

    /// Whether `ip` is within its per-second allowance, counting this request.
    fn within_allowance(&mut self, ip: IpAddr) -> bool {
        let now = Instant::now();
        let window = Duration::from_secs(1);
        if !self.seen.contains_key(&ip) && self.seen.len() >= MAX_TRACKED_SOURCES {
            self.seen
                .retain(|_, (start, _)| now.duration_since(*start) < window);
            if self.seen.len() >= MAX_TRACKED_SOURCES {
                return false;
            }
        }
        let entry = self.seen.entry(ip).or_insert((now, 0));
        if now.duration_since(entry.0) >= window {
            *entry = (now, 0);
        }
        if entry.1 >= REQUESTS_PER_SEC {
            return false;
        }
        entry.1 += 1;
        true
    }

    /// Pair only codes `filter` accepts. For a deployment whose codes are
    /// all issued elsewhere (the panel's PES4 page), so a code a player
    /// typed by hand pairs nobody.
    pub fn with_code_filter(mut self, filter: CodeFilter) -> Self {
        self.code_filter = Some(filter);
        self
    }

    /// The relay, for its counters.
    pub fn relay(&self) -> &Relay {
        &self.relay
    }

    /// Answer one datagram from `from`.
    pub async fn handle(&mut self, from: SocketAddr, datagram: &[u8]) -> Reply {
        if !self.within_allowance(from.ip().to_canonical()) {
            return Reply::Error("busy".to_string());
        }
        let request = match parse_request(datagram) {
            Ok(r) => r,
            Err(reason) => return Reply::Error(reason.to_string()),
        };
        if self.last_sweep.elapsed() >= SWEEP_EVERY {
            self.sweep();
        }
        if self
            .paired
            .get(&request.code)
            .is_some_and(|p| self.relay.allocation_stats(p.id).is_none())
        {
            tracing::info!(code = %request.code, "pairing: relay pair reclaimed; the code pairs afresh");
            self.paired.remove(&request.code);
        }
        if let Some(filter) = &self.code_filter {
            if !filter(&request.code) {
                tracing::info!(code = %request.code, %from, "pairing refused: the code was not issued");
                return Reply::Error("unknown code".to_string());
            }
        }
        let ip = from.ip().to_canonical();

        if let Some(pair) = self.paired.get_mut(&request.code) {
            let (owner, endpoint) = match request.role {
                Role::Host => (pair.host, pair.host_endpoint),
                Role::Join => (pair.join, pair.joiner_endpoint),
            };
            if owner != ip {
                tracing::warn!(code = %request.code, role = request.role.as_str(), %from, %owner, "pairing code in use by another address");
                return Reply::Error("code in use".to_string());
            }
            // Each side asks again now and then, which makes this the place
            // the pair's progress is logged without touching the datapath.
            if let Some(stats) = self.relay.allocation_stats(pair.id) {
                if pair.reported != Some(stats) {
                    pair.reported = Some(stats);
                    tracing::info!(
                        code = %request.code,
                        host_latched = stats.host_latched,
                        joiner_latched = stats.joiner_latched,
                        joiner_to_host = stats.bytes_joiner_to_host,
                        host_to_joiner = stats.bytes_host_to_joiner,
                        rejected = stats.datagrams_rejected,
                        unroutable = stats.datagrams_unroutable,
                        limited = stats.datagrams_limited,
                        "pairing: relay pair state",
                    );
                }
            }
            return Reply::Relay(endpoint);
        }

        if !self.pending.contains_key(&request.code)
            && self.pending.len() + self.paired.len() >= self.settings.max_codes
        {
            tracing::warn!(code = %request.code, %from, held = self.settings.max_codes, "pairing refused: too many codes held");
            return Reply::Error("busy".to_string());
        }
        let entry = self
            .pending
            .entry(request.code.clone())
            .or_insert_with(|| Pending {
                host: None,
                join: None,
                since: Instant::now(),
            });
        let slot = match request.role {
            Role::Host => &mut entry.host,
            Role::Join => &mut entry.join,
        };
        if slot.replace(ip) != Some(ip) {
            tracing::info!(code = %request.code, role = request.role.as_str(), %from, "pairing: waiting for the other side");
        }
        let (Some(host), Some(join)) = (entry.host, entry.join) else {
            return Reply::Wait;
        };

        let expected = if self.settings.expect_source {
            Expected {
                host: Some(host),
                joiner: Some(join),
            }
        } else {
            Expected::default()
        };
        let allocation = match self.relay.allocate_expecting(expected).await {
            Ok(a) => a,
            Err(error) => {
                tracing::warn!(code = %request.code, %error, "pairing: no relay pair available");
                return Reply::Error("relay full".to_string());
            }
        };
        self.pending.remove(&request.code);
        tracing::info!(
            code = %request.code, %host, %join,
            host_end = %allocation.host_endpoint, joiner_end = %allocation.joiner_endpoint,
            "pairing: paired, relay pair allocated",
        );
        let pair = Paired {
            id: allocation.id,
            host,
            join,
            host_endpoint: allocation.host_endpoint,
            joiner_endpoint: allocation.joiner_endpoint,
            reported: None,
        };
        let endpoint = match request.role {
            Role::Host => pair.host_endpoint,
            Role::Join => pair.joiner_endpoint,
        };
        self.paired.insert(request.code, pair);
        Reply::Relay(endpoint)
    }

    /// Forget waiting codes past their time, and paired codes whose relay pair
    /// the relay has reclaimed (idle or past its lifetime), so both sides'
    /// next requests pair them afresh.
    fn sweep(&mut self) {
        self.last_sweep = Instant::now();
        let ttl = self.settings.pending_ttl;
        self.pending.retain(|_, p| p.since.elapsed() < ttl);
        let relay = &self.relay;
        self.paired.retain(|code, p| {
            let live = relay.allocation_stats(p.id).is_some();
            if !live {
                tracing::info!(%code, "pairing: relay pair reclaimed; the code pairs afresh");
            }
            live
        });
    }
}

/// Answer requests on `socket` until the process ends.
pub async fn serve(socket: UdpSocket, mut rendezvous: Rendezvous) -> std::io::Result<()> {
    let mut buf = [0u8; 512];
    loop {
        let (n, from) = match socket.recv_from(&mut buf).await {
            Ok(v) => v,
            Err(error) => {
                // A UDP receive error on Windows can report an ICMP from an
                // earlier send; nothing about it ends the service.
                tracing::debug!(%error, "pairing receive failed");
                continue;
            }
        };
        let reply = rendezvous.handle(from, &buf[..n]).await;
        // A datagram that is not a pairing request gets no answer: the source
        // address of a UDP datagram is whatever its sender writes, and an
        // error reply to arbitrary bytes is a larger packet aimed at a third
        // party.
        if !buf[..n].starts_with(MAGIC.as_bytes()) {
            continue;
        }
        if let Reply::Error(reason) = &reply {
            tracing::debug!(%from, %reason, "pairing request refused");
        }
        let _ = socket.send_to(&reply.encode(), from).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn at(last: u8, port: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, last], port))
    }

    fn service(first: u16) -> Rendezvous {
        let lo = IpAddr::V4(Ipv4Addr::LOCALHOST);
        Rendezvous::new(Relay::new(lo, lo, first..=first + 9), Settings::default())
    }

    #[test]
    fn requests_parse_and_bad_ones_say_why() {
        assert_eq!(
            parse_request(b"PAIR1 host abc-1").unwrap(),
            Request {
                role: Role::Host,
                code: "abc-1".into()
            }
        );
        assert_eq!(parse_request(b"PAIR1 join x").unwrap().role, Role::Join);
        assert!(parse_request(b"PAIR2 host x").is_err());
        assert!(parse_request(b"PAIR1 watch x").is_err());
        assert!(parse_request(b"PAIR1 host").is_err());
        assert!(parse_request(b"PAIR1 host a b").is_err());
        assert!(parse_request(b"PAIR1 host a/b").is_err());
        assert!(parse_request(format!("PAIR1 host {}", "a".repeat(33)).as_bytes()).is_err());
        assert!(parse_request(&[0xff, 0xfe]).is_err());
    }

    #[tokio::test]
    async fn a_code_the_filter_rejects_pairs_nobody() {
        let mut s = service(44100).with_code_filter(std::sync::Arc::new(|c| c == "issued"));
        assert_eq!(
            s.handle(at(1, 5000), b"PAIR1 host typed").await,
            Reply::Error("unknown code".into())
        );
        assert_eq!(
            s.handle(at(2, 6000), b"PAIR1 join typed").await,
            Reply::Error("unknown code".into())
        );
        assert_eq!(
            s.handle(at(1, 5000), b"PAIR1 host issued").await,
            Reply::Wait
        );
    }

    #[tokio::test]
    async fn a_source_over_its_allowance_is_told_busy_and_others_are_not() {
        let mut s = service(44300);
        for _ in 0..REQUESTS_PER_SEC {
            assert_eq!(
                s.handle(at(1, 5000), b"PAIR1 host busy-1").await,
                Reply::Wait
            );
        }
        assert_eq!(
            s.handle(at(1, 5000), b"PAIR1 host busy-1").await,
            Reply::Error("busy".into())
        );
        assert_eq!(
            s.handle(at(2, 5000), b"PAIR1 host busy-2").await,
            Reply::Wait,
            "another address has its own allowance"
        );
    }

    #[tokio::test]
    async fn a_reclaimed_pair_is_noticed_by_the_next_request_for_its_code() {
        let mut s = service(44400);
        assert_eq!(s.handle(at(1, 5000), b"PAIR1 host re").await, Reply::Wait);
        let Reply::Relay(_) = s.handle(at(2, 5000), b"PAIR1 join re").await else {
            panic!("paired");
        };
        let id = s.paired.get("re").unwrap().id;
        s.relay.release(id).await;
        // Within the sweep interval of the last sweep: the code still pairs afresh.
        assert_eq!(s.handle(at(1, 5000), b"PAIR1 host re").await, Reply::Wait);
    }

    #[test]
    fn replies_encode_as_text() {
        assert_eq!(Reply::Wait.encode(), b"PAIR1 wait");
        assert_eq!(
            Reply::Relay(at(1, 31000)).encode(),
            b"PAIR1 relay 127.0.0.1:31000"
        );
        assert_eq!(Reply::Error("busy".into()).encode(), b"PAIR1 error busy");
    }

    #[tokio::test]
    async fn the_second_side_pairs_both_and_each_gets_its_own_end() {
        let mut s = service(44000);
        assert_eq!(s.handle(at(1, 5000), b"PAIR1 host m1").await, Reply::Wait);
        assert_eq!(
            s.handle(at(1, 5000), b"PAIR1 host m1").await,
            Reply::Wait,
            "asking again still waits"
        );
        let Reply::Relay(join_end) = s.handle(at(2, 6000), b"PAIR1 join m1").await else {
            panic!("joiner pairs")
        };
        let Reply::Relay(host_end) = s.handle(at(1, 5001), b"PAIR1 host m1").await else {
            panic!("host pairs")
        };
        assert_ne!(join_end, host_end, "two ends of one pair");
        assert_eq!(
            s.handle(at(2, 6001), b"PAIR1 join m1").await,
            Reply::Relay(join_end),
            "asking again is idempotent, whatever port the request came from",
        );
        assert_eq!(s.relay().stats().allocations_live, 1);
    }

    #[tokio::test]
    async fn a_paired_code_is_refused_to_another_address() {
        let mut s = service(44010);
        s.handle(at(1, 5000), b"PAIR1 host m2").await;
        s.handle(at(2, 6000), b"PAIR1 join m2").await;
        assert_eq!(
            s.handle(at(3, 7000), b"PAIR1 join m2").await,
            Reply::Error("code in use".into())
        );
        assert_eq!(
            s.handle(at(3, 7000), b"PAIR1 host m2").await,
            Reply::Error("code in use".into())
        );
    }

    #[tokio::test]
    async fn codes_are_bounded() {
        let lo = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let mut s = Rendezvous::new(
            Relay::new(lo, lo, 44020..=44029),
            Settings {
                max_codes: 2,
                ..Settings::default()
            },
        );
        assert_eq!(s.handle(at(1, 1), b"PAIR1 host a").await, Reply::Wait);
        assert_eq!(s.handle(at(1, 1), b"PAIR1 host b").await, Reply::Wait);
        assert_eq!(
            s.handle(at(1, 1), b"PAIR1 host c").await,
            Reply::Error("busy".into())
        );
        assert_eq!(
            s.handle(at(2, 1), b"PAIR1 join a").await.encode()[..11],
            *b"PAIR1 relay",
            "a held code still pairs"
        );
    }

    #[tokio::test]
    async fn a_reclaimed_pair_pairs_afresh() {
        let mut s = service(44030);
        s.handle(at(1, 1), b"PAIR1 host m3").await;
        let Reply::Relay(first) = s.handle(at(2, 1), b"PAIR1 join m3").await else {
            panic!()
        };
        let id = s.paired["m3"].id;
        s.relay().release(id).await;
        assert_eq!(
            s.handle(at(2, 1), b"PAIR1 join m3").await,
            Reply::Wait,
            "the dead pair is forgotten"
        );
        let Reply::Relay(_) = s.handle(at(1, 1), b"PAIR1 host m3").await else {
            panic!("pairs again")
        };
        assert_eq!(
            s.relay().stats().allocations_live,
            1,
            "the old pair {first} is gone"
        );
    }
}
