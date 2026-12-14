//! Reading one HTTP request off a socket and writing one response back.
//!
//! Split from the routing so that everything with a decision in it is testable
//! without a socket, and so this file has no decisions left in it.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::{
    content_length, head_len_from, HttpError, HttpGate, HttpRequest, HttpResponse, MAX_REQUEST,
};

/// How long a client has to deliver its whole request, and again to take the
/// response. **Chosen**: every real request here is a few hundred bytes and
/// arrives in one segment, so anything this slow is not a game client.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Read one complete request, within [`DEFAULT_REQUEST_TIMEOUT`].
pub async fn read_request(sock: &mut TcpStream) -> Result<HttpRequest, HttpError> {
    read_request_within(sock, DEFAULT_REQUEST_TIMEOUT).await
}

/// Read one complete request, giving up after `timeout` for the head and
/// body together. A zero timeout waits for ever.
///
/// Reads until the head is complete, then until the declared `Content-Length` has
/// arrived. Bounded by [`MAX_REQUEST`] at every step, so a client that opens a
/// socket and sends headers forever costs this much memory and no more, and by
/// the timeout, so a client that sends one byte a minute cannot hold the
/// connection either.
pub async fn read_request_within(
    sock: &mut TcpStream,
    timeout: Duration,
) -> Result<HttpRequest, HttpError> {
    let peer = sock.peer_addr().ok().map(|a| a.ip());
    let read = read_request_unbounded(sock);
    let mut request = if timeout.is_zero() {
        read.await?
    } else {
        match tokio::time::timeout(timeout, read).await {
            Ok(result) => result?,
            Err(_) => return Err(HttpError::TimedOut),
        }
    };
    request.peer = peer;
    Ok(request)
}

async fn read_request_unbounded(sock: &mut TcpStream) -> Result<HttpRequest, HttpError> {
    let mut buf = Vec::with_capacity(1024);
    let mut want: Option<usize> = None;
    // Where the next search for the end of the head starts. See `head_len_from`.
    let mut scanned = 0usize;
    loop {
        if buf.len() > MAX_REQUEST {
            return Err(HttpError::TooLarge);
        }
        match want {
            Some(total) if buf.len() >= total => return HttpRequest::parse(&buf[..total]),
            Some(_) => {}
            None => {
                if let Some(head) = head_len_from(&buf, scanned) {
                    let len = content_length(&buf).unwrap_or(0);
                    // A declared length is the client's claim, so it is
                    // checked before it is added to anything.
                    let total = head
                        .checked_add(len)
                        .filter(|t| *t <= MAX_REQUEST)
                        .ok_or(HttpError::TooLarge)?;
                    want = Some(total);
                    // Rechecked at the top of the next turn rather than here, so
                    // "the whole request arrived in one read" takes the same path
                    // as "it arrived in three".
                    continue;
                }
                scanned = buf.len().saturating_sub(3);
            }
        }
        let mut chunk = [0u8; 2048];
        match sock.read(&mut chunk).await {
            Ok(0) => return Err(HttpError::Incomplete),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => return Err(HttpError::Incomplete),
        }
    }
}

/// Serve one connection: one request, one response, then close.
///
/// Not a keep-alive loop. The captured client opens a fresh connection per
/// request, and framing a second request on a live socket is the only part of
/// HTTP/1.1 this would otherwise have to get right.
pub async fn serve_connection(sock: TcpStream, gate: &HttpGate) {
    serve_connection_within(sock, gate, DEFAULT_REQUEST_TIMEOUT).await
}

/// [`serve_connection`], with `timeout` for reading the request and again for
/// writing the response. Zero waits for ever.
pub async fn serve_connection_within(mut sock: TcpStream, gate: &HttpGate, timeout: Duration) {
    let request = read_request_within(&mut sock, timeout).await;
    let response = match request {
        Ok(mut request) => {
            request.attribute_to_forwarded(&gate.trusted_proxies);
            gate.route(&request)
        }
        Err(e) => match refusal(e) {
            Some(response) => response,
            None => return,
        },
    };
    write_response(&mut sock, &response, timeout).await;
}

/// [`serve_connection_within`], routing on the blocking thread pool.
///
/// For a gate whose routes reach the account table: that is a SQLite call
/// behind a process-wide lock, and for PES 2013's Konami ID login an argon2
/// verification, and either one on an async worker stalls every connection
/// scheduled on it.
pub async fn serve_connection_blocking(
    mut sock: TcpStream,
    gate: std::sync::Arc<HttpGate>,
    timeout: Duration,
) {
    let response = match read_request_within(&mut sock, timeout).await {
        Ok(mut request) => {
            request.attribute_to_forwarded(&gate.trusted_proxies);
            match tokio::task::spawn_blocking(move || gate.route(&request)).await {
                Ok(response) => response,
                Err(_) => HttpResponse::text(500, "internal error\n"),
            }
        }
        Err(e) => match refusal(e) {
            Some(response) => response,
            None => return,
        },
    };
    write_response(&mut sock, &response, timeout).await;
}

/// The answer to a request that could not be read, or `None` to close
/// without one.
fn refusal(e: HttpError) -> Option<HttpResponse> {
    match e {
        // A client that opened a socket and went away is not worth a response,
        // and is worth telling apart in a log from one that sent nonsense.
        HttpError::Incomplete => {
            tracing::debug!("connection closed before a complete request arrived");
            None
        }
        HttpError::TimedOut => {
            tracing::debug!("no complete request within the time allowed; closing");
            None
        }
        HttpError::TooLarge => Some(HttpResponse::text(413, "request too large\n")),
        e => Some(HttpResponse::text(400, format!("{e}\n"))),
    }
}

