//! The UDP side of the diagnostic game-relay endpoint (`RelayProbeConfig`).
//!
//! It exists to find out what a PES 2021 client sends to the relay it is told
//! to use when `/gamerelay` answers `SC`. Every datagram is logged (source,
//! length, hex) at info and appended to a file beside the database; nothing is
//! sent back, except to a datagram that is plainly a STUN binding request,
//! which gets a binding success with the sender's mapped address (CHOSEN: the
//! client's NTL layer speaks STUN, and a relay that ignored it would hide
//! whatever it sends next).

use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

/// Hex of at most this many bytes goes on a log line.
const LOGGED_BYTES: usize = 256;

/// One log line for a datagram.
pub fn log_line(source: SocketAddr, datagram: &[u8]) -> String {
    let shown = &datagram[..datagram.len().min(LOGGED_BYTES)];
    let hex: String = shown.iter().map(|b| format!("{b:02x}")).collect();
    let more = if datagram.len() > shown.len() {
        "..."
    } else {
        ""
    };
    format!("{source} len={} {hex}{more}", datagram.len())
}

/// The answer to a datagram, if it is a STUN binding request.
pub fn answer(source: SocketAddr, datagram: &[u8]) -> Option<Vec<u8>> {
    let request = pes_stun::message::BindingRequest::parse(datagram).ok()?;
    Some(pes_stun::message::binding_response(&request, source, None))
}

/// Where the log file goes: beside the database, or the working directory when
/// the database is memory or unnamed.
pub fn log_path(database: &str) -> PathBuf {
    let dir = Path::new(database)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    dir.join("relay-probe.log")
}

/// Bind `bind` and log until the process ends.
pub async fn serve(bind: SocketAddr, log: PathBuf) -> std::io::Result<()> {
    let socket = tokio::net::UdpSocket::bind(bind).await?;
    tracing::info!(%bind, file = %log.display(), "relay probe listening");
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)?;
    let mut buf = vec![0u8; 2048];
    loop {
        let (n, source) = match socket.recv_from(&mut buf).await {
            Ok(got) => got,
            Err(e) => {
                tracing::warn!(error = %e, "relay probe receive failed");
                continue;
            }
        };
        let line = log_line(source, &buf[..n]);
        tracing::info!(target: "relay_probe", "{line}");
        let _ = writeln!(file, "{line}");
        if let Some(reply) = answer(source, &buf[..n]) {
            let _ = socket.send_to(&reply, source).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> SocketAddr {
        "192.0.2.7:4000".parse().unwrap()
    }

    #[test]
    fn a_line_names_the_source_the_length_and_the_bytes() {
        assert_eq!(
            log_line(source(), &[0xde, 0xad]),
            "192.0.2.7:4000 len=2 dead"
        );
        let long = log_line(source(), &[0u8; 300]);
        assert!(long.starts_with("192.0.2.7:4000 len=300 "));
        assert!(long.ends_with("..."));
    }

    #[test]
    fn only_a_stun_binding_request_is_answered() {
        assert!(answer(source(), b"not stun at all, just bytes").is_none());
        let mut request = vec![0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xa4, 0x42];
        request.extend_from_slice(&[7u8; 12]);
        let reply = answer(source(), &request).expect("a binding request");
        assert_eq!(&reply[..2], &[0x01, 0x01], "binding success");
        assert!(pes_stun::message::attributes(&reply)
            .iter()
            .any(|a| a.kind == pes_stun::message::ATTR_XOR_MAPPED_ADDRESS));
    }

    #[test]
    fn the_log_sits_beside_the_database() {
        assert_eq!(
            log_path("/var/lib/pes/pes.db"),
            PathBuf::from("/var/lib/pes/relay-probe.log")
        );
        assert_eq!(log_path(""), PathBuf::from("./relay-probe.log"));
        assert_eq!(log_path("pes.db"), PathBuf::from("./relay-probe.log"));
    }

    #[tokio::test]
    async fn the_server_logs_what_it_receives_and_stays_silent() {
        let dir = std::env::temp_dir().join(format!("relay-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("relay-probe.log");
        let _ = std::fs::remove_file(&log);
        let probe = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = {
            let s = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let a = s.local_addr().unwrap();
            drop(s);
            a
        };
        let task = tokio::spawn(serve(addr, log.clone()));
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        probe.send_to(&[1, 2, 3, 4], addr).await.unwrap();
        let mut buf = [0u8; 64];
        let silent = tokio::time::timeout(
            std::time::Duration::from_millis(300),
            probe.recv_from(&mut buf),
        )
        .await;
        assert!(silent.is_err(), "nothing is echoed");
        task.abort();
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains(" len=4 01020304"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
