//! Two simulated PES4 clients paired through the pairing service and played
//! through the relay pair it hands out, with the hook's own encoder, address
//! map and `settings.dat` writer (`pes_dnshook::pes4`).
//!
//! The datagrams are shaped as `docs/pes4-network.md` reads them from the 1.10
//! client: a 16-byte header, the 64-byte join request (0x8c66e0), the 84-byte
//! raw join reply (0x452d00) that the host sends from a fresh unbound socket
//! (0x40e220). What a client does with them is not simulated; what is checked
//! is where each datagram arrives and from which address, which is what the
//! client's own source check (0x8c6cf0) rests on.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;

use pes_dnshook::pes4::{
    is_punch, pairing_request, parse_pairing_reply, set_settings_direct_ip, settings_checksum,
    settings_direct_ip, PairReply, RawPes4, Role, PUNCH, SETTINGS_LEN,
};
use pes_relay::rendezvous::{serve, Rendezvous, Settings};
use pes_relay::Relay;
use tokio::net::UdpSocket;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(15);

fn localhost() -> IpAddr {
    IpAddr::V4(Ipv4Addr::LOCALHOST)
}

fn v4(addr: SocketAddr) -> SocketAddrV4 {
    match addr {
        SocketAddr::V4(a) => a,
        SocketAddr::V6(_) => panic!("loopback is IPv4 here"),
    }
}

/// One ask, the way the hook's pairing thread asks: a request, one answer.
async fn ask(service: SocketAddr, role: Role, code: &str) -> PairReply {
    let socket = UdpSocket::bind((localhost(), 0)).await.unwrap();
    socket
        .send_to(&pairing_request(role, code), service)
        .await
        .unwrap();
    let mut buf = [0u8; 256];
    let n = timeout(WAIT, socket.recv(&mut buf))
        .await
        .expect("the service answers")
        .unwrap();
    parse_pairing_reply(&buf[..n]).expect("a pairing reply")
}

async fn recv_from(socket: &UdpSocket) -> (Vec<u8>, SocketAddrV4) {
    let mut buf = [0u8; 2048];
    let (n, from) = timeout(WAIT, socket.recv_from(&mut buf))
        .await
        .expect("a datagram arrives")
        .unwrap();
    (buf[..n].to_vec(), v4(from))
}

async fn nothing_arrives(socket: &UdpSocket) -> bool {
    let mut buf = [0u8; 2048];
    timeout(Duration::from_millis(300), socket.recv_from(&mut buf))
        .await
        .is_err()
}

/// A header and payload as 0x8c6aa0 builds them: destination, source, sequence,
/// the payload's signed byte sum, flags, length.
fn datagram(to: u16, from: u16, sequence: u32, payload: &[u8]) -> Vec<u8> {
    let sum = payload
        .iter()
        .fold(0i16, |s, b| s.wrapping_add(i16::from(*b as i8)));
    let mut v = Vec::with_capacity(16 + payload.len());
    v.extend_from_slice(&to.to_le_bytes());
    v.extend_from_slice(&from.to_le_bytes());
    v.extend_from_slice(&sequence.to_le_bytes());
    v.extend_from_slice(&sum.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    v.extend_from_slice(payload);
    v
}

fn name32(name: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    out[..name.len()].copy_from_slice(name.as_bytes());
    out
}

/// The join request: type 3, version 2, the queue flag the menu sets, a name.
fn join_request() -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(&3u16.to_le_bytes());
    p.extend_from_slice(&0u16.to_le_bytes());
    p.extend_from_slice(&0u32.to_le_bytes());
    p.extend_from_slice(&2u32.to_le_bytes());
    p.extend_from_slice(&1u32.to_le_bytes());
    p.extend_from_slice(&name32("joiner"));
    let d = datagram(999, 0, 1, &p);
    assert_eq!(d.len(), 64);
    d
}

/// The raw join reply: type 4, result 1 (accepted), the joiner's id, two
/// names, two addresses (the host as 0xffffffff, the joiner as the source the
/// host saw), two ids.
fn join_reply(joiner_seen_at: Ipv4Addr) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(&4u16.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&2i32.to_le_bytes());
    v.extend_from_slice(&name32("host"));
    v.extend_from_slice(&name32("joiner"));
    v.extend_from_slice(&u32::MAX.to_le_bytes());
    v.extend_from_slice(&joiner_seen_at.octets());
    v.extend_from_slice(&1i16.to_le_bytes());
    v.extend_from_slice(&2i16.to_le_bytes());
    assert_eq!(v.len(), 84);
    v
}

