//! The HTTP gate over a real socket.
//!
//! [`pes_service_gate::http`]'s own tests cover routing, which is where the
//! decisions are. What is left is reading a request off a socket, and the only
//! interesting thing about that is that a request arriving in pieces has to be
//! assembled before it is parsed. So that is what these drive.
#![cfg(feature = "listener")]

use std::time::Duration;

use pes_service_gate::config::NewsItem;
use pes_service_gate::http::{serve_connection, HttpGate, InfoFiles};
use pes_service_gate::NewsConfig;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// The `req` value from `corpus/pes2013/pes2013.pcap`.
const CAPTURED: &str = "7b227469746c65436f6465223a2250455332303133222c226c6f63616c65\
223a224555222c2276657273696f6e223a22312e3034222c226578747261223a22227d";

/// Bring up a one-shot server and return its address.
async fn serve(gate: HttpGate) -> std::net::SocketAddr {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let gate = gate.clone();
            tokio::spawn(async move { serve_connection(sock, &gate).await });
        }
    });
    addr
}

/// Send bytes, read everything back.
async fn round_trip(addr: std::net::SocketAddr, chunks: &[&[u8]]) -> String {
    let mut sock = TcpStream::connect(addr).await.unwrap();
    for chunk in chunks {
        sock.write_all(chunk).await.unwrap();
        sock.flush().await.unwrap();
        if chunks.len() > 1 {
            // Long enough that the server has certainly returned to its read and
            // found a partial request, which is the case being tested.
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    let mut out = Vec::new();
    sock.read_to_end(&mut out).await.unwrap();
    String::from_utf8(out).unwrap()
}

fn gate() -> HttpGate {
    HttpGate::new(NewsConfig::new().with_news(vec![NewsItem::new("SYSTEM", "up")]))
        .with_info(InfoFiles::new().with("en", "message of the day"))
}

#[tokio::test]
async fn the_captured_info_request_is_answered_over_a_socket() {
    let addr = serve(gate()).await;
    let response = round_trip(
        addr,
        &[b"GET /ME287-E1/info/info_en.txt HTTP/1.1\r\n\
            Host: info.service.konamionline.com\r\n\
            User-Agent: WinningEleven/12.0\r\n\r\n"],
    )
    .await;
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");
    assert!(response.ends_with("message of the day"), "{response}");
}

#[tokio::test]
async fn the_captured_gate_request_is_answered_over_a_socket() {
    let addr = serve(gate()).await;
    let body = format!("req={CAPTURED}");
    let request = format!(
        "POST /ntl/api/GateInfo.php HTTP/1.1\r\n\
         Host: ntl.konamionline.com\r\n\
         User-Agent: NTL HttpModule/0.1\r\n\
         Content-Type: application/x-www-form-urlencoded\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len(),
    );
    let response = round_trip(addr, &[request.as_bytes()]).await;
    // Refused, and it says so. The capture contains no gate response, so a body
    // here would be invented. See `pes_service_gate::gate::respond`.
    assert!(response.starts_with("HTTP/1.1 501 "), "{response}");
    assert!(response.contains("not known"), "{response}");
}

/// The one thing about socket reading that can be got wrong.
#[tokio::test]
async fn a_request_split_across_three_writes_is_assembled_before_it_is_parsed() {
    let addr = serve(gate()).await;
    let body = format!("req={CAPTURED}");
    let head = format!(
        "POST /ntl/api/GateInfo.php HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n",
        body.len(),
    );
    let (first, second) = body.split_at(20);
    let response = round_trip(
        addr,
        &[head.as_bytes(), first.as_bytes(), second.as_bytes()],
    )
    .await;
    // A 400 here would mean the server parsed a truncated body; 501 means it
    // waited for all of it and then refused the request on its merits.
    assert!(response.starts_with("HTTP/1.1 501 "), "{response}");
}

/// A head split mid-header, which is the other place assembly can go wrong.
#[tokio::test]
async fn a_head_split_mid_header_is_assembled_too() {
    let addr = serve(gate()).await;
    let response = round_trip(
        addr,
        &[
            b"GET /ME287-E1/info/info_e",
            b"n.txt HTTP/1.1\r\nHo",
            b"st: x\r\n\r\n",
        ],
    )
    .await;
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");
    assert!(response.ends_with("message of the day"), "{response}");
}

#[tokio::test]
async fn a_connection_that_closes_before_a_complete_request_gets_no_response() {
    let addr = serve(gate()).await;
    let mut sock = TcpStream::connect(addr).await.unwrap();
    sock.write_all(b"GET / HTTP/1.1\r\n").await.unwrap();
    sock.shutdown().await.unwrap();
    let mut out = Vec::new();
    sock.read_to_end(&mut out).await.unwrap();
    assert!(
        out.is_empty(),
        "half a request should not be answered: {out:?}"
    );
}

#[tokio::test]
async fn an_oversized_request_is_refused_by_size() {
    let addr = serve(gate()).await;
    let junk = "x".repeat(32 * 1024);
    let request =
        format!("POST /ntl/api/GateInfo.php HTTP/1.1\r\nHost: x\r\nX-Pad: {junk}\r\n\r\n");
    let response = round_trip(addr, &[request.as_bytes()]).await;
    assert!(response.starts_with("HTTP/1.1 413 "), "{response}");
}

/// Two hostnames, one listener, which is how the capture's operator ran it.
#[tokio::test]
async fn one_listener_answers_both_redirected_hostnames() {
    let addr = serve(gate()).await;
    for (host, path, status) in [
        (
            "info.service.konamionline.com",
            "/ME287-E1/info/info_en.txt",
            "200",
        ),
        ("ntl.konamionline.com", "/ntl/api/GateInfo.php", "405"),
    ] {
        let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n");
        let response = round_trip(addr, &[request.as_bytes()]).await;
        assert!(
            response.starts_with(&format!("HTTP/1.1 {status} ")),
            "{host}{path} -> {response}",
        );
    }
}
