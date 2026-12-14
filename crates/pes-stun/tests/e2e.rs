//! A real client against a real socket.
//!
//! The encoding has its own tests. What is left is that a datagram in produces a
//! datagram out, and that the address reported is the one the request came from
//! rather than anything the server was configured with.
#![cfg(feature = "listener")]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use pes_stun::message::{attributes, ATTR_MAPPED_ADDRESS, ATTR_XOR_MAPPED_ADDRESS, MAGIC_COOKIE};
use tokio::net::UdpSocket;

async fn up() -> SocketAddr {
    let socket = UdpSocket::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = socket.local_addr().unwrap();
    drop(socket);
    pes_stun::serve(addr, Some("pes-stun".into()))
        .await
        .unwrap();
    addr
}

async fn ask(server: SocketAddr, request: &[u8]) -> (Vec<u8>, SocketAddr) {
    let client = UdpSocket::bind(("127.0.0.1", 0)).await.unwrap();
    let mine = client.local_addr().unwrap();
    client.send_to(request, server).await.unwrap();
    let mut buf = vec![0u8; 1500];
    let n = tokio::time::timeout(Duration::from_secs(15), client.recv(&mut buf))
        .await
        .expect("a binding request must be answered")
        .unwrap();
    buf.truncate(n);
    (buf, mine)
}

fn modern() -> Vec<u8> {
    let mut out = vec![0x00, 0x01, 0x00, 0x00];
    out.extend_from_slice(&MAGIC_COOKIE.to_be_bytes());
    out.extend_from_slice(&[0x7c; 12]);
    out
}

fn legacy() -> Vec<u8> {
    let mut out = vec![0x00, 0x01, 0x00, 0x00];
    out.extend_from_slice(&[0x3d; 16]);
    out
}