/// Write `response`, then drain what the client is still sending. Both are
/// bounded: a client that never reads its response must not hold the
/// connection open any more than one that never finishes its request.
pub async fn write_response(sock: &mut TcpStream, response: &HttpResponse, timeout: Duration) {
    let bytes = response.to_bytes();
    let write = async {
        let _ = sock.write_all(&bytes).await;
        let _ = sock.flush().await;
    };
    if timeout.is_zero() {
        write.await;
    } else if tokio::time::timeout(timeout, write).await.is_err() {
        tracing::debug!("the client did not take its response within the time allowed; closing");
        return;
    }
    drain(sock).await;
}

/// Consume what the client is still sending, briefly, before closing.
///
/// Closing a socket with unread data in the receive queue makes the kernel send
/// a reset, and a reset discards whatever this just wrote. So a client that sent
/// an over-long request would never see the 413 explaining why: it would see a
/// connection reset and nothing else. Reading the rest first is what makes the
/// error arrive.
///
/// Bounded in both directions, because the whole point of the [`MAX_REQUEST`]
/// check is not to let one client cost unbounded work: at most [`DRAIN_LIMIT`]
/// bytes and at most [`DRAIN_TIMEOUT`], then the reset happens anyway and the
/// client gets the outcome it would have got without this.
async fn drain(sock: &mut TcpStream) {
    let _ = tokio::time::timeout(DRAIN_TIMEOUT, async {
        let mut left = DRAIN_LIMIT;
        let mut chunk = [0u8; 2048];
        while left > 0 {
            match sock.read(&mut chunk).await {
                Ok(0) | Err(_) => return,
                Ok(n) => left = left.saturating_sub(n),
            }
        }
    })
    .await;
}

/// How much unread request to consume so an error response survives the close.
const DRAIN_LIMIT: usize = 1024 * 1024;

/// How long to spend doing it.
const DRAIN_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(250);

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    /// A connected pair: the client end, and the server end as `accept` gave it.
    async fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (server, _) = listener.accept().await.unwrap();
        (client, server)
    }

    #[tokio::test]
    async fn a_request_trickled_a_byte_at_a_time_is_read_whole() {
        let (mut client, mut server) = pair().await;
        let request = b"POST /x HTTP/1.1\r\nHost: h\r\nContent-Length: 3\r\n\r\nabc";
        let writer = tokio::spawn(async move {
            for byte in request {
                client.write_all(&[*byte]).await.unwrap();
                client.flush().await.unwrap();
                tokio::task::yield_now().await;
            }
            client
        });
        let got = read_request_within(&mut server, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(got.body, "abc");
        assert_eq!(got.peer, Some(std::net::IpAddr::from([127, 0, 0, 1])));
        drop(writer.await.unwrap());
    }

    #[tokio::test]
    async fn a_request_that_never_finishes_times_out() {
        let (mut client, mut server) = pair().await;
        client
            .write_all(b"GET / HTTP/1.1\r\nHost: h\r\n")
            .await
            .unwrap();
        let started = std::time::Instant::now();
        let got = read_request_within(&mut server, Duration::from_millis(200)).await;
        assert_eq!(got.unwrap_err(), HttpError::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    /// A declared length that would overflow the sum with the head is refused
    /// as too large, never wrapped into a small one.
    #[tokio::test]
    async fn a_content_length_near_usize_max_is_too_large() {
        let (mut client, mut server) = pair().await;
        let head = format!(
            "POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            usize::MAX - 2
        );
        client.write_all(head.as_bytes()).await.unwrap();
        let got = read_request_within(&mut server, Duration::from_secs(5)).await;
        assert_eq!(got.unwrap_err(), HttpError::TooLarge);
    }

    /// Behind a reverse proxy every socket peer is the proxy; the title a
    /// request names must be noted against the forwarded client address, and
    /// only when the peer is a trusted proxy.
    #[tokio::test]
    async fn a_trusted_proxy_s_forwarded_address_keys_the_title_sighting() {
        use crate::gate_detect::{DetectConfig, Group, SharedGate, Sightings};
        use pes_proto::Title;
        for (trusted, noted) in [(true, Title::Pes2020), (false, Title::Pes2019)] {
            let store = std::sync::Arc::new(Sightings::default());
            let mut gate = HttpGate::default().with_sightings(store.clone());
            if trusted {
                gate.trusted_proxies = vec!["127.0.0.1".parse().unwrap()];
            }
            let (mut client, server) = pair().await;
            client
                .write_all(
                    b"GET //pes2020/auth/steam HTTP/1.1\r\nHost: h\r\nX-Forwarded-For: 198.51.100.4\r\n\r\n",
                )
                .await
                .unwrap();
            serve_connection_blocking(server, std::sync::Arc::new(gate), Duration::from_secs(5))
                .await;
            let shared = SharedGate {
                group: Group {
                    titles: vec![Title::Pes2019, Title::Pes2020],
                    default: Title::Pes2019,
                },
                config: DetectConfig::default(),
                sightings: store,
            };
            let forwarded = shared.identify("198.51.100.4".parse().unwrap(), None).title;
            assert_eq!(forwarded, noted, "trusted = {trusted}");
        }
    }
}
