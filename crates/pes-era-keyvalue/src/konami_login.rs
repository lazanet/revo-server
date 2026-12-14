//! What ties PES 2010-2013's TCP login to the Konami ID check before it.
//!
//! The password is checked over HTTP, at `/pes2013/gameid_auth`, and the TCP
//! services then learn who the client is from the name it sends: `uname` in the
//! handshake's `MSG_REQAUTH`, or `loginid` in `CMD_LOGIN`. Nothing on the TCP
//! side is a password, so a name alone would let anyone who skips the HTTP step
//! play as anyone. What makes the name checkable is a secret the HTTP reply
//! hands the client and the client then proves it holds.
//!
//! # The secret, and how the client uses it
//!
//! `gameid_auth` answers `1`, then three lines the client publishes as
//! `loginid`, `loginid_password` and `aes_password` (read out of the client;
//! see `docs/pes2013-bringup.md`). This server answers `loginid_password` with
//! the `passwd` the client posted, which under `type=0` is the lowercase hex
//! MD5 of the lowercased password.
//!
//! The handshake's `hash` is
//!
//! ```text
//! md5(uname || the 16 challenge bytes || loginid_password)
//! ```
//!
//! as lowercase hex. **Observed**: it reproduces all sixty `MSG_REQAUTH`
//! frames two retail PES 2013 clients sent across one session
//! (`corpus/pes2013/raw/two-clients-full-match-2026-09-26.jsonl`, on the
//! private captures branch), each against the challenge its own connection was
//! issued. Eighteen verify with the MD5 of the typed password and the other
//! forty-two with `-`, the placeholder `gameid_auth` answers when the request
//! carried no `passwd` (the HTTP side is not in the capture, so that the
//! request carried none is inferred). The client hashes whatever the reply's
//! third line was, which is why [`KonamiLogins::record`] takes that line
//! verbatim. A `-` secret is public, so a login recorded with it is only as
//! strong as the `gameid_auth` check that let it through.
//!
//! The capture cannot tell whether the client hashes the `loginid_password` it
//! was sent or an MD5 it computed itself, because under `type=0` the two are the
//! same string. So the verifier also accepts the MD5 of the lowercased secret,
//! which is what the second reading gives when the secret is a plaintext
//! password (`type=1`). **Inferred** for that case.
//!
//! `CMD_LOGIN` carries `loginid_password` itself (the client's own field
//! table), so it is compared directly. No retail PES 2013 has been seen to send
//! `CMD_LOGIN`; the check exists because the command is still answered.
//!
//! # What a deployment wires
//!
//! One [`KonamiLogins`] per process, shared by the HTTP service that answers
//! `gameid_auth` (which calls [`KonamiLogins::record`] on every success, with
//! exactly the `loginid_password` line it sent) and by every TCP service of
//! the handshake titles. With none wired, every login succeeds, which is what
//! this era did before and what a test harness with no HTTP side still gets.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use md5::{Digest as _, Md5};

/// How long a successful `gameid_auth` keeps a Konami ID loggable.
///
/// **Chosen.** The client reconnects to the TCP services several times in one
/// sitting (after creating a player, after a match) without asking the HTTP
/// endpoint again, and the challenge-response is what carries the security,
/// so the window only has to outlast a session. A server restart forgets every
/// record, and the client has to log in again from its menu.
pub const ISSUED_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// Records kept at once. **Chosen**: far above any deployment this project
/// targets, and a bound on what a flood of `gameid_auth` requests can cost.
pub const MAX_ISSUED: usize = 100_000;

/// What happens to a TCP login naming a Konami ID with no `gameid_auth` behind
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unbound {
    /// Accepted on the name alone. What `auth.mode = "open"` promises: this
    /// era's behaviour before an identity layer existed.
    Admit,
    /// Refused. Every account in `auth.mode = "registered"` goes through
    /// `gameid_auth`, so a login that did not is not one of them.
    Refuse,
}

#[derive(Debug)]
struct Issued {
    secret: String,
    at: Instant,
    /// Arrival order of the `gameid_auth` that made this record.
    seq: u64,
    /// Whether a PES 2014 `CMD_LOGIN` has already been tied to it.
    claimed: bool,
}

/// A PES 2014 login `hash` already tied to a Konami ID.
#[derive(Debug)]
struct Session {
    konami_id: String,
    at: Instant,
}

/// How long after its `gameid_auth` a Konami ID can still be tied to a PES
/// 2014 login that proves nothing else. **Chosen**: the client posts, asks for
/// a challenge and logs in within seconds; a minute outlasts a slow link.
pub const CLAIM_WINDOW: Duration = Duration::from_secs(60);