/// The whole point: a client learns the address a NAT gave its own socket.
#[tokio::test]
async fn a_client_is_told_the_address_its_datagram_came_from() {
    let server = up().await;
    let (response, mine) = ask(server, &modern()).await;

    let mapped = attributes(&response)
        .into_iter()
        .find(|a| a.kind == ATTR_MAPPED_ADDRESS)
        .expect("a mapped address");
    let port = u16::from_be_bytes([mapped.value[2], mapped.value[3]]);
    assert_eq!(
        port,
        mine.port(),
        "the client's own source port, not the server's"
    );
    assert_eq!(&mapped.value[4..8], &Ipv4Addr::LOCALHOST.octets());
    assert_eq!(mine.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
}

/// PES5 and PES6 predate RFC 5389, so this is the path those titles take.
#[tokio::test]
async fn a_legacy_client_is_answered_too() {
    let server = up().await;
    let (response, mine) = ask(server, &legacy()).await;
    assert_eq!(
        &response[4..20],
        &[0x3d; 16],
        "its sixteen-byte transaction id"
    );

    let kinds: Vec<u16> = attributes(&response).iter().map(|a| a.kind).collect();
    assert!(kinds.contains(&ATTR_MAPPED_ADDRESS));
    assert!(
        !kinds.contains(&ATTR_XOR_MAPPED_ADDRESS),
        "a client older than the attribute should not be sent it",
    );
    let mapped = &attributes(&response)[0].value;
    assert_eq!(u16::from_be_bytes([mapped[2], mapped[3]]), mine.port());
}

/// Stateless, so two clients get their own answers and nothing accumulates.
#[tokio::test]
async fn two_clients_each_get_their_own_address() {
    let server = up().await;
    let (first, first_addr) = ask(server, &modern()).await;
    let (second, second_addr) = ask(server, &modern()).await;
    assert_ne!(first_addr.port(), second_addr.port());

    let port_of = |response: &[u8]| {
        let mapped = attributes(response)
            .into_iter()
            .find(|a| a.kind == ATTR_MAPPED_ADDRESS)
            .unwrap();
        u16::from_be_bytes([mapped.value[2], mapped.value[3]])
    };
    assert_eq!(port_of(&first), first_addr.port());
    assert_eq!(port_of(&second), second_addr.port());
}

/// A datagram that is not STUN gets nothing, so the port can be shared and a
/// scan costs one parse.
#[tokio::test]
async fn a_datagram_that_is_not_stun_is_ignored() {
    let server = up().await;
    let client = UdpSocket::bind(("127.0.0.1", 0)).await.unwrap();
    client.send_to(b"hello?", server).await.unwrap();
    let mut buf = vec![0u8; 1500];
    let got = tokio::time::timeout(Duration::from_millis(300), client.recv(&mut buf)).await;
    assert!(got.is_err(), "nothing should come back");
}

/// A NAT-behaviour probe needs somewhere to send its second test, and it learns
/// where from the first response. This is the whole reason the alternate socket
/// set exists, so it is checked against real sockets rather than the encoder.
#[tokio::test]
async fn an_alternate_address_is_announced_and_actually_answers() {
    let (primary, alternate) = two_ports().await;
    pes_stun::server::serve_with_alternate(primary, alternate, Some("pes-stun".into()))
        .await
        .unwrap();

    let (response, _) = ask(primary, &modern()).await;
    let other = attributes(&response)
        .into_iter()
        .find(|a| a.kind == pes_stun::message::ATTR_OTHER_ADDRESS)
        .expect("the first response must name an alternate address");
    let port = u16::from_be_bytes([other.value[2], other.value[3]]);
    assert_eq!(
        port,
        alternate.port(),
        "the announced port must be the one bound"
    );

    // The announced address has to answer, or the probe stalls on a timeout
    // instead of learning anything.
    let announced = SocketAddr::new(primary.ip(), port);
    let (second, _) = ask(announced, &modern()).await;
    assert!(
        attributes(&second)
            .iter()
            .any(|a| a.kind == ATTR_MAPPED_ADDRESS),
        "the alternate socket must answer binding requests too",
    );
}

/// A `CHANGE-REQUEST` asking for a different port must be answered from that
/// port. A client reads the source address of what comes back, so answering
/// from the wrong socket makes it conclude a NAT type it does not have.
#[tokio::test]
async fn a_change_request_is_answered_from_the_other_socket() {
    let (primary, alternate) = two_ports().await;
    pes_stun::server::serve_with_alternate(primary, alternate, Some("pes-stun".into()))
        .await
        .unwrap();

    let mut request = vec![0x00, 0x01, 0x00, 0x08];
    request.extend_from_slice(&MAGIC_COOKIE.to_be_bytes());
    request.extend_from_slice(&[0x5e; 12]);
    request.extend_from_slice(&[0x00, 0x03, 0x00, 0x04]);
    request.extend_from_slice(&[0x00, 0x00, 0x00, pes_stun::message::CHANGE_PORT]);

    let client = UdpSocket::bind(("127.0.0.1", 0)).await.unwrap();
    client.send_to(&request, primary).await.unwrap();
    let mut buf = vec![0u8; 1500];
    let (_, from) = tokio::time::timeout(Duration::from_secs(15), client.recv_from(&mut buf))
        .await
        .expect("a change-request must be answered")
        .unwrap();
    assert_eq!(
        from.port(),
        alternate.port(),
        "the response must come from the port the client asked for",
    );
}

/// Two free ports on loopback. Bound and dropped rather than guessed, because a
/// guessed port collides with whatever else is running and the failure looks
/// like a protocol bug.
async fn two_ports() -> (SocketAddr, SocketAddr) {
    let one = UdpSocket::bind(("127.0.0.1", 0)).await.unwrap();
    let two = UdpSocket::bind(("127.0.0.1", 0)).await.unwrap();
    let (a, b) = (one.local_addr().unwrap(), two.local_addr().unwrap());
    drop(one);
    drop(two);
    (a, b)
}

/// A socket bound to the wildcard reports `0.0.0.0` as its own address, and
/// a client told the response came from there has been told nothing true.
#[tokio::test]
async fn a_wildcard_listener_announces_its_advertised_address_or_none() {
    let origin_of = |response: &[u8]| {
        attributes(response)
            .into_iter()
            .find(|a| a.kind == pes_stun::message::ATTR_RESPONSE_ORIGIN)
            .map(|a| a.value)
    };

    let plain = wildcard_port().await;
    pes_stun::serve(plain, None).await.unwrap();
    let (response, _) = ask(
        SocketAddr::new(Ipv4Addr::LOCALHOST.into(), plain.port()),
        &modern(),
    )
    .await;
    assert_eq!(
        origin_of(&response),
        None,
        "no advertised address, so no origin"
    );
    assert!(
        !attributes(&response)
            .iter()
            .any(|a| a.kind == pes_stun::message::ATTR_SOURCE_ADDRESS),
        "nor its RFC 3489 spelling",
    );

    let advertised = wildcard_port().await;
    let public = Ipv4Addr::new(203, 0, 113, 7);
    let options = pes_stun::server::Options {
        advertise: Some(public.into()),
        ..Default::default()
    };
    pes_stun::server::serve_with(advertised, None, options)
        .await
        .unwrap();
    let (response, _) = ask(
        SocketAddr::new(Ipv4Addr::LOCALHOST.into(), advertised.port()),
        &modern(),
    )
    .await;
    let origin = origin_of(&response).expect("the advertised address as the origin");
    assert_eq!(
        u16::from_be_bytes([origin[2], origin[3]]),
        advertised.port()
    );
    assert_eq!(&origin[4..8], &public.octets());
}

/// A forged source address earns its victim at most the allowance, however
/// many requests name it.
#[tokio::test]
async fn responses_to_one_address_are_limited() {
    let server = {
        let socket = UdpSocket::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = socket.local_addr().unwrap();
        drop(socket);
        addr
    };
    let options = pes_stun::server::Options {
        responses_per_sec: 3,
        ..Default::default()
    };
    pes_stun::server::serve_with(server, None, options)
        .await
        .unwrap();

    let client = UdpSocket::bind(("127.0.0.1", 0)).await.unwrap();
    for _ in 0..10 {
        client.send_to(&modern(), server).await.unwrap();
    }
    let mut buf = vec![0u8; 1500];
    let mut answered = 0;
    while tokio::time::timeout(Duration::from_millis(300), client.recv(&mut buf))
        .await
        .is_ok()
    {
        answered += 1;
    }
    assert_eq!(answered, 3);

    // The allowance comes back the next second.
    tokio::time::sleep(Duration::from_millis(800)).await;
    let (response, _) = ask(server, &modern()).await;
    assert!(attributes(&response)
        .iter()
        .any(|a| a.kind == ATTR_MAPPED_ADDRESS));
}

async fn wildcard_port() -> SocketAddr {
    let socket = UdpSocket::bind(("0.0.0.0", 0)).await.unwrap();
    let addr = socket.local_addr().unwrap();
    drop(socket);
    addr
}

/// With `echo_other`, a datagram that is not a binding request comes back
/// unchanged.
#[tokio::test]
async fn an_echo_server_sends_other_datagrams_back() {
    let socket = UdpSocket::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = socket.local_addr().unwrap();
    drop(socket);
    pes_stun::server::serve_with(
        addr,
        None,
        pes_stun::server::Options {
            echo_other: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let datagram = vec![0x42; 24];
    let (back, _) = ask(addr, &datagram).await;
    assert_eq!(back, datagram);
}

/// The round-trip responder answers a hello with numbered probes.
#[tokio::test]
async fn the_rtt_responder_probes_a_client_that_says_hello() {
    let socket = UdpSocket::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = socket.local_addr().unwrap();
    drop(socket);
    pes_stun::server::serve_rtt(addr).await.unwrap();
    let (first, _) = ask(addr, b"RTT-HELLO").await;
    assert_eq!(first, b"RTT-PROBE 0");
}
