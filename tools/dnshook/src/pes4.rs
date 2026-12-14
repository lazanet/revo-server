//! PES4 (1.10): two players reaching each other through a relay pair.
//!
//! PES4's network mode is two clients over UDP with no server
//! (`docs/pes4-network.md`, every address below is READ there). A host binds
//! the game port; a joiner types the host's IPv4 address in its Direct IP
//! editor and sends to `address:game port` from an unbound socket. This is
//! step one of the plan in `docs/coverage.md`: relay only.
//!
//! - Both hooks ask a pairing service (`pes_relay::rendezvous`) with a shared
//!   code and their role, and are given one end of a `pes-relay` pair each.
//! - **Joiner.** Its Direct IP field (`settings.dat` 0x2cc) is written with an
//!   address before the game reads the file, and datagrams to
//!   `that address:game port` go to the joiner end instead. A datagram from
//!   the joiner end is reported as coming from `that address:game port`, so
//!   the client's check at 0x8c6cf0 (host packets must come from the IPv4 the
//!   joiner dialled) holds whatever address the relay has.
//! - **Host.** The socket bound to the game port is remembered. A punch from it
//!   to the host end latches the host in the relay and opens its NAT. The
//!   accept and decline replies, which the client sends from a fresh unbound
//!   socket (0x40e220, 0x40e2d0), are sent through the game socket, because the
//!   relay drops a datagram from a port it did not latch.
//!
//! This file is the portable half, tested on the build machine; the socket
//! hooks are in `pes4_hooks.rs`.

use std::net::{Ipv4Addr, SocketAddrV4};

/// `settings.dat` is read whole at startup and must be exactly this long
/// (READ, 0x403280).
pub const SETTINGS_LEN: usize = 0x390;
/// The format word at offset 0 (READ, the defaults routine at 0x4025f0).
pub const SETTINGS_FORMAT: u16 = 2;
/// The checksum word: the sum of bytes 4 to the end as unsigned bytes, modulo
/// 0x10000 (READ, 0x401f30).
const CHECKSUM_AT: usize = 2;
const CHECKSUM_FROM: usize = 4;
/// The Direct IP address, first octet in the lowest byte (READ).
const DIRECT_IP_AT: usize = 0x2cc;
/// The game port; the low 16 bits are used (READ, read once at startup).
const PORT_AT: usize = 0x30c;

/// The game port's default (READ, 0x402757).
pub const DEFAULT_GAME_PORT: u16 = 5739;

/// The checksum the game expects at offset 2 of `image`.
pub fn settings_checksum(image: &[u8]) -> u16 {
    image
        .get(CHECKSUM_FROM..)
        .unwrap_or(&[])
        .iter()
        .fold(0u16, |sum, b| sum.wrapping_add(u16::from(*b)))
}

fn word(image: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([image[at], image[at + 1]])
}

/// Whether the game would accept `image` rather than fall back to its
/// defaults: the length, the format word and the checksum.
pub fn settings_check(image: &[u8]) -> Result<(), String> {
    if image.len() != SETTINGS_LEN {
        return Err(format!(
            "settings.dat is {} bytes, not {SETTINGS_LEN}",
            image.len()
        ));
    }
    let format = word(image, 0);
    if format != SETTINGS_FORMAT {
        return Err(format!(
            "settings.dat format is {format}, not {SETTINGS_FORMAT}"
        ));
    }
    let (have, want) = (word(image, CHECKSUM_AT), settings_checksum(image));
    if have != want {
        return Err(format!(
            "settings.dat checksum is {have:#06x}, the bytes sum to {want:#06x}"
        ));
    }
    Ok(())
}

/// The Direct IP address saved in `image`.
pub fn settings_direct_ip(image: &[u8]) -> Ipv4Addr {
    Ipv4Addr::new(
        image[DIRECT_IP_AT],
        image[DIRECT_IP_AT + 1],
        image[DIRECT_IP_AT + 2],
        image[DIRECT_IP_AT + 3],
    )
}