/// How a PES 2014 `CMD_LOGIN` was tied to a Konami ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionBasis {
    /// `hash` equals the MD5 of the Konami ID's secret and a challenge this
    /// connection was issued. **Inferred**: the shape (16 bytes) fits, the
    /// derivation is not read from the client.
    Digest,
    /// The same `hash` was already tied to this Konami ID.
    Repeat,
    /// The oldest Konami ID posted in the last [`CLAIM_WINDOW`] that no login
    /// had claimed. **Chosen**: an order, HTTP post then login.
    Order,
}

/// Every Konami ID `gameid_auth` accepted recently, with the secret it handed
/// out. See the module documentation.
///
/// Compared by identity: two handles are equal when they share one store.
#[derive(Debug, Clone)]
pub struct KonamiLogins {
    issued: Arc<Mutex<HashMap<String, Issued>>>,
    sessions: Arc<Mutex<HashMap<String, Session>>>,
    seq: Arc<std::sync::atomic::AtomicU64>,
    unbound: Unbound,
    ttl: Duration,
}

impl PartialEq for KonamiLogins {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.issued, &other.issued)
    }
}

impl Eq for KonamiLogins {}

impl KonamiLogins {
    pub fn new(unbound: Unbound) -> Self {
        Self {
            issued: Arc::default(),
            sessions: Arc::default(),
            seq: Arc::default(),
            unbound,
            ttl: ISSUED_TTL,
        }
    }

    /// The policy `auth.mode` implies. See [`Unbound`].
    pub fn for_mode(mode: pes_identity::AuthMode) -> Self {
        Self::new(match mode {
            pes_identity::AuthMode::Open => Unbound::Admit,
            pes_identity::AuthMode::Registered => Unbound::Refuse,
        })
    }

    /// Whether a login with no `gameid_auth` behind it is refused, which is
    /// `auth.mode = "registered"`.
    pub fn refuses_unbound(&self) -> bool {
        self.unbound == Unbound::Refuse
    }

