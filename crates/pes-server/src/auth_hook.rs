//! An operator's own address check for game logins (`[access] auth_url`):
//! the server asks `auth_url?ip_address=<ip>` and reads one line,
//! `username|access`; an access below 1 refuses the connection. This is
//! a plain query interface that existing deployments already use, kept so one
//! that already runs such a page can point this server at it. A failed or
//! malformed answer counts as access 0. Answers are kept for a minute, since
//! one login opens several game connections.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(10);
const KEEP: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct AuthHook {
    url: String,
    seen: Arc<Mutex<HashMap<IpAddr, (i64, Instant)>>>,
}

/// The access level in a `username|access` line, or 0.
pub fn access_of(line: &str) -> i64 {
    line.trim()
        .rsplit_once('|')
        .and_then(|(_, access)| access.trim().parse().ok())
        .unwrap_or(0)
}

impl AuthHook {
    /// `None` when no url is configured.
    pub fn new(url: &str) -> Option<Self> {
        let url = url.trim();
        (!url.is_empty()).then(|| Self {
            url: url.to_string(),
            seen: Default::default(),
        })
    }

    /// Whether `ip` may connect. Blocks on the request; call from a task.
    pub fn allows(&self, ip: IpAddr) -> bool {
        if let Some((access, at)) = self.seen.lock().expect("no panic holds this lock").get(&ip) {
            if at.elapsed() < KEEP {
                return *access >= 1;
            }
        }
        let agent = ureq::AgentBuilder::new().timeout(TIMEOUT).build();
        let access = agent
            .get(&self.url)
            .query("ip_address", &ip.to_string())
            .call()
            .ok()
            .and_then(|r| r.into_string().ok())
            .map_or(0, |body| access_of(body.lines().next().unwrap_or("")));
        let mut seen = self.seen.lock().expect("no panic holds this lock");
        seen.retain(|_, (_, at)| at.elapsed() < KEEP);
        seen.insert(ip, (access, Instant::now()));
        access >= 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_access_level_is_the_number_after_the_last_bar() {
        assert_eq!(access_of("alice|1\n"), 1);
        assert_eq!(access_of("a|b|2"), 2);
        assert_eq!(access_of("bob|0"), 0);
        assert_eq!(access_of("garbage"), 0);
        assert_eq!(access_of(""), 0);
    }
}
