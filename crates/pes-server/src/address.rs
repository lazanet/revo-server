//! `advertise_ip = "auto"`: the server's public address, asked of a web
//! service that answers with the caller's address as plain text.

use std::net::IpAddr;
use std::time::Duration;

/// How long one request may take.
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// The first wait after a failed request; each wait doubles up to
/// [`MAX_BACKOFF`].
pub const FIRST_BACKOFF: Duration = Duration::from_secs(1);
pub const MAX_BACKOFF: Duration = Duration::from_secs(120);

/// Ask `url` once.
pub fn fetch(url: &str) -> Result<IpAddr, String> {
    let agent = ureq::AgentBuilder::new().timeout(TIMEOUT).build();
    let body = agent
        .get(url)
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    parse(&body).ok_or_else(|| format!("{url} answered something that is not an address"))
}

/// The address in a reply body: the first word that reads as one.
pub fn parse(body: &str) -> Option<IpAddr> {
    body.split(|c: char| c.is_whitespace() || c == ',' || c == '"')
        .find_map(|w| w.parse().ok())
}

/// Ask until an answer comes, waiting between attempts as described above.
/// `ask` and `wait` are parameters so the schedule can be tested.
pub fn detect_with(
    mut ask: impl FnMut() -> Result<IpAddr, String>,
    mut wait: impl FnMut(Duration),
) -> IpAddr {
    let mut backoff = FIRST_BACKOFF;
    loop {
        match ask() {
            Ok(ip) => return ip,
            Err(e) => {
                tracing::warn!(error = %e, retry_in = ?backoff, "public address not detected yet");
                wait(backoff);
                backoff = (backoff * 2).min(MAX_BACKOFF);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_reads_as_its_address() {
        assert_eq!(parse("203.0.113.9\n"), "203.0.113.9".parse().ok());
        assert_eq!(
            parse("{\"ip\":\"203.0.113.9\"}"),
            "203.0.113.9".parse().ok(),
            "a JSON answer reads too"
        );
        assert_eq!(parse("ip: 203.0.113.9"), "203.0.113.9".parse().ok());
        assert_eq!(parse("<html>"), None);
    }

    #[test]
    fn retries_wait_one_second_doubling_to_two_minutes() {
        let mut waits = Vec::new();
        let mut tries = 0;
        let ip = detect_with(
            || {
                tries += 1;
                if tries < 10 {
                    Err("down".into())
                } else {
                    Ok("198.51.100.1".parse().unwrap())
                }
            },
            |d| waits.push(d.as_secs()),
        );
        assert_eq!(ip.to_string(), "198.51.100.1");
        assert_eq!(waits, vec![1, 2, 4, 8, 16, 32, 64, 120, 120]);
    }
}