    /// Expire records sooner. For tests.
    pub fn with_ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }

    /// Note a successful `gameid_auth`: `konami_id` as the client posted it,
    /// and `loginid_password` exactly as the reply's third line carried it.
    pub fn record(&self, konami_id: &str, loginid_password: &str) {
        self.record_at(konami_id, loginid_password, Instant::now());
    }

    fn record_at(&self, konami_id: &str, loginid_password: &str, now: Instant) {
        let mut issued = self.issued.lock().unwrap_or_else(|e| e.into_inner());
        if issued.len() >= MAX_ISSUED && !issued.contains_key(konami_id) {
            let ttl = self.ttl;
            issued.retain(|_, i| now.duration_since(i.at) < ttl);
            if issued.len() >= MAX_ISSUED {
                // Still full of live records: the oldest one goes, so a flood
                // costs the flooder's own earliest records first.
                if let Some(oldest) = issued
                    .iter()
                    .min_by_key(|(_, i)| i.at)
                    .map(|(k, _)| k.clone())
                {
                    issued.remove(&oldest);
                }
            }
        }
        issued.insert(
            konami_id.to_string(),
            Issued {
                secret: loginid_password.to_string(),
                at: now,
                seq: self.seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                claimed: false,
            },
        );
    }

    /// Forget `konami_id`'s issued secret, if any. Used when an admin bans
    /// the account behind it: without this, the 24 h window `record` opened
    /// outlives the ban, and a `MSG_REQAUTH`/`CMD_LOGIN` naming it is checked
    /// against a secret that is still current rather than falling through to
    /// [`Unbound`], which under `auth.mode = "registered"` refuses it. A
    /// no-op if nothing was issued to this id.
    pub fn revoke(&self, konami_id: &str) {
        self.issued
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(konami_id);
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, s| s.konami_id != konami_id);
    }

    /// The Konami ID a PES 2014 `CMD_LOGIN` belongs to, as the client's
    /// `gameid_auth` post named it. `username` and `hash` (base64 of 16
    /// bytes) are the login's, `challenges` the codes this connection was
    /// issued (hex).
    ///
    /// OBSERVED: the login carries no Konami ID (`username` is empty) and
    /// `hash` differs between client launches, so it cannot name the account
    /// itself. Tried in turn: a `hash` already tied to an ID; a `hash` that
    /// equals `md5(username || challenge || secret)` for an ID's issued
    /// secret (INFERRED, by analogy with PES 2013's handshake); the oldest
    /// unclaimed post inside [`CLAIM_WINDOW`] (CHOSEN). `None` when no post
    /// precedes the login, and the caller falls back to `hash` alone.
    pub fn session_konami_id(
        &self,
        username: &str,
        hash: &str,
        challenges: &[String],
    ) -> Option<(String, SessionBasis)> {
        self.session_konami_id_at(username, hash, challenges, Instant::now())
    }

    fn session_konami_id_at(
        &self,
        username: &str,
        hash: &str,
        challenges: &[String],
        now: Instant,
    ) -> Option<(String, SessionBasis)> {
        use base64::Engine as _;
        let ttl = self.ttl;
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.retain(|_, s| now.duration_since(s.at) < ttl);
        if let Some(s) = sessions.get_mut(hash) {
            s.at = now;
            return Some((s.konami_id.clone(), SessionBasis::Repeat));
        }
        let wanted = base64::engine::general_purpose::STANDARD
            .decode(hash)
            .ok()?;
        let mut issued = self.issued.lock().unwrap_or_else(|e| e.into_inner());
        let covers = |id: &str, secret: &str| {
            challenges.iter().any(|c| {
                let decoded = hex_bytes(c);
                let forms: Vec<&[u8]> = decoded
                    .as_deref()
                    .into_iter()
                    .chain(std::iter::once(c.as_bytes()))
                    .collect();
                forms.iter().any(|challenge| {
                    [username, id].iter().any(|uname| {
                        candidates(secret).any(|secret| {
                            let mut md5 = Md5::new();
                            md5.update(uname.as_bytes());
                            md5.update(challenge);
                            md5.update(secret.as_bytes());
                            md5.finalize().as_slice() == wanted.as_slice()
                        })
                    })
                })
            })
        };
        let matched = issued
            .iter()
            .filter(|(_, i)| now.duration_since(i.at) < ttl)
            .find(|(id, i)| covers(id, &i.secret))
            .map(|(id, _)| id.clone());
        let (konami_id, basis) = match matched {
            Some(id) => (id, SessionBasis::Digest),
            None => {
                let id = issued
                    .iter()
                    .filter(|(_, i)| !i.claimed && now.duration_since(i.at) < CLAIM_WINDOW)
                    .min_by_key(|(_, i)| i.seq)
                    .map(|(id, _)| id.clone())?;
                (id, SessionBasis::Order)
            }
        };
        if let Some(i) = issued.get_mut(&konami_id) {
            i.claimed = true;
        }
        sessions.insert(
            hash.to_string(),
            Session {
                konami_id: konami_id.clone(),
                at: now,
            },
        );
        Some((konami_id, basis))
    }

    /// The Konami ID as `gameid_auth` recorded it for `name`, compared
    /// without regard to case, while its record is current.
    pub fn issued_id(&self, name: &str) -> Option<String> {
        if name.is_empty() {
            return None;
        }
        let now = Instant::now();
        let issued = self.issued.lock().unwrap_or_else(|e| e.into_inner());
        issued
            .iter()
            .find(|(id, i)| id.eq_ignore_ascii_case(name) && now.duration_since(i.at) < self.ttl)
            .map(|(id, _)| id.clone())
    }

    /// The secret handed to `konami_id`, while it is still current.
    fn secret(&self, konami_id: &str, now: Instant) -> Option<String> {
        let issued = self.issued.lock().unwrap_or_else(|e| e.into_inner());
        issued
            .get(konami_id)
            .filter(|i| now.duration_since(i.at) < self.ttl)
            .map(|i| i.secret.clone())
    }

    /// Whether a handshake login may proceed: `uname` and `hash` from
    /// `MSG_REQAUTH`, `challenge` the hex this connection's `MSG_CHALLENGE`
    /// carried.
    pub fn admits_handshake(&self, uname: &str, challenge: &str, hash: Option<&str>) -> bool {
        self.admits_handshake_at(uname, challenge, hash, Instant::now())
    }

    fn admits_handshake_at(
        &self,
        uname: &str,
        challenge: &str,
        hash: Option<&str>,
        now: Instant,
    ) -> bool {
        let Some(secret) = self.secret(uname, now) else {
            return self.unbound == Unbound::Admit;
        };
        let (Some(hash), Some(challenge)) = (hash, hex_bytes(challenge)) else {
            return false;
        };
        let hash = hash.to_ascii_lowercase();
        candidates(&secret).any(|s| ct_eq(&handshake_hash(uname, &challenge, &s), &hash))
    }

    /// Whether a `CMD_LOGIN` may proceed, from its `loginid` and
    /// `loginid_password`.
    pub fn admits_password(&self, loginid: &str, loginid_password: Option<&str>) -> bool {
        self.admits_password_at(loginid, loginid_password, Instant::now())
    }

    fn admits_password_at(
        &self,
        loginid: &str,
        loginid_password: Option<&str>,
        now: Instant,
    ) -> bool {
        let Some(secret) = self.secret(loginid, now) else {
            return self.unbound == Unbound::Admit;
        };
        loginid_password.is_some_and(|given| ct_eq(given, &secret))
    }
}

