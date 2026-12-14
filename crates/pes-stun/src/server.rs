//! The UDP listener.
//!
//! No state is kept: a binding request is answered from the address it arrived
//! from and nothing is remembered, so this scales with the socket rather than
//! with the number of players.
//!
//! # Why more than one socket
//!
//! A client that only wants its own address needs one socket. A client running
//! a NAT-behaviour probe needs the server to listen on a second address and to
//! say so, because the probe's later tests are sent to that second address.
//! Konami's NTL library runs such a probe - `MappingTestI` through
//! `MappingTestIII`, `FilteringTestI` and `FilteringTestII` - and PES 2017
//! stops after a single exchange against a single-socket server.
//!
//! So this binds the RFC 3489 socket set when a deployment gives it an
//! alternate address: the four combinations of two addresses and two ports, or
//! two sockets when the alternate differs only in port. An operator with one
//! public address gets the two-socket set, which supports the port-related
//! tests and not the address-related ones. That is a real limitation of having
//! one address and not a shortcut taken here.

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;

use crate::limit::{Limiter, Verdict};
use crate::message::{BindingRequest, ParseError};

pub use crate::limit::DEFAULT_RESPONSES_PER_SEC;

/// Largest datagram this will read.
///
/// A binding request is 20 bytes plus optional attributes. Anything approaching
/// this is not a STUN client, and reading it costs nothing to cap.
pub const MAX_DATAGRAM: usize = 1500;

/// The default STUN port, for a deployment that has not chosen one.
///
/// Not what the game clients use - they resolve a hostname and use whatever port
/// the client has compiled in - but the right default for anything else that
/// looks for a STUN server.
pub const DEFAULT_PORT: u16 = 3478;

/// What a listener says about itself and how much it answers, beyond the
/// addresses it binds.
#[derive(Debug, Clone)]
pub struct Options {
    /// Sent as an informational attribute; `None` announces nothing.
    pub software: Option<String>,
    /// The address clients reach this server at. A socket bound to the
    /// wildcard does not know which of the host's addresses a request arrived
    /// on, so it announces this as the response's origin, or no origin at all
    /// when this is `None`.
    pub advertise: Option<IpAddr>,
    /// The address announced in place of a socket's own when that is a LAN
    /// address (private, link-local or loopback), for a server bound to a
    /// LAN address behind a forwarded port. `None` announces the socket's
    /// own address.
    pub public: Option<IpAddr>,
    /// Split horizon: the server's LAN address. When set, the address
    /// announced follows where the request came from: loopback gets
    /// `127.0.0.1`, a private or link-local source this LAN address, and
    /// anything else the public (or advertised) address.
    pub lan: Option<IpAddr>,
    /// Responses one source address may be sent per second. See
    /// [`DEFAULT_RESPONSES_PER_SEC`].
    pub responses_per_sec: u32,
    /// Send back any datagram of 20 bytes or more that is not a binding
    /// request. Off by default:
    /// no client here has been seen to need it.
    pub echo_other: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            software: None,
            advertise: None,
            public: None,
            lan: None,
            responses_per_sec: DEFAULT_RESPONSES_PER_SEC,
            echo_other: false,
        }
    }
}

/// Serve binding requests on `addr` until the task is dropped.
///
/// `software` is sent as an informational attribute; `None` announces nothing.
///
/// This announces no alternate address, so a client probing NAT behaviour gets
/// as far as learning its own address and no further. See
/// [`serve_with_alternate`].
pub async fn serve(addr: SocketAddr, software: Option<String>) -> std::io::Result<()> {
    serve_with(
        addr,
        None,
        Options {
            software,
            ..Options::default()
        },
    )
    .await
}

/// Serve binding requests on `primary` and on the RFC 3489 socket set implied
/// by `alternate`.
///
/// `alternate` must be an address this process can actually bind, and the
/// client must be able to route to it. Announcing an address that does not
/// answer is worse than announcing none, because the client waits out a timeout
/// on every test instead of skipping them.
pub async fn serve_with_alternate(
    primary: SocketAddr,
    alternate: SocketAddr,
    software: Option<String>,
) -> std::io::Result<()> {
    serve_with(
        primary,
        Some(alternate),
        Options {
            software,
            ..Options::default()
        },
    )
    .await
}