/// The game port saved in `image`.
pub fn settings_port(image: &[u8]) -> u16 {
    word(image, PORT_AT)
}

/// Write `ip` as the Direct IP address and recompute the checksum.
///
/// Refuses an image the game would not read anyway (wrong length or format),
/// since writing one cannot make the address reach the editor. A checksum
/// that was already wrong is repaired, which only makes the game read a file
/// it would have replaced with defaults.
pub fn set_settings_direct_ip(image: &mut [u8], ip: Ipv4Addr) -> Result<(), String> {
    if image.len() != SETTINGS_LEN {
        return Err(format!(
            "settings.dat is {} bytes, not {SETTINGS_LEN}",
            image.len()
        ));
    }
    if word(image, 0) != SETTINGS_FORMAT {
        return Err(format!(
            "settings.dat format is {}, not {SETTINGS_FORMAT}",
            word(image, 0)
        ));
    }
    image[DIRECT_IP_AT..DIRECT_IP_AT + 4].copy_from_slice(&ip.octets());
    let sum = settings_checksum(image);
    image[CHECKSUM_AT..CHECKSUM_AT + 2].copy_from_slice(&sum.to_le_bytes());
    Ok(())
}

/// What the host's hook sends from the game socket to its end of the pair.
///
/// Twelve bytes, CHOSEN so no game datagram can be mistaken for it: every
/// PES4 datagram but two starts with a 16-byte header, and the two raw ones
/// are 84 and 136 bytes (READ, 0x8c6aa0, 0x452d00, 0x4529b0). The relay
/// forwards it to the joiner once the joiner has latched, and the joiner's
/// hook drops it before the game reads it.
pub const PUNCH: [u8; 12] = *b"PES4 PUNCH\0\0";

pub fn is_punch(datagram: &[u8]) -> bool {
    datagram == PUNCH
}

/// Which side this client plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Host,
    Join,
}

impl Role {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "host" => Ok(Role::Host),
            "join" => Ok(Role::Join),
            other => Err(format!("`{other}` is not `host` or `join`")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Role::Host => "host",
            Role::Join => "join",
        }
    }
}

/// The codes the pairing service accepts: 1 to 32 letters, digits, `-`, `_`
/// or `.` (CHOSEN, `pes_relay::rendezvous::valid_code`).
pub fn valid_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 32
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// A pairing request (`pes_relay::rendezvous`, CHOSEN text protocol).
pub fn pairing_request(role: Role, code: &str) -> Vec<u8> {
    format!("PAIR1 {} {code}", role.as_str()).into_bytes()
}

/// The pairing service's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairReply {
    Wait,
    Relay(SocketAddrV4),
    Error(String),
}

pub fn parse_pairing_reply(datagram: &[u8]) -> Option<PairReply> {
    let text = std::str::from_utf8(datagram).ok()?;
    let rest = text.strip_prefix("PAIR1 ")?;
    if rest == "wait" {
        return Some(PairReply::Wait);
    }
    if let Some(endpoint) = rest.strip_prefix("relay ") {
        return endpoint.parse().ok().map(PairReply::Relay);
    }
    rest.strip_prefix("error ")
        .map(|reason| PairReply::Error(reason.to_string()))
}

/// The joiner's view of the host, and where it really is.
///
/// `dialled` is the Direct IP address and game port the client sends to;
/// `relay` is the joiner end of the pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerMap {
    pub dialled: SocketAddrV4,
    pub relay: SocketAddrV4,
}

impl PeerMap {
    /// Where a datagram to `dest` really goes.
    pub fn outbound(&self, dest: SocketAddrV4) -> Option<SocketAddrV4> {
        (dest == self.dialled).then_some(self.relay)
    }

    /// Where a datagram from `source` is reported to come from.
    pub fn inbound(&self, source: SocketAddrV4) -> Option<SocketAddrV4> {
        (source == self.relay).then_some(self.dialled)
    }
}

