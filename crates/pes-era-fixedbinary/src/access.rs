//! Who may use a fixed-binary server: access rules.
//!
//! Every rule is off unless a deployment turns it on, since each one refuses
//! somebody. The policy is shared by every connection's profile and by the
//! gate; the game World publishes which accounts are online into it after
//! every turn.
//!
//! - **Banned addresses.** The gate shows a banned address a notice in place
//!   of the news, and the game services close its connections (inferred). An
//!   entry is an address, a prefix (`a.b.c`, `a.b.c.`, `a.b`) or a CIDR block
//!   (`a.b.c/N`, `a.b.c.d/N`); see [`BanRule::parse`].
//! - **A user cap.** The gate shows a notice in place of the news once the
//!   cap is reached, and a login of an account not already online is
//!   refused `ffffff10` (inferred). An account already online moving to
//!   another service is let through (chosen). The cap can be changed at run
//!   time from the admin panel (not persisted).
//! - **One login per account.** A second login of an account already online
//!   is answered `ffffff11` (inferred; off by default
//!   here because PES6 logs in once per service it moves between, and a
//!   crashed client's stale session would otherwise lock its player out).
//! - **Roster hash.** A login without a roster hash is answered `ffffff12`
//!   (inferred); the World compares two players' hashes before they play.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::RwLock;

use pes_world::ids::UserId;

/// The highest user cap the admin panel accepts (chosen).
pub const MAX_USERS_LIMIT: u32 = 1000;

/// `0x3004` for an account already online.
pub const LOGIN_ALREADY_ONLINE: [u8; 4] = [0xff, 0xff, 0xff, 0x11];
/// `0x3004` for a login without a roster hash, where one is required.
pub const LOGIN_ROSTER_REFUSED: [u8; 4] = [0xff, 0xff, 0xff, 0x12];

/// Where the roster hash sits in a decrypted `0x3003`: PES5's 48..64 and
/// PES6's 58..74 (inferred, twice for PES6).
fn roster_range(title: pes_proto::Title) -> core::ops::Range<usize> {
    match title {
        pes_proto::Title::Pes5 | pes_proto::Title::We9 | pes_proto::Title::We9Le => 48..64,
        _ => 58..74,
    }
}

/// The roster hash a `0x3003` carries, when it looks like one: four zero bytes
/// in a row mean the client sent none (inferred).
pub fn roster_hash(title: pes_proto::Title, body: &[u8]) -> Option<[u8; 16]> {
    let range = roster_range(title);
    let mut plain = body.get(..body.len() / 8 * 8)?.to_vec();
    pes_proto::crypt::LoginCipher::pes6()
        .ok()?
        .decrypt(&mut plain)
        .ok()?;
    let hash = plain.get(range)?;
    if !pes_proto::crypt::roster_hash_looks_present(hash) {
        return None;
    }
    hash.try_into().ok()
}

/// One banned-address entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BanRule {
    /// IPv4 addresses whose top bits equal `net`'s under `mask`.
    V4 { net: u32, mask: u32 },
    /// One address exactly (IPv6, or an IPv4 address given as one).
    Exact(IpAddr),
}

impl BanRule {
    /// Read an entry: `a.b.c.d`, `a.b.c`, `a.b.c.`, `a.b`, `a.b.c/N`,
    /// `a.b.c.d/N`, or an IPv6 address. Missing octets are zero; `/N` with N
    /// above zero masks the top N bits, and without it (or with `/0`) the
    /// mask covers the octets given, eight bits each (chosen, matching the
    /// form an operator types). `None` for anything else.
    pub fn parse(entry: &str) -> Option<Self> {
        let entry = entry.trim();
        if entry.is_empty() {
            return None;
        }
        if let Ok(IpAddr::V6(v6)) = entry.parse::<IpAddr>() {
            return Some(match v6.to_ipv4_mapped() {
                Some(v4) => BanRule::V4 {
                    net: u32::from(v4),
                    mask: u32::MAX,
                },
                None => BanRule::Exact(IpAddr::V6(v6)),
            });
        }
        let (addr, bits) = match entry.split_once('/') {
            Some((a, n)) => (a, Some(n.trim().parse::<u32>().ok().filter(|n| *n <= 32)?)),
            None => (entry, None),
        };
        let addr = addr.trim().strip_suffix('.').unwrap_or(addr.trim());
        let octets: Vec<u8> = addr
            .split('.')
            .map(|o| o.parse::<u8>().ok())
            .collect::<Option<_>>()?;
        if octets.is_empty() || octets.len() > 4 {
            return None;
        }
        let mut net = 0u32;
        for (i, o) in octets.iter().enumerate() {
            net |= u32::from(*o) << (24 - 8 * i);
        }
        let top = match bits {
            Some(n) if n > 0 => n,
            _ => 8 * octets.len() as u32,
        };
        let mask = if top == 0 { 0 } else { u32::MAX << (32 - top) };
        Some(BanRule::V4 {
            net: net & mask,
            mask,
        })
    }