/// Serve binding requests on `primary`, and on the socket set implied by
/// `alternate` when there is one, as `options` says.
pub async fn serve_with(
    primary: SocketAddr,
    alternate: Option<SocketAddr>,
    options: Options,
) -> std::io::Result<()> {
    // One count per source address across every socket, since a flood aimed
    // at an address can be sent to any of them.
    let limiter = Arc::new(Mutex::new(Limiter::new(options.responses_per_sec)));
    let shared = Arc::new(Shared {
        software: options.software,
        advertise: options.advertise,
        public: options.public,
        lan: options.lan,
        echo_other: options.echo_other,
        limiter,
    });

    let Some(alternate) = alternate else {
        let socket = Arc::new(UdpSocket::bind(primary).await?);
        tracing::info!(addr = %primary, "stun listening");
        let all = Arc::new(vec![(primary, socket.clone())]);
        spawn_reader(socket, primary, None, all, shared);
        return Ok(());
    };

    // The four combinations, deduplicated: an alternate that differs only in
    // port produces two distinct addresses, not four.
    let corners = [
        primary,
        SocketAddr::new(primary.ip(), alternate.port()),
        SocketAddr::new(alternate.ip(), primary.port()),
        alternate,
    ];
    let mut bound: Vec<(SocketAddr, Arc<UdpSocket>)> = Vec::new();
    for corner in corners {
        if bound.iter().any(|(addr, _)| *addr == corner) {
            continue;
        }
        bound.push((corner, Arc::new(UdpSocket::bind(corner).await?)));
    }
    tracing::info!(
        addr = %primary, %alternate, sockets = bound.len(),
        "stun listening, announcing an alternate address"
    );

    let all: Arc<Vec<(SocketAddr, Arc<UdpSocket>)>> = Arc::new(bound.clone());
    for (addr, socket) in bound {
        // What this socket tells a client to try next: the corner diagonally
        // opposite, which differs in both address and port.
        let other = SocketAddr::new(
            if addr.ip() == primary.ip() {
                alternate.ip()
            } else {
                primary.ip()
            },
            if addr.port() == primary.port() {
                alternate.port()
            } else {
                primary.port()
            },
        );
        spawn_reader(socket, addr, Some(other), all.clone(), shared.clone());
    }
    Ok(())
}

/// What every socket of one listener shares.
struct Shared {
    software: Option<String>,
    advertise: Option<IpAddr>,
    public: Option<IpAddr>,
    lan: Option<IpAddr>,
    echo_other: bool,
    limiter: Arc<Mutex<Limiter>>,
}