/// The `[pes4]` table, compiled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pes4 {
    /// `None` until the seat names it (a `seat` with no `role` in the table).
    pub role: Option<Role>,
    /// Empty until the seat names it.
    pub code: String,
    /// The pairing service; `None` until the seat names it.
    pub server: Option<SocketAddrV4>,
    /// The port the host binds and the joiner dials (`settings.dat` 0x30c).
    pub game_port: u16,
    /// What the joiner's Direct IP field is set to, and the address the joiner
    /// believes the host has. Defaults to the pairing service's address.
    pub direct_ip: Ipv4Addr,
    /// `settings.dat`, relative to the hook's folder unless absolute.
    pub settings: String,
    /// The panel's seat for this player (`pes4.seat`, or `DNSHOOK_PES4_SEAT`
    /// which wins), read at start for whatever the table leaves out and again
    /// now and then so a running game follows the code when the panel changes
    /// it.
    pub seat: Option<SeatUrl>,
}

/// A panel seat address, `http://<host>[:<port>]/<path>`. Plain HTTP only:
/// the hook carries no TLS, and the panel's seat address is plain HTTP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeatUrl {
    /// `host:port`, as `ToSocketAddrs` takes it.
    pub authority: String,
    pub host: String,
    pub path: String,
}

impl SeatUrl {
    pub fn parse(url: &str) -> Option<Self> {
        let rest = url.trim().strip_prefix("http://")?;
        let (hostport, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        if hostport.is_empty() || path.contains(char::is_whitespace) {
            return None;
        }
        let (host, authority) = match hostport.rsplit_once(':') {
            Some((h, port)) => {
                port.parse::<u16>().ok()?;
                (h.to_string(), hostport.to_string())
            }
            None => (hostport.to_string(), format!("{hostport}:80")),
        };
        Some(Self {
            authority,
            host,
            path: path.to_string(),
        })
    }

    /// The request the hook sends: HTTP/1.0, so the panel closes the
    /// connection after the reply and no chunked body comes back.
    pub fn request(&self) -> String {
        format!(
            "GET {} HTTP/1.0\r\nHost: {}\r\nConnection: close\r\n\r\n",
            self.path, self.host
        )
    }
}

/// What the panel's seat answers, as the hook needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeatReply {
    /// 200: the role and code this player holds now, and the pairing service
    /// the panel names (absent or unparsable: `None`).
    Seat {
        role: Role,
        code: String,
        server: Option<SocketAddrV4>,
    },
    /// Any other status: the player holds no seat (404), or the panel is
    /// not answering as a panel.
    NoSeat(u16),
}

/// Read a whole HTTP response to the seat request: `role=` and `code=` lines
/// in a 200 body (`crates/pes-server/src/web_pes4.rs`, `seat_text`).
pub fn parse_seat_reply(response: &[u8]) -> Option<SeatReply> {
    let text = std::str::from_utf8(response).ok()?;
    let (head, body) = text.split_once("\r\n\r\n")?;
    let status: u16 = head
        .lines()
        .next()?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    if status != 200 {
        return Some(SeatReply::NoSeat(status));
    }
    let field = |name: &str| {
        body.lines()
            .find_map(|l| l.strip_prefix(name))
            .map(str::trim)
    };
    let role = Role::parse(field("role=")?).ok()?;
    let code = field("code=")?;
    let server = field("server=").and_then(|s| s.parse().ok());
    valid_code(code).then(|| SeatReply::Seat {
        role,
        code: code.to_string(),
        server,
    })
}

impl Pes4 {
    /// The joiner's map once the pairing service has answered `relay`.
    pub fn peer_map(&self, relay: SocketAddrV4) -> PeerMap {
        PeerMap {
            dialled: SocketAddrV4::new(self.direct_ip, self.game_port),
            relay,
        }
    }
}

/// The raw table, before the environment and the running executable are
/// applied.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawPes4 {
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub server: String,
    #[serde(default)]
    pub game_port: Option<u16>,
    #[serde(default)]
    pub direct_ip: String,
    #[serde(default)]
    pub settings: Option<String>,
    /// `http://<panel>/pes4/seat/<ticket>`; with it `role`, `code` and `server`
    /// may be left out and are read from the panel.
    #[serde(default)]
    pub seat: String,
    #[serde(default)]
    pub exe: Option<Vec<String>>,
}