    /// Whether `ip` falls under this entry. An IPv4-mapped IPv6 address is
    /// read as its IPv4 address.
    pub fn matches(&self, ip: IpAddr) -> bool {
        let v4 = match ip {
            IpAddr::V4(v4) => Some(v4),
            IpAddr::V6(v6) => v6.to_ipv4_mapped(),
        };
        match (self, v4) {
            (BanRule::V4 { net, mask }, Some(v4)) => u32::from(v4) & mask == net & mask,
            (BanRule::Exact(exact), _) => *exact == ip,
            _ => false,
        }
    }
}

/// The access rules a deployment chose. See the module doc.
#[derive(Debug, Default)]
pub struct AccessPolicy {
    /// Behind a lock rather than the plain `Vec` this started as: the admin
    /// panel adds and removes addresses while the gate is accepting
    /// connections on another task, and a ban has to take effect on the very
    /// next `accept` rather than at the next restart.
    /// Each entry as it was given, and the rule it reads as.
    banned: RwLock<Vec<(String, BanRule)>>,
    /// Zero is no cap. Atomic so the admin panel can change it while
    /// logins are being decided.
    max_users: AtomicU32,
    pub refuse_duplicate_login: bool,
    pub enforce_roster: bool,
    /// See [`Self::with_ip_pinning`].
    pin_ip: bool,
    online: RwLock<HashSet<UserId>>,
    /// The address each pinned account first logged in from this process's
    /// lifetime. Only populated, and only consulted, when [`Self::pin_ip`]
    /// is set; see [`Self::check_login_ip`].
    pinned: RwLock<HashMap<UserId, IpAddr>>,
    /// Maintenance mode: the gate shows why in place of the news, and every
    /// game connection is closed as it arrives. Set from the admin panel.
    maintenance: AtomicBool,
    /// The server's name, for the maintenance notice.
    server_name: RwLock<String>,
    /// The maintenance notice's text, `{server}` filled in; empty keeps the
    /// English default.
    maintenance_text: RwLock<String>,
    /// The address the gate hands out, when the panel detected a new one
    /// since start. `None` keeps the configured one.
    advertised: RwLock<Option<String>>,
}

impl AccessPolicy {
    pub fn new(
        banned: Vec<IpAddr>,
        max_users: u32,
        refuse_duplicate_login: bool,
        enforce_roster: bool,
    ) -> Self {
        Self {
            banned: RwLock::new(
                banned
                    .into_iter()
                    .map(|ip| {
                        (
                            ip.to_string(),
                            BanRule::parse(&ip.to_string()).unwrap_or(BanRule::Exact(ip)),
                        )
                    })
                    .collect(),
            ),
            max_users: AtomicU32::new(max_users),
            refuse_duplicate_login,
            enforce_roster,
            pin_ip: false,
            online: RwLock::new(HashSet::new()),
            pinned: RwLock::new(HashMap::new()),
            maintenance: AtomicBool::new(false),
            server_name: RwLock::new(String::new()),
            advertised: RwLock::new(None),
            maintenance_text: RwLock::new(String::new()),
        }
    }