/// Whether an address is one only a local network reaches.
pub fn is_lan(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local() || v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

impl Shared {
    /// `addr` as a client at `from` should be told it. See
    /// [`Options::public`] and [`Options::lan`]; otherwise a wildcard-bound
    /// socket announces the advertised address, and nothing when there is
    /// none.
    fn announce(&self, addr: SocketAddr, from: SocketAddr) -> Option<SocketAddr> {
        let outside = self.public.or(self.advertise);
        if let Some(lan) = self.lan {
            let ip = match from.ip() {
                ip if ip.is_loopback() => IpAddr::from([127, 0, 0, 1]),
                ip if is_lan(ip) => lan,
                _ => outside.unwrap_or(addr.ip()),
            };
            return (!ip.is_unspecified()).then_some(SocketAddr::new(ip, addr.port()));
        }
        if addr.ip().is_unspecified() {
            return outside.map(|ip| SocketAddr::new(ip, addr.port()));
        }
        match self.public {
            Some(public) if is_lan(addr.ip()) => Some(SocketAddr::new(public, addr.port())),
            _ => Some(addr),
        }
    }
}

/// Read and answer on one socket forever.
///
/// `all` is every socket this server bound, because a `CHANGE-REQUEST` is
/// answered from a different one than it arrived on, and the client checks the
/// source address of what comes back.
fn spawn_reader(
    socket: Arc<UdpSocket>,
    own: SocketAddr,
    other: Option<SocketAddr>,
    all: Arc<Vec<(SocketAddr, Arc<UdpSocket>)>>,
    shared: Arc<Shared>,
) {
    tokio::spawn(async move {
        // An experiment, not a setting a deployment should need: it exists to
        // find out whether a Konami client requires its own vendor attributes
        // back before it will treat the network test as passed.
        let echo_vendor = std::env::var_os("PES_STUN_ECHO_VENDOR").is_some();
        let mut buf = vec![0u8; MAX_DATAGRAM];
        let mut failures = 0u32;
        loop {
            let (n, from) = match socket.recv_from(&mut buf).await {
                Ok(received) => received,
                Err(error) => {
                    failures = failures.saturating_add(1);
                    let delay = retry_delay(error.kind(), failures);
                    if delay.is_zero() {
                        tracing::debug!(on = %own, %error, "stun receive interrupted");
                    } else {
                        // Every doubling, so a socket failing every call shows
                        // in the log without filling it.
                        if failures.is_power_of_two() {
                            tracing::warn!(on = %own, %error, failures, "stun receive failed");
                        }
                        tokio::time::sleep(delay).await;
                    }
                    continue;
                }
            };
            failures = 0;
            let request = match BindingRequest::parse(&buf[..n]) {
                Ok(request) => request,
                Err(_) if shared.echo_other && n >= 20 => {
                    let admitted = matches!(
                        shared
                            .limiter
                            .lock()
                            .expect("not poisoned")
                            .admit(from.ip(), Instant::now()),
                        Verdict::Admitted
                    );
                    if admitted {
                        let _ = socket.send_to(&buf[..n], from).await;
                    }
                    continue;
                }
                // Not answered, and not silent either: a datagram that is not a
                // binding request on this port is either a port scan or a client
                // this crate does not understand, and only the second is worth
                // acting on. Debug rather than warn, because the first is
                // constant on a public address.
                Err(ParseError::NotStun) => continue,
                Err(e) => {
                    tracing::debug!(%from, "not a binding request: {e}");
                    continue;
                }
            };

            // Konami's clients send vendor attributes nothing here understands.
            // Echoing them is not STUN and is off unless a deployment asks: see
            // [`crate::message::KONAMI_VENDOR_ATTRIBUTES`].
            let echoed: Vec<crate::message::Attribute> = if echo_vendor {
                crate::message::attributes(&buf[..n])
                    .into_iter()
                    .filter(|a| crate::message::KONAMI_VENDOR_ATTRIBUTES.contains(&a.kind))
                    .collect()
            } else {
                Vec::new()
            };

            // A NAT-behaviour probe is a sequence of requests whose shape is
            // the diagnosis: how many arrive, on which socket, and what each
            // asked to have changed. None of that is visible from a reply that
            // works, so it is logged rather than reconstructed afterwards.
            tracing::debug!(
                %from,
                on = %own,
                change_ip = request.change.ip,
                change_port = request.change.port,
                "binding request",
            );

            match shared
                .limiter
                .lock()
                .expect("not poisoned")
                .admit(from.ip(), Instant::now())
            {
                Verdict::Admitted => {}
                Verdict::Refused { first } => {
                    if first {
                        tracing::info!(%from, "stun responses to this address limited for the rest of the second");
                    }
                    continue;
                }
            }

            let (reply_from, reply_on) = match responder(&request, own, other, &all) {
                Some(pair) => pair,
                // The client asked to be answered from an address this server
                // does not have. RFC 3489 says to reject rather than answer from
                // the wrong one, because answering from the wrong one makes the
                // client conclude a NAT type it does not have.
                None => {
                    tracing::debug!(%from, "change-request names an address not bound");
                    continue;
                }
            };
            let response = crate::message::binding_response_full(
                &request,
                from,
                shared.software.as_deref(),
                &echoed,
                shared.announce(reply_from, from),
                other.and_then(|other| shared.announce(other, from)),
            );
            if reply_on.send_to(&response, from).await.is_err() {
                // A send failure on a connectionless socket says nothing about
                // the next datagram, so it is not fatal.
                tracing::debug!(%from, "stun response could not be sent");
            }
        }
    });
}

/// Pick the socket a request should be answered from.
///
/// Without a `CHANGE-REQUEST` that is the socket it arrived on. With one it is
/// the socket whose address differs in whichever of address and port the client
/// asked to have changed.
fn responder(
    request: &BindingRequest,
    own: SocketAddr,
    other: Option<SocketAddr>,
    all: &[(SocketAddr, Arc<UdpSocket>)],
) -> Option<(SocketAddr, Arc<UdpSocket>)> {
    let here = all.iter().find(|(addr, _)| *addr == own)?;
    if !request.change.asked_for_anything() {
        return Some((here.0, here.1.clone()));
    }
    let other = other?;
    let wanted = SocketAddr::new(
        if request.change.ip {
            other.ip()
        } else {
            own.ip()
        },
        if request.change.port {
            other.port()
        } else {
            own.port()
        },
    );
    all.iter()
        .find(|(addr, _)| *addr == wanted)
        .map(|(addr, s)| (*addr, s.clone()))
}

/// How long to wait after the `failures`th receive error in a row.
///
/// None for the kinds that report something about an earlier datagram, such as
/// an ICMP unreachable for a response sent to a client that has gone; the next
/// receive is unaffected. Any other kind might recur on every call, so it is
/// backed off, doubling from 20ms to a ceiling of 640ms. A receive error on a
/// UDP socket that is still open does not mean the socket is finished, so none
/// ends the loop.
fn retry_delay(kind: std::io::ErrorKind, failures: u32) -> Duration {
    use std::io::ErrorKind;
    match kind {
        ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused | ErrorKind::Interrupted => {
            Duration::ZERO
        }
        _ => Duration::from_millis(10u64 << failures.clamp(1, 6)),
    }
}

/// A round-trip responder on its own UDP port, the protocol one community
/// server's launcher used: a client sends `RTT-HELLO`, is sent `RTT-PROBE 0`
/// to `RTT-PROBE 19` a quarter second apart (once a minute at most per
/// address), echoes each back, and every round trip is logged.
pub async fn serve_rtt(addr: SocketAddr) -> std::io::Result<()> {
    let socket = Arc::new(UdpSocket::bind(addr).await?);
    tracing::info!(%addr, "rtt responder listening");
    tokio::spawn(async move {
        let pending: Arc<Mutex<std::collections::HashMap<(SocketAddr, u32), Instant>>> =
            Default::default();
        let mut probed: std::collections::HashMap<SocketAddr, Instant> = Default::default();
        let mut buf = vec![0u8; 2048];
        loop {
            let Ok((n, from)) = socket.recv_from(&mut buf).await else {
                continue;
            };
            let data = &buf[..n];
            if data.starts_with(b"RTT-HELLO") {
                let now = Instant::now();
                if probed
                    .get(&from)
                    .is_some_and(|t| now.duration_since(*t).as_secs() < 60)
                {
                    continue;
                }
                probed.insert(from, now);
                probed.retain(|_, t| now.duration_since(*t).as_secs() < 60);
                let (socket, pending) = (socket.clone(), pending.clone());
                tokio::spawn(async move {
                    for i in 0..20u32 {
                        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                        pending
                            .lock()
                            .expect("not poisoned")
                            .insert((from, i), Instant::now());
                        let _ = socket
                            .send_to(format!("RTT-PROBE {i}").as_bytes(), from)
                            .await;
                    }
                });
            } else if let Some(rest) = data.strip_prefix(b"RTT-PROBE ") {
                let Some(i) = std::str::from_utf8(rest)
                    .ok()
                    .and_then(|t| t.trim().parse::<u32>().ok())
                else {
                    continue;
                };
                if let Some(sent) = pending.lock().expect("not poisoned").remove(&(from, i)) {
                    tracing::info!(%from, probe = i, rtt_ms = sent.elapsed().as_secs_f64() * 1000.0, "rtt");
                }
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;
    use std::time::Duration;

    use super::retry_delay;

    #[test]
    fn a_client_going_away_does_not_slow_the_next_receive() {
        for kind in [
            ErrorKind::ConnectionReset,
            ErrorKind::ConnectionRefused,
            ErrorKind::Interrupted,
        ] {
            assert_eq!(retry_delay(kind, 1), Duration::ZERO, "{kind:?}");
        }
    }

    fn shared(public: Option<&str>, lan: Option<&str>, advertise: Option<&str>) -> super::Shared {
        super::Shared {
            software: None,
            advertise: advertise.map(|a| a.parse().unwrap()),
            public: public.map(|a| a.parse().unwrap()),
            lan: lan.map(|a| a.parse().unwrap()),
            echo_other: false,
            limiter: std::sync::Arc::new(std::sync::Mutex::new(super::Limiter::new(10))),
        }
    }

    #[test]
    fn a_lan_bound_socket_announces_the_public_address() {
        let s = shared(Some("203.0.113.5"), None, None);
        let from = "198.51.100.1:5000".parse().unwrap();
        assert_eq!(
            s.announce("192.168.1.10:3478".parse().unwrap(), from),
            Some("203.0.113.5:3478".parse().unwrap())
        );
        assert_eq!(
            s.announce("203.0.113.9:3478".parse().unwrap(), from),
            Some("203.0.113.9:3478".parse().unwrap())
        );
        assert_eq!(
            shared(None, None, None).announce("192.168.1.10:3478".parse().unwrap(), from),
            Some("192.168.1.10:3478".parse().unwrap())
        );
    }

    #[test]
    fn split_horizon_answers_by_where_the_request_came_from() {
        let s = shared(Some("203.0.113.5"), Some("192.168.1.10"), None);
        let own = "0.0.0.0:3478".parse().unwrap();
        let told = |from: &str| {
            s.announce(own, from.parse().unwrap())
                .unwrap()
                .ip()
                .to_string()
        };
        assert_eq!(told("127.0.0.1:9"), "127.0.0.1");
        assert_eq!(told("10.0.0.7:9"), "192.168.1.10");
        assert_eq!(told("169.254.3.4:9"), "192.168.1.10");
        assert_eq!(told("198.51.100.1:9"), "203.0.113.5");
    }

    #[test]
    fn a_repeating_error_backs_off_to_a_ceiling() {
        assert!(
            retry_delay(ErrorKind::Other, 1) > Duration::ZERO,
            "a failure that may recur must not spin"
        );
        assert_eq!(
            retry_delay(ErrorKind::Other, u32::MAX),
            Duration::from_millis(640)
        );
    }
}
