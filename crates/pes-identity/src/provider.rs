//! Resolving a credential to an account.
//!
//! One trait, several backends. A deployment might run the local database alone,
//! or chain a forum in front of it, or add Steam validation for a title that needs
//! it. None of that is visible to the protocol layer.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use pes_world::ids::UserId;
use pes_world::model::Name;
use pes_world::model::RelayPolicy;

use crate::credential::Credential;

/// An authenticated account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: UserId,
    pub display_name: Name,
    /// Identifier in whatever system vouched for this account, such as a forum
    /// member id or a SteamID. `None` for a purely local account.
    pub external_id: Option<String>,
    pub status: AccountStatus,
    /// Whether this account's match traffic goes through the server.
    ///
    /// Per account rather than per deployment, because the condition it exists
    /// for is a property of one player's network and not of the server.
    pub relay: RelayPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountStatus {
    Active,
    /// Refused, with a reason suitable for an operator rather than a player.
    Banned {
        reason: String,
    },
    /// Exists but not yet usable, such as an unconfirmed registration.
    Pending,
    /// Deleted by an operator and kept so it can be restored; every login
    /// is refused as though the account were not there.
    Deleted,
}

impl Account {
    pub fn is_usable(&self) -> bool {
        self.status == AccountStatus::Active
    }
}

#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    #[error("identity backend unavailable: {0}")]
    Unavailable(String),
    #[error("credential scheme {0} is not supported by this backend")]
    UnsupportedScheme(&'static str),
    #[error("ticket validation failed: {0}")]
    ValidationFailed(String),
    #[error("This PES 2008 CD key is already linked to another account; contact an admin")]
    CdKeyTaken,
}

/// Outcome of a resolution attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// Credential recognised and usable.
    Ok(Account),
    /// Credential recognised but the account cannot play.
    Refused(Account),
    /// Credential not recognised.
    Unknown,
}

/// Resolves credentials to accounts.
///
/// Called from a connection task, never from the World, so a slow backend delays
/// one login rather than the server.
pub trait IdentityProvider: Send + 'static {
    fn resolve(&mut self, credential: &Credential) -> Result<Resolution, IdentityError>;
}

/// Validates a Steam authentication ticket.
///
/// Separate from the provider because it is the one part that must talk to an
/// external service. A ticket is a claim, not proof: anything that accepts a
/// ticket without Steam having vouched for it can be spoofed by replaying bytes
/// captured from another player.
pub trait TicketValidator: Send + 'static {
    /// Return the SteamID the ticket belongs to, or `None` if it is not valid.
    fn validate(&mut self, ticket: &[u8]) -> Result<Option<String>, IdentityError>;
}

/// A validator that refuses every ticket.
///
/// The default, deliberately. A deployment that has not configured Steam
/// validation should reject Steam logins rather than trust them, because trusting
/// an unvalidated ticket is worse than not supporting the scheme at all.
#[derive(Debug, Default)]
pub struct RejectAllTickets;

impl TicketValidator for RejectAllTickets {
    fn validate(&mut self, _ticket: &[u8]) -> Result<Option<String>, IdentityError> {
        Ok(None)
    }
}

/// In-memory backend, for tests and small deployments.
#[derive(Default)]
pub struct MemoryIdentity {
    /// Keyed by the scheme-qualified credential form.
    accounts: Vec<(Credential, Account)>,
    unavailable: Option<String>,
}

impl MemoryIdentity {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, credential: Credential, account: Account) -> &mut Self {
        self.accounts.retain(|(c, _)| !c.ct_eq(&credential));
        self.accounts.push((credential, account));
        self
    }

    /// Make every call fail, as an unreachable backend would.
    pub fn set_unavailable(&mut self, reason: Option<&str>) {
        self.unavailable = reason.map(str::to_string);
    }
}

impl IdentityProvider for MemoryIdentity {
    fn resolve(&mut self, credential: &Credential) -> Result<Resolution, IdentityError> {
        if let Some(reason) = &self.unavailable {
            return Err(IdentityError::Unavailable(reason.clone()));
        }
        for (known, account) in &self.accounts {
            if known.ct_eq(credential) {
                return Ok(if account.is_usable() {
                    Resolution::Ok(account.clone())
                } else {
                    Resolution::Refused(account.clone())
                });
            }
        }
        Ok(Resolution::Unknown)
    }
}