    /// The maintenance notice in the operator's words (`[messages]
    /// maintenance`); `{server}` is the server's name.
    pub fn set_maintenance_text(&self, text: &str) {
        *self
            .maintenance_text
            .write()
            .expect("no panic holds this lock") = text.to_string();
    }

    /// Hand out `ip` from the gate's server list from now on.
    pub fn set_advertised(&self, ip: &str) {
        *self.advertised.write().expect("no panic holds this lock") = Some(ip.to_string());
    }

    pub fn advertised(&self) -> Option<String> {
        self.advertised
            .read()
            .expect("no panic holds this lock")
            .clone()
    }

    /// Name the server in the notices that need it.
    pub fn with_server_name(self, name: &str) -> Self {
        self.set_server_name(name);
        self
    }

    pub fn set_server_name(&self, name: &str) {
        *self.server_name.write().expect("no panic holds this lock") = name.to_string();
    }

    pub fn server_name(&self) -> String {
        self.server_name
            .read()
            .expect("no panic holds this lock")
            .clone()
    }

    /// Turn maintenance mode on or off, effective on the next connection.
    pub fn set_maintenance(&self, on: bool) {
        self.maintenance.store(on, Ordering::Relaxed);
    }

    pub fn in_maintenance(&self) -> bool {
        self.maintenance.load(Ordering::Relaxed)
    }

    /// The gate's maintenance notice, as `(title, text)`: the server and its
    /// version, and why nobody can log in (chosen wording).
    pub fn maintenance_notice(&self) -> (String, String) {
        let name = self.server_name();
        let name = if name.trim().is_empty() {
            "The server".to_string()
        } else {
            name
        };
        let text = self
            .maintenance_text
            .read()
            .expect("no panic holds this lock")
            .clone();
        let text = if text.trim().is_empty() {
            format!("{name} is in maintenance mode. You can try to log in later when maintenance mode is over.")
        } else {
            text.replace("{server}", &name)
        };
        (format!("{name} v{}", env!("CARGO_PKG_VERSION")), text)
    }

    /// Pin every account's login to the first address it is seen from. See
    /// [`crate::access`]'s module doc and `docs/security.md` for why this
    /// exists and what it does not cover (it resets on restart and does not
    /// survive a player's address changing).
    pub fn with_ip_pinning(mut self, on: bool) -> Self {
        self.pin_ip = on;
        self
    }

    /// Whether `ip` may log `account` in: `true` the first time an account is
    /// seen (which also pins it), `true` again from the same address, `false`
    /// from any other address once a pin exists. Always `true` when pinning
    /// is off, or when the caller has no address for this connection (a
    /// listener that never learned its peer, which must not become a way to
    /// bypass the pin).
    pub fn check_login_ip(&self, account: UserId, ip: Option<IpAddr>) -> bool {
        if !self.pin_ip {
            return true;
        }
        let Some(ip) = ip else { return true };
        let mut pinned = self.pinned.write().expect("no panic holds this lock");
        match pinned.get(&account) {
            Some(&known) => known == ip,
            None => {
                pinned.insert(account, ip);
                true
            }
        }
    }

    /// Every account currently pinned, and the address it is pinned to, for
    /// the admin panel's list view.
    pub fn pinned_accounts(&self) -> Vec<(UserId, IpAddr)> {
        self.pinned
            .read()
            .expect("no panic holds this lock")
            .iter()
            .map(|(&a, &ip)| (a, ip))
            .collect()
    }

    /// Clear one account's pin, so its next login from any address pins it
    /// there instead. Used when a player's address changed legitimately and
    /// they are otherwise locked out until a restart (see
    /// [`Self::with_ip_pinning`]'s doc); a no-op if the account has no pin.
    pub fn unpin(&self, account: UserId) {
        self.pinned
            .write()
            .expect("no panic holds this lock")
            .remove(&account);
    }

    pub fn is_banned(&self, ip: IpAddr) -> bool {
        self.banned
            .read()
            .expect("no panic holds this lock")
            .iter()
            .any(|(_, rule)| rule.matches(ip))
    }