/// The secret as sent, and the MD5 of its lowercased form. See the module
/// documentation for why both.
fn candidates(secret: &str) -> impl Iterator<Item = String> {
    let digest = hex(&Md5::digest(secret.to_lowercase().as_bytes()));
    [secret.to_string(), digest].into_iter()
}

/// `md5(uname || challenge || secret)`, lowercase hex.
pub fn handshake_hash(uname: &str, challenge: &[u8], secret: &str) -> String {
    let mut md5 = Md5::new();
    md5.update(uname.as_bytes());
    md5.update(challenge);
    md5.update(secret.as_bytes());
    hex(&md5.finalize())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_bytes(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Equality whose time does not depend on where two equal-length strings first
/// differ.
fn ct_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame from the retail capture named in the module documentation,
    /// with the password `PASS1234` typed on the Konami ID screen.
    const CCODE: &str = "7df8573fe0010bbf5f22e981b2240668";
    const HASH: &str = "2e03bd7893427b4917ef36bf266b215e";
    /// `md5("pass1234")`, which the client posted as `passwd` and this server
    /// echoed as `loginid_password`.
    const SECRET: &str = "b4af804009cb036a4ccdc33431ef9ac9";

    fn hash_of(uname: &str, challenge: &[u8], secret: &str) -> String {
        use base64::Engine as _;
        let mut md5 = Md5::new();
        md5.update(uname.as_bytes());
        md5.update(challenge);
        md5.update(secret.as_bytes());
        base64::engine::general_purpose::STANDARD.encode(md5.finalize())
    }

    #[test]
    fn a_session_hash_that_covers_the_secret_names_its_konami_id() {
        let logins = KonamiLogins::new(Unbound::Admit);
        logins.record("pe", "secretpe");
        logins.record("bobby", "secretbobby");
        let ch = "00112233445566778899AABBCCDDEEFF".to_string();
        let hash = hash_of("", &hex_bytes(&ch).unwrap(), "secretbobby");
        assert_eq!(
            logins.session_konami_id("", &hash, &[ch]),
            Some(("bobby".to_string(), SessionBasis::Digest))
        );
    }

    #[test]
    fn an_unrelated_hash_takes_the_oldest_unclaimed_post_once() {
        let logins = KonamiLogins::new(Unbound::Admit);
        logins.record("pe", "a");
        logins.record("bobby", "b");
        let one = logins.session_konami_id("", "mixNs4PUt0oELL1erQoryQ==", &[]);
        assert_eq!(one, Some(("pe".to_string(), SessionBasis::Order)));
        let two = logins.session_konami_id("", "RXjsJYAkcXk+M2oNCK2eCA==", &[]);
        assert_eq!(two, Some(("bobby".to_string(), SessionBasis::Order)));
        // The same hash on a later connection is the same player.
        let again = logins.session_konami_id("", "mixNs4PUt0oELL1erQoryQ==", &[]);
        assert_eq!(again, Some(("pe".to_string(), SessionBasis::Repeat)));
        // Nothing posted since: nothing to tie a new hash to.
        assert_eq!(
            logins.session_konami_id("", "xMmCY4xu8MNDIcUxlSj+WQ==", &[]),
            None
        );
    }

    #[test]
    fn a_post_older_than_the_claim_window_is_not_tied() {
        let logins = KonamiLogins::new(Unbound::Admit);
        logins.record("pe", "a");
        let late = Instant::now() + CLAIM_WINDOW + Duration::from_secs(1);
        assert_eq!(
            logins.session_konami_id_at("", "mixNs4PUt0oELL1erQoryQ==", &[], late),
            None
        );
    }

    #[test]
    fn the_captured_retail_hash_verifies() {
        assert_eq!(
            handshake_hash("tester", &hex_bytes(CCODE).unwrap(), SECRET),
            HASH
        );
        let logins = KonamiLogins::new(Unbound::Refuse);
        logins.record("tester", SECRET);
        assert!(logins.admits_handshake("tester", CCODE, Some(HASH)));
    }

    /// A later frame from the same capture, whose `gameid_auth` reply carried
    /// the `-` placeholder as its secret.
    #[test]
    fn the_captured_placeholder_hash_verifies() {
        let logins = KonamiLogins::new(Unbound::Refuse);
        logins.record("tester", "-");
        assert!(logins.admits_handshake(
            "tester",
            "eb3f596b791c3645245ace7210f93f69",
            Some("3d4c7f85b0c01d5842e192f65b7f3e4e"),
        ));
    }

    #[test]
    fn a_hash_for_another_challenge_is_refused() {
        let logins = KonamiLogins::new(Unbound::Admit);
        logins.record("tester", SECRET);
        assert!(!logins.admits_handshake("tester", "00112233445566778899aabbccddeeff", Some(HASH)));
        assert!(!logins.admits_handshake("tester", CCODE, None));
    }

    #[test]
    fn a_name_nobody_authenticated_follows_the_mode() {
        assert!(KonamiLogins::new(Unbound::Admit).admits_handshake("anyone", CCODE, None));
        assert!(!KonamiLogins::new(Unbound::Refuse).admits_handshake("anyone", CCODE, Some(HASH)));
    }

    /// A record does not let a name be claimed with somebody else's secret,
    /// even in open mode, where a name with no record would pass.
    #[test]
    fn a_recorded_name_needs_its_own_secret_in_either_mode() {
        let logins = KonamiLogins::new(Unbound::Admit);
        logins.record("victim", SECRET);
        let forged = handshake_hash("victim", &hex_bytes(CCODE).unwrap(), "guess");
        assert!(!logins.admits_handshake("victim", CCODE, Some(&forged)));
        assert!(!logins.admits_password("victim", Some("guess")));
        assert!(!logins.admits_password("victim", None));
        assert!(logins.admits_password("victim", Some(SECRET)));
    }

    #[test]
    fn a_plaintext_secret_also_verifies_through_its_md5() {
        let logins = KonamiLogins::new(Unbound::Refuse);
        logins.record("tester", "PASS1234");
        assert!(logins.admits_handshake("tester", CCODE, Some(HASH)));
    }

    /// What an admin's ban action calls: a revoked record refuses under
    /// `Unbound::Refuse` and falls back to open admission under
    /// `Unbound::Admit`, exactly as if `gameid_auth` had never been called.
    #[test]
    fn revoking_a_record_falls_back_to_the_unbound_policy() {
        let refusing = KonamiLogins::new(Unbound::Refuse);
        refusing.record("tester", SECRET);
        assert!(refusing.admits_password("tester", Some(SECRET)));
        refusing.revoke("tester");
        assert!(
            !refusing.admits_password("tester", Some(SECRET)),
            "no record left to check against"
        );

        let admitting = KonamiLogins::new(Unbound::Admit);
        admitting.record("tester", SECRET);
        admitting.revoke("tester");
        assert!(
            admitting.admits_password("tester", Some("anything")),
            "open mode admits an unbound name"
        );
    }

    /// Revoking a name with no record is a no-op, not an error.
    #[test]
    fn revoking_an_unknown_name_does_nothing() {
        let logins = KonamiLogins::new(Unbound::Refuse);
        logins.revoke("nobody");
        assert!(!logins.admits_password("nobody", Some("x")));
    }

    #[test]
    fn a_record_expires() {
        let logins = KonamiLogins::new(Unbound::Refuse).with_ttl(Duration::from_secs(60));
        let then = Instant::now();
        logins.record_at("tester", SECRET, then);
        assert!(logins.admits_handshake_at(
            "tester",
            CCODE,
            Some(HASH),
            then + Duration::from_secs(59)
        ));
        assert!(!logins.admits_handshake_at(
            "tester",
            CCODE,
            Some(HASH),
            then + Duration::from_secs(61)
        ));
    }

    #[test]
    fn the_store_stays_bounded() {
        let logins = KonamiLogins::new(Unbound::Refuse);
        let now = Instant::now();
        for i in 0..MAX_ISSUED + 10 {
            logins.record_at(
                &format!("id{i}"),
                "s",
                now + Duration::from_millis(i as u64),
            );
        }
        assert_eq!(logins.issued.lock().unwrap().len(), MAX_ISSUED);
        assert!(
            logins
                .secret(&format!("id{}", MAX_ISSUED + 9), now)
                .is_some(),
            "the newest is kept"
        );
    }
}