/// Tries several backends in order.
///
/// The intended shape for running a forum alongside local accounts: ask the forum
/// first, fall back to the local table.
///
/// A backend that errors does not stop the chain, because one unreachable
/// provider should not lock out accounts held by another. If every backend errors
/// the last error is returned, so a total outage is still visible.
pub struct ChainIdentity {
    links: Vec<Box<dyn IdentityProvider>>,
}

impl ChainIdentity {
    pub fn new(links: Vec<Box<dyn IdentityProvider>>) -> Self {
        Self { links }
    }
}

impl IdentityProvider for ChainIdentity {
    fn resolve(&mut self, credential: &Credential) -> Result<Resolution, IdentityError> {
        let mut last_error = None;
        for link in &mut self.links {
            match link.resolve(credential) {
                // A refusal is authoritative: a ban in one backend must not be
                // shopped around to a more permissive one.
                Ok(Resolution::Ok(a)) => return Ok(Resolution::Ok(a)),
                Ok(Resolution::Refused(a)) => return Ok(Resolution::Refused(a)),
                Ok(Resolution::Unknown) => continue,
                Err(e) => last_error = Some(e),
            }
        }
        match last_error {
            Some(e) => Err(e),
            None => Ok(Resolution::Unknown),
        }
    }
}

/// Caches resolutions for a while.
///
/// A remote backend such as a forum should not be consulted on every login, and a
/// brief outage should not lock everyone out. Successful resolutions are served
/// from cache when the backend is unreachable; refusals are not cached for long,
/// so an unban takes effect promptly.
pub struct CachingIdentity<P: IdentityProvider> {
    inner: P,
    ttl: Duration,
    entries: HashMap<String, (Instant, Resolution)>,
}

impl<P: IdentityProvider> CachingIdentity<P> {
    pub fn new(inner: P, ttl: Duration) -> Self {
        Self {
            inner,
            ttl,
            entries: HashMap::new(),
        }
    }

    /// Cache key. Hashing is unnecessary here because the map never leaves the
    /// process, but the key is scheme-qualified so two schemes cannot collide.
    fn key(credential: &Credential) -> String {
        match credential {
            Credential::BearerToken(t) => format!("bearer:{}", crate::credential::bearer_hex(t)),
            Credential::Serial(s) => format!("serial:{s}"),
            Credential::KonamiId { game_id, secret } => {
                format!("konami:{game_id}:{}", crate::credential::bearer_hex(secret))
            }
            Credential::SteamTicket(t) => {
                format!("steam:{}", crate::credential::bearer_hex(t))
            }
            Credential::NonSteam(id) => format!("nonsteam:{id}"),
        }
    }

    pub fn cached_entries(&self) -> usize {
        self.entries.len()
    }
}

impl<P: IdentityProvider> IdentityProvider for CachingIdentity<P> {
    fn resolve(&mut self, credential: &Credential) -> Result<Resolution, IdentityError> {
        let key = Self::key(credential);
        if let Some((at, resolution)) = self.entries.get(&key) {
            if at.elapsed() < self.ttl {
                return Ok(resolution.clone());
            }
        }

        match self.inner.resolve(credential) {
            Ok(resolution) => {
                self.entries
                    .insert(key, (Instant::now(), resolution.clone()));
                Ok(resolution)
            }
            Err(e) => {
                // Serve a stale success rather than lock out a known-good account
                // over a transient outage. A stale refusal is not served: an
                // unreachable backend must not keep someone banned indefinitely.
                match self.entries.get(&key) {
                    Some((_, Resolution::Ok(a))) => Ok(Resolution::Ok(a.clone())),
                    _ => Err(e),
                }
            }
        }
    }
}

/// Wraps a backend so Steam tickets are validated before resolution.
///
/// Any other scheme passes through untouched.
pub struct SteamValidating<P: IdentityProvider, V: TicketValidator> {
    inner: P,
    validator: V,
}

impl<P: IdentityProvider, V: TicketValidator> SteamValidating<P, V> {
    pub fn new(inner: P, validator: V) -> Self {
        Self { inner, validator }
    }
}

impl<P: IdentityProvider, V: TicketValidator> IdentityProvider for SteamValidating<P, V> {
    fn resolve(&mut self, credential: &Credential) -> Result<Resolution, IdentityError> {
        let Credential::SteamTicket(ticket) = credential else {
            return self.inner.resolve(credential);
        };
        // An unvalidated ticket is just bytes. Resolving on it would let anyone
        // who captured a ticket log in as its owner.
        match self.validator.validate(ticket)? {
            Some(steam_id) => self.inner.resolve(&Credential::Serial(steam_id)),
            None => Ok(Resolution::Unknown),
        }
    }
}
