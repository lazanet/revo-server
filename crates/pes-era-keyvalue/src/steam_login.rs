//! What ties PES 2017 and PES 2021's TCP login to the Steam check before it.
//!
//! The Steam ticket travels over HTTP: `CMD_AUTH_STEAM` posts `ticket`,
//! `steamid` and `package_type` to the `AUTH_STEAM` url (observed, and in both
//! clients' own field tables). The TCP `CMD_LOGIN` that follows names the
//! player only by `username`, the same Steam id in hex, beside a `hash` whose
//! derivation has not been read out of either client. So the TCP side cannot
//! check a ticket itself; what it can check is that the HTTP side accepted
//! this Steam id recently.
//!
//! The HTTP side already reports every Steam id it accepts, through the
//! account store (`AccountStore::remember_steam_id`, which the asset service
//! calls once its own gate has passed the request), so [`RecentLogins`] lives
//! there and needs no wiring of its own. In `auth.mode = "registered"` a TCP
//! login whose Steam id the HTTP side has not accepted within [`ISSUED_TTL`]
//! is refused; in open mode it is not checked.
//!
//! That is only as strong as what the HTTP side accepts. With a ticket
//! validated by Steam (`ISteamUserAuth/AuthenticateUserTicket`, behind
//! `pes_identity::TicketValidator`) it proves the Steam account itself signed
//! in; on the `steamid` form field alone it proves only that somebody claimed
//! it. The TCP handlers do not see the peer address, so the binding is by id
//! and time, not by source address.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How long a Steam id stays loggable after the HTTP check passed it.
///
/// **Chosen**, like [`crate::konami_login::ISSUED_TTL`]: the client opens
/// several TCP connections in one sitting without authenticating over HTTP
/// again, and a window shorter than a session would refuse a player in the
/// middle of one.
pub const ISSUED_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// Records kept at once. **Chosen**: a bound on what a flood of
/// `CMD_AUTH_STEAM` requests can cost.
pub const MAX_ISSUED: usize = 100_000;

/// Every Steam id the HTTP side accepted recently, by decimal 64-bit id.
#[derive(Debug, Default)]
pub struct RecentLogins {
    issued: HashMap<String, Instant>,
}

impl RecentLogins {
    pub fn record(&mut self, steam_id: &str) {
        self.record_at(steam_id, Instant::now());
    }

    fn record_at(&mut self, steam_id: &str, now: Instant) {
        if self.issued.len() >= MAX_ISSUED && !self.issued.contains_key(steam_id) {
            self.issued
                .retain(|_, at| now.duration_since(*at) < ISSUED_TTL);
            if self.issued.len() >= MAX_ISSUED {
                // Still full of live records: the oldest goes, so a flood
                // costs the flooder's own earliest records first.
                if let Some(oldest) = self
                    .issued
                    .iter()
                    .min_by_key(|(_, at)| **at)
                    .map(|(k, _)| k.clone())
                {
                    self.issued.remove(&oldest);
                }
            }
        }
        self.issued.insert(steam_id.to_string(), now);
    }

    /// Whether the HTTP side accepted `steam_id` within [`ISSUED_TTL`].
    pub fn contains(&self, steam_id: &str) -> bool {
        self.contains_at(steam_id, Instant::now())
    }

    fn contains_at(&self, steam_id: &str, now: Instant) -> bool {
        self.issued
            .get(steam_id)
            .is_some_and(|at| now.duration_since(*at) < ISSUED_TTL)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recorded_id_is_current_until_it_expires() {
        let mut logins = RecentLogins::default();
        let then = Instant::now();
        logins.record_at("76561198101724527", then);
        assert!(logins.contains_at(
            "76561198101724527",
            then + ISSUED_TTL - Duration::from_secs(1)
        ));
        assert!(!logins.contains_at("76561198101724527", then + ISSUED_TTL));
        assert!(!logins.contains_at("76561198000000000", then));
    }

    #[test]
    fn the_store_stays_bounded() {
        let mut logins = RecentLogins::default();
        let now = Instant::now();
        for i in 0..MAX_ISSUED + 10 {
            logins.record_at(&i.to_string(), now + Duration::from_millis(i as u64));
        }
        assert_eq!(logins.issued.len(), MAX_ISSUED);
        assert!(logins.contains_at(&(MAX_ISSUED + 9).to_string(), now + Duration::from_secs(1)));
    }
}