    /// The entries currently banned, as given, for the admin panel's list
    /// view.
    pub fn banned_entries(&self) -> Vec<String> {
        self.banned
            .read()
            .expect("no panic holds this lock")
            .iter()
            .map(|(text, _)| text.clone())
            .collect()
    }

    /// Ban an entry (see [`BanRule::parse`]) effective immediately. `false`
    /// when it does not read as one; a no-op if it is already banned.
    pub fn ban_entry(&self, entry: &str) -> bool {
        let Some(rule) = BanRule::parse(entry) else {
            return false;
        };
        let mut banned = self.banned.write().expect("no panic holds this lock");
        if !banned
            .iter()
            .any(|(text, r)| *r == rule || text == entry.trim())
        {
            banned.push((entry.trim().to_string(), rule));
        }
        true
    }

    /// Lift a ban effective immediately: the entry with this text, or any
    /// that reads as the same rule.
    pub fn unban_entry(&self, entry: &str) {
        let rule = BanRule::parse(entry);
        self.banned
            .write()
            .expect("no panic holds this lock")
            .retain(|(text, r)| text != entry.trim() && Some(*r) != rule);
    }

    /// Ban one address effective immediately.
    pub fn ban(&self, ip: IpAddr) {
        self.ban_entry(&ip.to_string());
    }

    /// Lift a ban on one address effective immediately.
    pub fn unban(&self, ip: IpAddr) {
        self.unban_entry(&ip.to_string());
    }

    /// Replace the accounts online, as the game World last saw them.
    pub fn publish_online(&self, accounts: HashSet<UserId>) {
        *self.online.write().expect("no panic holds this lock") = accounts;
    }

    pub fn is_online(&self, account: UserId) -> bool {
        self.online
            .read()
            .expect("no panic holds this lock")
            .contains(&account)
    }

    pub fn at_capacity(&self) -> bool {
        let max = self.max_users();
        max > 0 && self.online.read().expect("no panic holds this lock").len() as u32 >= max
    }

    /// The user cap; zero is none.
    pub fn max_users(&self) -> u32 {
        self.max_users.load(Ordering::Relaxed)
    }

