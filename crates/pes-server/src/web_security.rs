//! Small, independently-testable pieces of the web panel's threat model that
//! do not belong in `web.rs`'s request/response flow.
//!
//! Today that is exactly one thing: working out which address a request
//! should be rate-limited and banned by, when a reverse proxy sits in front
//! of the panel. See `deploy/` for the proxy configurations this is meant to
//! sit behind, and `docs/security.md` for the reasoning.

use std::net::IpAddr;

/// The address a request should be rate-limited and banned by.
///
/// `request.peer` unless it is in `trusted_proxies`, in which case the first
/// address the proxy's own `X-Forwarded-For` names is used instead. The
/// order matters: a request is trusted to *carry* a forwarded address only
/// once its own TCP connection is confirmed to come from a configured proxy,
/// never from the header's presence alone - otherwise any client reaches
/// this server directly, claims to be `1.2.3.4`, and every limiter keyed on
/// address becomes a limiter it can pick its own key for.
///
/// An empty `trusted_proxies` (this project's default) always returns
/// `peer`, so a deployment with no reverse proxy configured is unaffected by
/// header forgery: [`WebLimits`](crate::web) still key on the TCP peer alone.
pub(crate) fn effective_peer(
    peer: Option<IpAddr>,
    forwarded_for: Option<IpAddr>,
    trusted_proxies: &[IpAddr],
) -> Option<IpAddr> {
    match peer {
        Some(p) if trusted_proxies.contains(&p) => forwarded_for.or(Some(p)),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn an_untrusted_peer_is_used_as_is_whatever_header_it_sent() {
        assert_eq!(
            effective_peer(Some(ip("203.0.113.9")), Some(ip("1.2.3.4")), &[]),
            Some(ip("203.0.113.9")),
            "no configured proxy: the header is never believed"
        );
    }

    #[test]
    fn a_trusted_proxy_s_header_is_believed() {
        let proxies = [ip("127.0.0.1")];
        assert_eq!(
            effective_peer(Some(ip("127.0.0.1")), Some(ip("198.51.100.7")), &proxies),
            Some(ip("198.51.100.7"))
        );
    }

    #[test]
    fn a_trusted_proxy_with_no_header_falls_back_to_its_own_address() {
        let proxies = [ip("127.0.0.1")];
        assert_eq!(
            effective_peer(Some(ip("127.0.0.1")), None, &proxies),
            Some(ip("127.0.0.1"))
        );
    }

    #[test]
    fn no_peer_at_all_stays_none() {
        assert_eq!(
            effective_peer(None, Some(ip("1.2.3.4")), &[ip("127.0.0.1")]),
            None
        );
    }
}