#[tokio::test]
async fn two_pes4_clients_meet_through_the_pairing_service_and_the_relay() {
    let relay = Relay::new(localhost(), localhost(), 44100..=44109);
    let service_socket = UdpSocket::bind((localhost(), 0)).await.unwrap();
    let service = service_socket.local_addr().unwrap();
    tokio::spawn(serve(
        service_socket,
        Rendezvous::new(relay, Settings::default()),
    ));

    // Both hooks read the same table; the environment makes one the joiner.
    let table = RawPes4 {
        role: "host".into(),
        code: "friday".into(),
        server: service.to_string(),
        ..Default::default()
    };
    let host_cfg = table
        .compile(Some("PES4.exe"), None, None, None, None)
        .unwrap()
        .unwrap();
    let join_cfg = table
        .compile(Some("PES4.exe"), Some("join"), None, None, None)
        .unwrap()
        .unwrap();
    assert_eq!(
        (host_cfg.role, join_cfg.role),
        (Some(Role::Host), Some(Role::Join))
    );

    // The joiner's hook writes the Direct IP before the game starts; the game
    // will dial that address on the game port.
    let mut settings = vec![0u8; SETTINGS_LEN];
    settings[0] = 2;
    set_settings_direct_ip(&mut settings, join_cfg.direct_ip).unwrap();
    assert_eq!(
        u16::from_le_bytes([settings[2], settings[3]]),
        settings_checksum(&settings)
    );
    let dialled_ip = settings_direct_ip(&settings);

    // The host starts first and waits.
    assert_eq!(ask(service, Role::Host, "friday").await, PairReply::Wait);
    let host_game = UdpSocket::bind((localhost(), 0)).await.unwrap();

    // The joiner arrives; both are paired.
    let PairReply::Relay(joiner_end) = ask(service, Role::Join, "friday").await else {
        panic!("the joiner pairs")
    };
    let PairReply::Relay(host_end) = ask(service, Role::Host, "friday").await else {
        panic!("the host pairs")
    };
    assert_ne!(joiner_end, host_end);
    let map = join_cfg.peer_map(joiner_end);
    assert_eq!(
        map.dialled,
        SocketAddrV4::new(dialled_ip, join_cfg.game_port),
        "the map keys on what the game dials"
    );

    // The host's hook punches from the game socket, latching the host.
    host_game.send_to(&PUNCH, host_end).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    // The joiner's game dials the Direct IP; its hook sends to the relay.
    let joiner_game = UdpSocket::bind((localhost(), 0)).await.unwrap();
    let dest = map
        .outbound(map.dialled)
        .expect("the dialled address is mapped");
    joiner_game.send_to(&join_request(), dest).await.unwrap();
    let (got, from) = recv_from(&host_game).await;
    assert_eq!(got, join_request());
    assert_eq!(
        from, host_end,
        "the host sees the joiner at the relay's host end and records that address"
    );

    // The accept from a fresh socket, as the client sends it (0x40e220): the
    // relay latched the game socket's port, so this is dropped.
    let fresh = UdpSocket::bind((localhost(), 0)).await.unwrap();
    let reply = join_reply(*from.ip());
    fresh.send_to(&reply, from).await.unwrap();
    assert!(
        nothing_arrives(&joiner_game).await,
        "a reply from an unlatched port must not reach the joiner"
    );

    // The host's hook sends it through the game socket instead.
    host_game.send_to(&reply, from).await.unwrap();
    let (got, source) = recv_from(&joiner_game).await;
    assert_eq!(got, reply);
    assert_eq!(source, joiner_end);
    let shown = map
        .inbound(source)
        .expect("the relay's joiner end is mapped back");
    assert_eq!(
        *shown.ip(),
        dialled_ip,
        "the joiner sees the host at the IPv4 it dialled, which 0x8c6cf0 requires"
    );

    // Session traffic both ways from here: the member list, a keepalive answer.
    let members = datagram(0xffff, 1, 2, &[5, 0, 1, 2, 3]);
    host_game.send_to(&members, from).await.unwrap();
    let (got, source) = recv_from(&joiner_game).await;
    assert_eq!((got, map.inbound(source)), (members, Some(map.dialled)));
    let keepalive = datagram(999, 2, 2, &[2, 0, 9, 9, 9, 9]);
    joiner_game.send_to(&keepalive, dest).await.unwrap();
    let (got, source) = recv_from(&host_game).await;
    assert_eq!((got, source), (keepalive, host_end));

    // A punch sent while the joiner is latched reaches the joiner, whose hook
    // recognises and drops it.
    host_game.send_to(&PUNCH, host_end).await.unwrap();
    let (got, _) = recv_from(&joiner_game).await;
    assert!(is_punch(&got));

    // Asking again later answers the same ends while the pair lives.
    assert_eq!(
        ask(service, Role::Host, "friday").await,
        PairReply::Relay(host_end)
    );
    assert_eq!(
        ask(service, Role::Join, "friday").await,
        PairReply::Relay(joiner_end)
    );
}