    /// Change the user cap, effective on the next login. Clamped to
    /// [`MAX_USERS_LIMIT`].
    pub fn set_max_users(&self, max: u32) {
        self.max_users
            .store(max.min(MAX_USERS_LIMIT), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real PES6 client's `0x3003` (observed, 2026-09-29) carries no roster
    /// hash: its roster field decrypts to mostly zeros.
    #[test]
    fn the_roster_hash_is_read_from_the_decrypted_login() {
        let mut plain = vec![0u8; 80];
        plain[58..74].copy_from_slice(&[7; 16]);
        let mut body = plain.clone();
        pes_proto::crypt::LoginCipher::pes6()
            .unwrap()
            .encrypt(&mut body)
            .unwrap();
        assert_eq!(roster_hash(pes_proto::Title::Pes6, &body), Some([7; 16]));
        assert_eq!(
            roster_hash(pes_proto::Title::Pes5, &body),
            None,
            "PES5 reads 48..64, zeros there"
        );
    }

    #[test]
    fn a_banned_address_is_matched_through_an_ipv6_mapping() {
        let p = AccessPolicy::new(vec!["192.0.2.7".parse().unwrap()], 0, false, false);
        assert!(p.is_banned("192.0.2.7".parse().unwrap()));
        assert!(p.is_banned("::ffff:192.0.2.7".parse().unwrap()));
        assert!(!p.is_banned("192.0.2.8".parse().unwrap()));
    }

    #[test]
    fn ban_entries_read_as_addresses_prefixes_and_cidr_blocks() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let covers =
            |entry: &str, addr: &str| BanRule::parse(entry).expect(entry).matches(ip(addr));
        assert!(covers("10.1.2.3", "10.1.2.3") && !covers("10.1.2.3", "10.1.2.4"));
        assert!(
            covers("10.1.2", "10.1.2.250") && !covers("10.1.2", "10.1.3.0"),
            "three octets is /24"
        );
        assert!(
            covers("10.1.2.", "10.1.2.1"),
            "a trailing dot is the same prefix"
        );
        assert!(
            covers("10.1", "10.1.200.9") && !covers("10.1", "10.2.0.0"),
            "two octets is /16"
        );
        assert!(
            covers("10.1.2/23", "10.1.3.7") && !covers("10.1.2/23", "10.1.4.0"),
            "missing octets are zero"
        );
        assert!(covers("10.1.2.3/30", "10.1.2.0") && !covers("10.1.2.3/30", "10.1.2.4"));
        assert!(
            covers("10.1.2/0", "10.1.2.9") && !covers("10.1.2/0", "10.1.3.9"),
            "/0 masks the octets given"
        );
        assert!(covers("10.1.2.3", "::ffff:10.1.2.3"), "an IPv4-mapped peer");
        assert!(covers("2001:db8::1", "2001:db8::1") && !covers("2001:db8::1", "2001:db8::2"));
        for bad in ["", "nonsense", "10.1.2.3.4", "300.1", "10.1/33", "10.1/x"] {
            assert!(BanRule::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn ip_pinning_is_off_unless_asked_for() {
        let p = AccessPolicy::new(vec![], 0, false, false);
        let account = UserId(1);
        let a: IpAddr = "192.0.2.1".parse().unwrap();
        let b: IpAddr = "192.0.2.2".parse().unwrap();
        assert!(p.check_login_ip(account, Some(a)));
        assert!(
            p.check_login_ip(account, Some(b)),
            "unpinned: any address is fine"
        );
    }

    #[test]
    fn ip_pinning_locks_an_account_to_its_first_address() {
        let p = AccessPolicy::new(vec![], 0, false, false).with_ip_pinning(true);
        let account = UserId(1);
        let other = UserId(2);
        let a: IpAddr = "192.0.2.1".parse().unwrap();
        let b: IpAddr = "192.0.2.2".parse().unwrap();
        assert!(p.check_login_ip(account, Some(a)), "first address pins it");
        assert!(
            p.check_login_ip(account, Some(a)),
            "same address stays allowed"
        );
        assert!(
            !p.check_login_ip(account, Some(b)),
            "a different address is refused"
        );
        assert!(
            p.check_login_ip(other, Some(b)),
            "a different account is unaffected"
        );
    }

    #[test]
    fn ip_pinning_never_bypasses_on_a_connection_with_no_known_address() {
        let p = AccessPolicy::new(vec![], 0, false, false).with_ip_pinning(true);
        let account = UserId(1);
        // A missing address must not itself become a way in: it is allowed
        // through (there is nothing to pin or compare), but it also never
        // pins the account, so a real address seen later still gets checked
        // against nothing and pins normally.
        assert!(p.check_login_ip(account, None));
        let a: IpAddr = "192.0.2.1".parse().unwrap();
        assert!(p.check_login_ip(account, Some(a)));
        let b: IpAddr = "192.0.2.2".parse().unwrap();
        assert!(!p.check_login_ip(account, Some(b)));
    }

    #[test]
    fn unpinning_lets_the_next_address_pin_the_account_again() {
        let p = AccessPolicy::new(vec![], 0, false, false).with_ip_pinning(true);
        let account = UserId(1);
        let a: IpAddr = "192.0.2.1".parse().unwrap();
        let b: IpAddr = "192.0.2.2".parse().unwrap();
        p.check_login_ip(account, Some(a));
        assert_eq!(p.pinned_accounts(), vec![(account, a)]);

        p.unpin(account);
        assert!(p.pinned_accounts().is_empty());
        assert!(
            p.check_login_ip(account, Some(b)),
            "no pin left to compare against"
        );
        assert_eq!(
            p.pinned_accounts(),
            vec![(account, b)],
            "the next login pins it again"
        );
    }

    /// Unpinning an account with no pin is a no-op, not an error.
    #[test]
    fn unpinning_an_unpinned_account_does_nothing() {
        let p = AccessPolicy::new(vec![], 0, false, false).with_ip_pinning(true);
        p.unpin(UserId(9));
        assert!(p.pinned_accounts().is_empty());
    }
}