impl RawPes4 {
    /// Compile the table for the process `exe_name`.
    ///
    /// `role_env`, `code_env`, `server_env` and `seat_env` win over the file
    /// (`DNSHOOK_PES4_ROLE`, `DNSHOOK_PES4_CODE`, `DNSHOOK_PES4_SERVER`,
    /// `DNSHOOK_PES4_SEAT`). With a seat the table may leave out `role`,
    /// `code` and `server`: the hook reads them from the panel once it runs.
    /// Without one all three are required. `None` when the table does not
    /// apply to this executable: `exe` defaults to `PES4.exe`, because
    /// `settings.exe` imports DINPUT8 too and must neither pair nor write
    /// `settings.dat`.
    pub fn compile(
        &self,
        exe_name: Option<&str>,
        role_env: Option<&str>,
        code_env: Option<&str>,
        server_env: Option<&str>,
        seat_env: Option<&str>,
    ) -> Result<Option<Pes4>, String> {
        let exe = self
            .exe
            .clone()
            .unwrap_or_else(|| vec!["PES4.exe".to_string()]);
        let applies = exe_name.is_some_and(|running| {
            exe.iter()
                .any(|wanted| wanted.eq_ignore_ascii_case(running))
        });

        let pick = |env: Option<&str>, file: &str| -> String {
            env.map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(file.trim())
                .to_string()
        };
        let seat_text = pick(seat_env, &self.seat);
        let seat = match seat_text.as_str() {
            "" => None,
            url => Some(SeatUrl::parse(url).ok_or_else(|| {
                format!("`pes4.seat` (or DNSHOOK_PES4_SEAT) `{url}` is not an http:// address")
            })?),
        };

        let role = pick(role_env, &self.role);
        let role = if role.is_empty() && seat.is_some() {
            None
        } else {
            Some(
                Role::parse(&role)
                    .map_err(|e| format!("in `pes4.role` (or DNSHOOK_PES4_ROLE): {e}"))?,
            )
        };
        let code = pick(code_env, &self.code);
        if !(code.is_empty() && seat.is_some()) && !valid_code(&code) {
            return Err(format!(
                "`pes4.code` (or DNSHOOK_PES4_CODE) `{code}` is not 1-32 letters, digits, '-', '_' or '.'"
            ));
        }
        let server_text = pick(server_env, &self.server);
        let server: Option<SocketAddrV4> = if server_text.is_empty() && seat.is_some() {
            None
        } else {
            Some(server_text.parse().map_err(|_| {
                format!("`pes4.server` (or DNSHOOK_PES4_SERVER) `{server_text}` is not an IPv4 address and port")
            })?)
        };
        let game_port = self.game_port.unwrap_or(DEFAULT_GAME_PORT);
        if game_port == 0 {
            return Err("`pes4.game_port` is 0".to_string());
        }
        let direct_ip = match (self.direct_ip.trim(), server) {
            ("", Some(server)) => *server.ip(),
            ("", None) => {
                return Err(
                    "`pes4.direct_ip` is needed when `pes4.server` is left to the seat".to_string(),
                )
            }
            (s, _) => s
                .parse()
                .map_err(|_| format!("`pes4.direct_ip` `{s}` is not an IPv4 address"))?,
        };
        if !applies {
            return Ok(None);
        }
        Ok(Some(Pes4 {
            role,
            code,
            server,
            game_port,
            direct_ip,
            settings: self
                .settings
                .clone()
                .unwrap_or_else(|| "settings.dat".to_string()),
            seat,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A settings image as the game writes it: format 2, a checksum, the
    /// default Direct IP 128.128.128.128 and port 5739, some name bytes.
    fn image() -> Vec<u8> {
        let mut v = vec![0u8; SETTINGS_LEN];
        v[0..2].copy_from_slice(&2u16.to_le_bytes());
        v[DIRECT_IP_AT..DIRECT_IP_AT + 4].copy_from_slice(&[128; 4]);
        v[PORT_AT..PORT_AT + 4].copy_from_slice(&5739u32.to_le_bytes());
        v[0x310..0x316].copy_from_slice(b"player");
        v[0x350..0x35c].copy_from_slice(b"MS UI Gothic");
        let sum = settings_checksum(&v);
        v[2..4].copy_from_slice(&sum.to_le_bytes());
        v
    }

    #[test]
    fn the_checksum_is_the_byte_sum_from_offset_four() {
        let mut v = vec![0u8; SETTINGS_LEN];
        v[0] = 0xff;
        v[2] = 0xff;
        v[3] = 0xff;
        assert_eq!(settings_checksum(&v), 0, "bytes 0-3 are not summed");
        v[4] = 1;
        v[SETTINGS_LEN - 1] = 0xff;
        assert_eq!(settings_checksum(&v), 0x100);
        let all = vec![0xffu8; SETTINGS_LEN];
        assert_eq!(
            settings_checksum(&all),
            ((0xff * (SETTINGS_LEN - 4)) % 0x10000) as u16,
            "wraps modulo 0x10000"
        );
    }

    #[test]
    fn writing_the_direct_ip_keeps_the_file_valid() {
        let mut v = image();
        assert_eq!(settings_check(&v), Ok(()));
        assert_eq!(settings_direct_ip(&v), Ipv4Addr::new(128, 128, 128, 128));
        assert_eq!(settings_port(&v), 5739);
        let before = v.clone();

        set_settings_direct_ip(&mut v, Ipv4Addr::new(203, 0, 113, 7)).unwrap();
        assert_eq!(settings_check(&v), Ok(()));
        assert_eq!(
            &v[DIRECT_IP_AT..DIRECT_IP_AT + 4],
            &[203, 0, 113, 7],
            "first octet in the lowest byte"
        );
        assert_eq!(settings_direct_ip(&v), Ipv4Addr::new(203, 0, 113, 7));
        let changed: Vec<usize> = (0..SETTINGS_LEN).filter(|i| v[*i] != before[*i]).collect();
        assert!(
            changed
                .iter()
                .all(|i| (2..4).contains(i) || (DIRECT_IP_AT..DIRECT_IP_AT + 4).contains(i)),
            "{changed:x?}"
        );
    }

    #[test]
    fn a_file_the_game_would_not_read_is_left_alone() {
        let mut short = vec![0u8; 100];
        assert!(set_settings_direct_ip(&mut short, Ipv4Addr::LOCALHOST).is_err());
        let mut v = image();
        v[0] = 3;
        assert!(settings_check(&v).is_err());
        assert!(set_settings_direct_ip(&mut v, Ipv4Addr::LOCALHOST).is_err());
        let mut v = image();
        v[0x320] ^= 1;
        assert!(settings_check(&v).unwrap_err().contains("checksum"));
        set_settings_direct_ip(&mut v, Ipv4Addr::LOCALHOST).unwrap();
        assert_eq!(settings_check(&v), Ok(()), "a stale checksum is repaired");
    }

    #[test]
    fn the_joiner_map_goes_both_ways_and_nowhere_else() {
        let dialled = SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 7), 5739);
        let relay = SocketAddrV4::new(Ipv4Addr::new(198, 51, 100, 9), 31042);
        let m = PeerMap { dialled, relay };
        assert_eq!(m.outbound(dialled), Some(relay));
        assert_eq!(
            m.outbound(SocketAddrV4::new(*dialled.ip(), 5740)),
            None,
            "another port is not the host"
        );
        assert_eq!(
            m.outbound(SocketAddrV4::new(Ipv4Addr::BROADCAST, 5739)),
            None,
            "the LAN search is left alone"
        );
        assert_eq!(
            m.inbound(relay),
            Some(dialled),
            "host packets appear to come from the dialled address"
        );
        assert_eq!(
            m.inbound(SocketAddrV4::new(*relay.ip(), 31043)),
            None,
            "the host end is not the joiner's"
        );
    }

    #[test]
    fn pairing_datagrams() {
        assert_eq!(pairing_request(Role::Host, "abc"), b"PAIR1 host abc");
        assert_eq!(pairing_request(Role::Join, "abc"), b"PAIR1 join abc");
        assert_eq!(parse_pairing_reply(b"PAIR1 wait"), Some(PairReply::Wait));
        assert_eq!(
            parse_pairing_reply(b"PAIR1 relay 198.51.100.9:31042"),
            Some(PairReply::Relay("198.51.100.9:31042".parse().unwrap()))
        );
        assert_eq!(
            parse_pairing_reply(b"PAIR1 error busy"),
            Some(PairReply::Error("busy".into()))
        );
        assert_eq!(parse_pairing_reply(b"PAIR1 relay nowhere"), None);
        assert_eq!(parse_pairing_reply(b"HELLO"), None);
    }

    #[test]
    fn the_punch_is_shorter_than_any_game_datagram() {
        assert!(PUNCH.len() < 16);
        assert!(is_punch(&PUNCH));
        assert!(!is_punch(&[0u8; 12]));
        assert!(!is_punch(&[0u8; 16]));
    }

    #[test]
    fn the_seat_url_and_its_reply() {
        let url = SeatUrl::parse("http://192.168.0.149:8080/pes4/seat/917309").unwrap();
        assert_eq!(
            (url.authority.as_str(), url.path.as_str()),
            ("192.168.0.149:8080", "/pes4/seat/917309")
        );
        assert!(url
            .request()
            .starts_with("GET /pes4/seat/917309 HTTP/1.0\r\nHost: 192.168.0.149\r\n"));
        assert_eq!(
            SeatUrl::parse("http://panel.example/pes4/seat/ab")
                .unwrap()
                .authority,
            "panel.example:80"
        );
        assert_eq!(
            SeatUrl::parse("https://panel.example/pes4/seat/ab"),
            None,
            "no TLS in the hook"
        );
        assert_eq!(SeatUrl::parse("http://panel:x/a"), None);

        let ok = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nrole=host\ncode=1b063a762b480436\nserver=127.0.0.1:15739\nopponent=p4third\n";
        assert_eq!(
            parse_seat_reply(ok),
            Some(SeatReply::Seat {
                role: Role::Host,
                code: "1b063a762b480436".into(),
                server: Some("127.0.0.1:15739".parse().unwrap())
            })
        );
        let none =
            b"HTTP/1.1 404 Not Found\r\n\r\nNo match; host or join one on the panel's PES4 page\n";
        assert_eq!(parse_seat_reply(none), Some(SeatReply::NoSeat(404)));
        assert_eq!(
            parse_seat_reply(b"HTTP/1.1 200 OK\r\n\r\nrole=host\ncode=a b\n"),
            None
        );
        assert_eq!(parse_seat_reply(b"garbage"), None);
    }

    fn raw(role: &str, code: &str) -> RawPes4 {
        RawPes4 {
            role: role.into(),
            code: code.into(),
            server: "203.0.113.7:15739".into(),
            ..Default::default()
        }
    }

    #[test]
    fn the_table_applies_to_pes4_only_and_the_environment_wins() {
        let p = raw("host", "m1")
            .compile(Some("pes4.EXE"), None, None, None, None)
            .unwrap()
            .unwrap();
        assert_eq!(p.role, Some(Role::Host));
        assert_eq!(p.game_port, 5739);
        assert_eq!(
            p.direct_ip,
            Ipv4Addr::new(203, 0, 113, 7),
            "defaults to the pairing service's address"
        );
        assert_eq!(p.settings, "settings.dat");
        assert_eq!(
            raw("host", "m1").compile(Some("settings.exe"), None, None, None, None),
            Ok(None)
        );
        assert_eq!(
            raw("host", "m1").compile(None, None, None, None, None),
            Ok(None)
        );

        let p = raw("", "")
            .compile(Some("PES4.exe"), Some("join"), Some("m2"), None, None)
            .unwrap()
            .unwrap();
        assert_eq!((p.role, p.code.as_str()), (Some(Role::Join), "m2"));
        let p = raw("host", "m1")
            .compile(Some("PES4.exe"), Some(""), Some(" "), None, None)
            .unwrap()
            .unwrap();
        assert_eq!(
            (p.role, p.code.as_str()),
            (Some(Role::Host), "m1"),
            "set but empty means the file's"
        );
    }

    #[test]
    fn a_bad_table_is_refused_by_name() {
        assert!(raw("", "m")
            .compile(Some("PES4.exe"), None, None, None, None)
            .unwrap_err()
            .contains("pes4.role"));
        assert!(raw("host", "a b")
            .compile(Some("PES4.exe"), None, None, None, None)
            .unwrap_err()
            .contains("pes4.code"));
        let mut r = raw("host", "m");
        r.server = "pairing.example:1".into();
        assert!(r
            .compile(Some("PES4.exe"), None, None, None, None)
            .unwrap_err()
            .contains("pes4.server"));
        let mut r = raw("join", "m");
        r.direct_ip = "1.2.3".into();
        assert!(r
            .compile(Some("PES4.exe"), None, None, None, None)
            .unwrap_err()
            .contains("pes4.direct_ip"));
    }
}

#[cfg(test)]
mod server_env_tests {
    use super::*;

    #[test]
    fn the_environment_names_the_pairing_service_over_the_file() {
        let raw = RawPes4 {
            role: "host".into(),
            code: "m1".into(),
            ..Default::default()
        };
        assert!(raw
            .compile(Some("PES4.exe"), None, None, None, None)
            .unwrap_err()
            .contains("DNSHOOK_PES4_SERVER"));
        let p = raw
            .compile(
                Some("PES4.exe"),
                None,
                None,
                Some("198.51.100.4:15739"),
                None,
            )
            .unwrap()
            .unwrap();
        assert_eq!(p.server, Some("198.51.100.4:15739".parse().unwrap()));
        assert_eq!(
            p.direct_ip,
            "198.51.100.4".parse::<Ipv4Addr>().unwrap(),
            "Direct IP follows it"
        );
    }

    #[test]
    fn a_seat_stands_in_for_role_code_and_server() {
        let seat = "http://192.168.0.149:8080/pes4/seat/917309";
        let bare = RawPes4 {
            direct_ip: "203.0.113.7".into(),
            seat: seat.into(),
            ..Default::default()
        };
        let p = bare
            .compile(Some("PES4.exe"), None, None, None, None)
            .unwrap()
            .unwrap();
        assert_eq!((p.role, p.code.as_str(), p.server), (None, "", None));
        assert_eq!(p.seat.as_ref().unwrap().path, "/pes4/seat/917309");
        assert_eq!(p.direct_ip, "203.0.113.7".parse::<Ipv4Addr>().unwrap());

        // The environment seat wins over the file's, and a bad one is named.
        let p = bare
            .compile(
                Some("PES4.exe"),
                None,
                None,
                None,
                Some("http://other:81/s"),
            )
            .unwrap()
            .unwrap();
        assert_eq!(p.seat.unwrap().authority, "other:81");
        assert!(bare
            .compile(Some("PES4.exe"), None, None, None, Some("ftp://x"))
            .unwrap_err()
            .contains("pes4.seat"));

        // Anything the table does give still applies.
        let p = RawPes4 {
            role: "join".into(),
            ..bare.clone()
        }
        .compile(Some("PES4.exe"), None, None, None, None)
        .unwrap()
        .unwrap();
        assert_eq!(p.role, Some(Role::Join));

        // Without Direct IP there is nothing to dial before the seat answers.
        let no_ip = RawPes4 {
            seat: seat.into(),
            ..Default::default()
        };
        assert!(no_ip
            .compile(Some("PES4.exe"), None, None, None, None)
            .unwrap_err()
            .contains("direct_ip"));
        // And a table with no seat still needs all three.
        assert!(RawPes4::default()
            .compile(Some("PES4.exe"), None, None, None, None)
            .is_err());
    }
}
