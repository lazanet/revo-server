//! Wiring a game's login packet to the account table, with room for a
//! deployment to say who is allowed in.
//!
//! [`crate::provider::IdentityProvider`] only looks a credential up. Turning an
//! unrecognised one into a fresh account is a write, and a deployment has to be
//! able to say whether that write should happen at all - which is exactly what
//! [`AuthMode`] and [`LoginBackend`] add on top of it.

use crate::credential::Credential;
use crate::provider::{Account, IdentityError, Resolution};

/// Where a PES 2013 Konami ID login stands after the part of it that needs
/// the account table, and before the parts that must not hold it.
///
/// Split so [`LoginGate`] can release the backend's lock for the two slow or
/// policy-bound steps: an argon2 verification, which takes tens of
/// milliseconds and would otherwise stall every other login in the process
/// behind it, and a registration, which the caller may want to refuse (a
/// rate limit, a username rule) before anything is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KonamiIdStep {
    /// Decided already.
    Done(Resolution),
    /// Decided by whether `password` matches this argon2 `hash`. On a match
    /// the caller reports it through [`LoginBackend::konami_id_hash_matched`].
    VerifyHash { account: Account, hash: String },
    /// No account has this name, and the mode allows creating one through
    /// [`LoginBackend::konami_id_register`].
    Register,
}

/// What recording a (scheme, user id) -> account link found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserLink {
    /// New link stored.
    Recorded,
    /// The same link was already stored.
    Already,
    /// The user id is stored for another account, which keeps it.
    Conflict { owner: pes_world::ids::UserId },
}

/// Whether an unrecognised credential is allowed to become an account.
///
/// The default preserves this project's behaviour before any of this existed:
/// every title accepted whatever credential a client presented and treated it
/// as a new player. `Registered` is the opt-in tightening, for a deployment that
/// wants only accounts it (or a player, through the web panel) created on
/// purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthMode {
    /// An unknown credential is provisioned a new account on the spot. What
    /// every title in this project did before an identity layer existed.
    #[default]
    Open,
    /// An unknown credential is refused. Only a credential already linked to an
    /// account - by that account's own player, through the web panel, or by an
    /// admin - may log in.
    Registered,
}

impl AuthMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "open" => Some(Self::Open),
            "registered" => Some(Self::Registered),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            AuthMode::Open => "open",
            AuthMode::Registered => "registered",
        }
    }
}

/// A backend that can both look a credential up and, in [`AuthMode::Open`],
/// provision one that has never been seen before.
///
/// Separate from [`crate::provider::IdentityProvider`] because provisioning is a
/// write and a chained or cached provider has no business doing one: only the
/// backend actually holding the account table can create a row in it.
pub trait LoginBackend: Send {
    /// Resolve `credential`, creating an account for it under `default_name`
    /// when `mode` allows and nothing already holds it.
    fn login(
        &mut self,
        credential: &Credential,
        mode: AuthMode,
        default_name: &str,
    ) -> Result<Resolution, IdentityError>;

    /// Whether `account` itself has `credential` (a linked CD key) on file.
    /// The default asks [`Self::login`] who holds it, which is right for a
    /// backend where a key belongs to one account.
    fn account_has_credential(
        &mut self,
        account: pes_world::ids::UserId,
        credential: &Credential,
    ) -> Result<bool, IdentityError> {
        Ok(matches!(
            self.login(credential, AuthMode::Registered, "")?,
            Resolution::Ok(a) if a.id == account
        ))
    }

    /// Resolve PES 2013's Konami ID login, where `game_id` is the account's
    /// own username and `password` its own password - see
    /// `pes_service_gate::assets::AssetService::gameid_auth`.
    ///
    /// The default treats it as an opaque [`Credential::KonamiId`], which is
    /// every backend's behaviour before this existed. Only `SqliteIdentity`
    /// (in `pes-storage-sqlite`, which cannot be named from this crate
    /// without a dependency cycle) understands the account table's username
    /// and password well enough to check them directly, and overrides this.
    fn login_konami_id(
        &mut self,
        game_id: &str,
        password: &str,
        mode: AuthMode,
    ) -> Result<Resolution, IdentityError> {
        let credential = Credential::KonamiId {
            game_id: game_id.to_string(),
            secret: password.as_bytes().to_vec(),
        };
        self.login(&credential, mode, game_id)
    }

    /// PES 2009's Konami ID login: `game_id` is the account's username and
    /// `md5_hex` the hex MD5 of the password the player typed, which is all
    /// the client ever sends (READ, see [`crate::md5_hex`]).
    ///
    /// The default hands the digest to [`Self::login_konami_id`] as if it
    /// were the password, which is right for a backend that keeps opaque
    /// credentials. `SqliteIdentity` overrides it to compare against the
    /// account's stored game password.
    fn login_konami_id_md5(
        &mut self,
        game_id: &str,
        md5_hex: &str,
        mode: AuthMode,
    ) -> Result<Resolution, IdentityError> {
        self.login_konami_id(game_id, md5_hex, mode)
    }

    /// Remember that `account` logged in as World user `user` under `scheme`
    /// (a title code, or `konami` for PES 2010 to 2013's name hash). A user id
    /// already stored for another account stays with that account. The
    /// default stores nothing, which is right for a backend with no table to
    /// keep it in.
    fn link_user(
        &mut self,
        _scheme: &str,
        _user: i64,
        _account: pes_world::ids::UserId,
    ) -> Result<UserLink, IdentityError> {
        Ok(UserLink::Already)
    }

    /// The game files secret of the account that has `steam_id` (decimal)
    /// linked, if it has one. A non-Steam copy of the game signs its ticket
    /// with it while reporting the account's own Steam id. The default knows
    /// none, so every such ticket is refused.
    fn linked_steam_secret(&mut self, _steam_id: &str) -> Result<Option<String>, IdentityError> {
        Ok(None)
    }

    /// The secret the panel issued for a non-Steam `id` (decimal), if any.
    /// The default knows none, which is right for a backend with no table of
    /// them: every non-Steam login is then refused.
    fn nonsteam_secret(&mut self, _id: &str) -> Result<Option<String>, IdentityError> {
        Ok(None)
    }

    /// The non-revoked public keys bound to `steam_id` (decimal), for the
    /// signed `NSID2` ticket. The default has none, so every such ticket is
    /// refused.
    fn bound_keys(
        &mut self,
        _steam_id: &str,
    ) -> Result<Vec<crate::signed::BoundKey>, IdentityError> {
        Ok(Vec::new())
    }

    /// Note that key `key_id` verified a login at Unix time `now`.
    fn note_key_used(&mut self, _key_id: i64, _now: u64) -> Result<(), IdentityError> {
        Ok(())
    }

    /// First-use binding (`NSID2B`): bind `public_key` (43-character text)
    /// to `steam_id` when the id is linked to an account that has no active
    /// key and the id has none either. The caller has already verified the
    /// ticket's signature under that key. Returns whether a key was bound.
    /// The default binds nothing.
    fn bind_first_key(
        &mut self,
        _steam_id: &str,
        _public_key: &str,
        _now: u64,
    ) -> Result<Option<i64>, IdentityError> {
        Ok(None)
    }

    /// The first step of [`Self::login_konami_id`], for [`LoginGate`]. The
    /// default decides the whole login in one step, which is right for a
    /// backend with nothing slow to verify.
    fn konami_id_begin(
        &mut self,
        game_id: &str,
        password: &str,
        mode: AuthMode,
    ) -> Result<KonamiIdStep, IdentityError> {
        self.login_konami_id(game_id, password, mode)
            .map(KonamiIdStep::Done)
    }

    /// `password` matched the hash [`KonamiIdStep::VerifyHash`] named.
    fn konami_id_hash_matched(
        &mut self,
        _account: &Account,
        _password: &str,
    ) -> Result<(), IdentityError> {
        Ok(())
    }

    /// Create the account [`KonamiIdStep::Register`] said was missing.
    fn konami_id_register(
        &mut self,
        game_id: &str,
        password: &str,
    ) -> Result<Resolution, IdentityError> {
        self.login_konami_id(game_id, password, AuthMode::Open)
    }
}

/// A backend and the mode it should apply, shared across every connection that
/// logs a player in.
///
/// The one thing every login call site needs: somewhere to send a credential
/// and get back a verdict, without knowing whether the backend is SQLite, in
/// memory, or something else a deployment substitutes in a test.
#[derive(Clone)]
pub struct LoginGate {
    backend: std::sync::Arc<std::sync::Mutex<dyn LoginBackend>>,
    mode: AuthMode,
    bound: bool,
    web_logins: std::sync::Arc<std::sync::Mutex<WebLogins>>,
}

/// How long a username and password check on a title's web step stays
/// usable by the game-server login that follows it. **CHOSEN**: the client
/// connects within seconds of the web step; an hour covers a reconnect.
const WEB_LOGIN_TTL: std::time::Duration = std::time::Duration::from_secs(3600);

type WebLogins =
    std::collections::HashMap<std::net::IpAddr, Vec<(Account, String, std::time::Instant)>>;

impl std::fmt::Debug for LoginGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginGate")
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

/// Two gates are equal when they share a backend and a mode. This is state
/// pointing at a resource, not a value a title's tests need to compare in any
/// finer-grained way.
impl PartialEq for LoginGate {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.backend, &other.backend)
            && self.mode == other.mode
            && self.bound == other.bound
    }
}

impl Eq for LoginGate {}

impl LoginGate {
    pub fn new(
        backend: std::sync::Arc<std::sync::Mutex<dyn LoginBackend>>,
        mode: AuthMode,
    ) -> Self {
        Self {
            backend,
            mode,
            bound: false,
            web_logins: Default::default(),
        }
    }

    /// Require every login through this gate to carry a verified signed
    /// ticket (`[auth] steam_login = "bound"`). The gate's [`AuthMode`] is
    /// unaffected; the caller picks it.
    pub fn with_bound(mut self, bound: bool) -> Self {
        self.bound = bound;
        self
    }

    /// Whether every login must carry a verified signed ticket.
    pub fn is_bound(&self) -> bool {
        self.bound
    }

    /// Record that `account` passed a username and password check from `ip`
    /// (a title whose game-server login carries only a CD key). The login
    /// that follows from the same address is then that account's, with the
    /// key as an additional check, instead of the key picking the account.
    /// Use [`Self::note_web_login_as`] where the Game ID typed is known.
    pub fn note_web_login(&self, ip: std::net::IpAddr, account: Account) {
        self.note_web_login_as(ip, "", account);
    }

    /// [`Self::note_web_login`] with the Game ID the client typed, kept
    /// (trimmed, case as typed: the client hashes it as typed) so a game
    /// login whose digest covers the same Game ID is tied to this check and
    /// not to another one from the same address.
    pub fn note_web_login_as(&self, ip: std::net::IpAddr, game_id: &str, account: Account) {
        let mut map = self.web_logins.lock().unwrap_or_else(|e| e.into_inner());
        let now = std::time::Instant::now();
        let list = map.entry(ip).or_default();
        list.retain(|(a, _, at)| a.id != account.id && now.duration_since(*at) < WEB_LOGIN_TTL);
        list.push((account, game_id.trim().to_string(), now));
    }

    /// Accounts that passed a web username and password check from `ip`
    /// within the last hour, newest last.
    pub fn web_logins(&self, ip: std::net::IpAddr) -> Vec<Account> {
        self.web_login_entries(ip)
            .into_iter()
            .map(|(a, _)| a)
            .collect()
    }

    /// [`Self::web_logins`] with each check's Game ID (as typed, empty
    /// where the check did not record one).
    pub fn web_login_entries(&self, ip: std::net::IpAddr) -> Vec<(Account, String)> {
        let mut map = self.web_logins.lock().unwrap_or_else(|e| e.into_inner());
        let now = std::time::Instant::now();
        let Some(list) = map.get_mut(&ip) else {
            return Vec::new();
        };
        list.retain(|(_, _, at)| now.duration_since(*at) < WEB_LOGIN_TTL);
        list.iter()
            .map(|(a, g, _)| (a.clone(), g.clone()))
            .collect()
    }

    /// [`LoginBackend::account_has_credential`], a backend that cannot
    /// answer logged and treated as not having it.
    pub fn account_has_credential(
        &self,
        account: pes_world::ids::UserId,
        credential: &Credential,
    ) -> bool {
        match self.lock().account_has_credential(account, credential) {
            Ok(has) => has,
            Err(e) => {
                tracing::error!(error = %e, "identity backend did not answer; refusing the login");
                false
            }
        }
    }

    pub fn mode(&self) -> AuthMode {
        self.mode
    }

    /// Resolve a credential, in the gate's own mode.
    ///
    /// A poisoned lock (a prior panic while holding it) is recovered rather than
    /// propagated: one connection's bug must not lock every other login out for
    /// the life of the process. A backend error is logged and answered as
    /// [`Resolution::Unknown`], which is the fail-closed answer for a gate: an
    /// unreachable account table must refuse a login it cannot check rather than
    /// wave it through.
    pub fn check(&self, credential: &Credential, default_name: &str) -> Resolution {
        let mut backend = match self.backend.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        match backend.login(credential, self.mode, default_name) {
            Ok(resolution) => resolution,
            Err(e) => {
                tracing::error!(error = %e, "identity backend did not answer; refusing the login");
                Resolution::Unknown
            }
        }
    }

    /// Resolve a credential without ever creating an account, whatever the
    /// gate's mode: an unknown credential is [`Resolution::Unknown`].
    pub fn lookup(&self, credential: &Credential) -> Resolution {
        let mut backend = match self.backend.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        match backend.login(credential, AuthMode::Registered, "") {
            Ok(resolution) => resolution,
            Err(e) => {
                tracing::error!(error = %e, "identity backend did not answer; refusing the login");
                Resolution::Unknown
            }
        }
    }

    /// [`LoginBackend::linked_steam_secret`], with a backend that cannot
    /// answer logged and treated as having none.
    pub fn linked_steam_secret(&self, steam_id: &str) -> Option<String> {
        match self.lock().linked_steam_secret(steam_id) {
            Ok(secret) => secret,
            Err(e) => {
                tracing::error!(error = %e, "identity backend did not answer; refusing the login");
                None
            }
        }
    }

    /// [`LoginBackend::bound_keys`]; a backend that cannot answer is logged
    /// and treated as having none, so the login is refused.
    pub fn bound_keys(&self, steam_id: &str) -> Vec<crate::signed::BoundKey> {
        match self.lock().bound_keys(steam_id) {
            Ok(keys) => keys,
            Err(e) => {
                tracing::error!(error = %e, "identity backend did not answer; refusing the login");
                Vec::new()
            }
        }
    }

    /// [`LoginBackend::note_key_used`]; a failure is logged and ignored.
    pub fn note_key_used(&self, key_id: i64, now: u64) {
        if let Err(e) = self.lock().note_key_used(key_id, now) {
            tracing::warn!(error = %e, "could not record the key's last use");
        }
    }

    /// [`LoginBackend::bind_first_key`]; a failure is logged and refuses the
    /// binding.
    pub fn bind_first_key(&self, steam_id: &str, public_key: &str, now: u64) -> Option<i64> {
        match self.lock().bind_first_key(steam_id, public_key, now) {
            Ok(key) => key,
            Err(e) => {
                tracing::error!(error = %e, "identity backend did not answer; refusing the login");
                None
            }
        }
    }

    /// The secret issued for a non-Steam id. A backend that cannot answer is
    /// logged and treated as having none, so the login is refused.
    pub fn nonsteam_secret(&self, id: &str) -> Option<String> {
        match self.lock().nonsteam_secret(id) {
            Ok(secret) => secret,
            Err(e) => {
                tracing::error!(error = %e, "identity backend did not answer; refusing the login");
                None
            }
        }
    }

    /// [`Self::check`]'s counterpart for PES 2013's Konami ID login. See
    /// [`LoginBackend::login_konami_id`].
    pub fn check_konami_id(&self, game_id: &str, password: &str) -> Resolution {
        self.check_konami_id_with(game_id, password, |_| true)
    }

    /// [`Self::check_konami_id`], asking `may_register` before an unknown
    /// name becomes an account. The backend's lock is held for the table
    /// lookups only: never across the argon2 verification and never across
    /// `may_register`.
    pub fn check_konami_id_with(
        &self,
        game_id: &str,
        password: &str,
        may_register: impl FnOnce(&str) -> bool,
    ) -> Resolution {
        let refused = |e: IdentityError| {
            tracing::error!(error = %e, "identity backend did not answer; refusing the login");
            Resolution::Unknown
        };
        let step = self.lock().konami_id_begin(game_id, password, self.mode);
        match step {
            Ok(KonamiIdStep::Done(resolution)) => resolution,
            Ok(KonamiIdStep::VerifyHash { account, hash }) => {
                if !crate::password::verify(password, &hash) {
                    return Resolution::Unknown;
                }
                match self.lock().konami_id_hash_matched(&account, password) {
                    Ok(()) => Resolution::Ok(account),
                    Err(e) => refused(e),
                }
            }
            Ok(KonamiIdStep::Register) => {
                if !may_register(game_id) {
                    return Resolution::Unknown;
                }
                self.lock()
                    .konami_id_register(game_id, password)
                    .unwrap_or_else(refused)
            }
            Err(e) => refused(e),
        }
    }

    /// PES 2009's Konami ID login, where the client posts the hex MD5 of the
    /// password. See [`LoginBackend::login_konami_id_md5`]. Nothing slow to
    /// verify (the game password is compared, not a password hash), so one
    /// step under the lock.
    pub fn check_konami_id_md5(&self, game_id: &str, md5_hex: &str) -> Resolution {
        match self.lock().login_konami_id_md5(game_id, md5_hex, self.mode) {
            Ok(resolution) => resolution,
            Err(e) => {
                tracing::error!(error = %e, "identity backend did not answer; refusing the login");
                Resolution::Unknown
            }
        }
    }

    /// Record that `account` logged in as World user `user` under `scheme`.
    /// See [`LoginBackend::link_user`]. A conflict is logged and the first
    /// owner keeps the id, so one player's data is never shown to another; a
    /// backend error is logged and does not fail the login.
    pub fn link_user(&self, scheme: &str, user: i64, account: pes_world::ids::UserId) {
        match self.lock().link_user(scheme, user, account) {
            Ok(UserLink::Conflict { owner }) => tracing::warn!(
                scheme,
                user,
                account = account.get(),
                owner = owner.get(),
                "user id already linked to another account; keeping the first"
            ),
            Ok(_) => {}
            Err(e) => tracing::error!(error = %e, "could not record the account link"),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, dyn LoginBackend + 'static> {
        match self.backend.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{AccountStatus, IdentityProvider, MemoryIdentity};
    use pes_world::ids::UserId;
    use pes_world::model::{Name, RelayPolicy};

    /// `MemoryIdentity` never provisions on its own, so wrapping it in
    /// [`LoginBackend`] here is what tests `Open` actually creating something.
    struct TestBackend {
        inner: MemoryIdentity,
        next_id: u32,
    }

    impl LoginBackend for TestBackend {
        fn login(
            &mut self,
            credential: &Credential,
            mode: AuthMode,
            default_name: &str,
        ) -> Result<Resolution, IdentityError> {
            match self.inner.resolve(credential)? {
                Resolution::Unknown if mode == AuthMode::Open => {
                    let id = UserId(self.next_id);
                    self.next_id += 1;
                    let account = Account {
                        id,
                        display_name: Name::new(default_name),
                        external_id: None,
                        status: AccountStatus::Active,
                        relay: RelayPolicy::Direct,
                    };
                    self.inner.insert(credential.clone(), account.clone());
                    Ok(Resolution::Ok(account))
                }
                other => Ok(other),
            }
        }
    }

    fn gate(mode: AuthMode) -> LoginGate {
        LoginGate::new(
            std::sync::Arc::new(std::sync::Mutex::new(TestBackend {
                inner: MemoryIdentity::new(),
                next_id: 1,
            })),
            mode,
        )
    }

    #[test]
    fn open_mode_provisions_an_unknown_credential() {
        let gate = gate(AuthMode::Open);
        let cred = Credential::BearerToken(vec![1, 2, 3, 4]);
        let resolution = gate.check(&cred, "newcomer");
        assert!(matches!(&resolution, Resolution::Ok(a) if a.display_name.as_str() == "newcomer"));
        // The same credential now resolves to the same account rather than
        // provisioning a second one.
        let again = gate.check(&cred, "newcomer");
        assert_eq!(resolution, again);
    }

    #[test]
    fn registered_mode_refuses_an_unknown_credential() {
        let gate = gate(AuthMode::Registered);
        let cred = Credential::BearerToken(vec![9, 9, 9, 9]);
        assert_eq!(gate.check(&cred, "nobody"), Resolution::Unknown);
    }

    /// A backend that answers the Konami ID steps from fixed values and
    /// records what it was asked.
    struct Steps {
        begin: KonamiIdStep,
        matched: Vec<String>,
        registered: Vec<String>,
    }

    fn account(id: u32) -> Account {
        Account {
            id: UserId(id),
            display_name: Name::new("p"),
            external_id: None,
            status: AccountStatus::Active,
            relay: RelayPolicy::Direct,
        }
    }

    impl LoginBackend for Steps {
        fn login(
            &mut self,
            _: &Credential,
            _: AuthMode,
            _: &str,
        ) -> Result<Resolution, IdentityError> {
            unreachable!("the Konami ID path does not use this")
        }
        fn konami_id_begin(
            &mut self,
            _: &str,
            _: &str,
            _: AuthMode,
        ) -> Result<KonamiIdStep, IdentityError> {
            Ok(self.begin.clone())
        }
        fn konami_id_hash_matched(
            &mut self,
            _: &Account,
            password: &str,
        ) -> Result<(), IdentityError> {
            self.matched.push(password.to_string());
            Ok(())
        }
        fn konami_id_register(
            &mut self,
            game_id: &str,
            _: &str,
        ) -> Result<Resolution, IdentityError> {
            self.registered.push(game_id.to_string());
            Ok(Resolution::Ok(account(9)))
        }
    }

    fn steps(begin: KonamiIdStep) -> (std::sync::Arc<std::sync::Mutex<Steps>>, LoginGate) {
        let backend = std::sync::Arc::new(std::sync::Mutex::new(Steps {
            begin,
            matched: vec![],
            registered: vec![],
        }));
        let gate = LoginGate::new(backend.clone(), AuthMode::Open);
        (backend, gate)
    }

    #[test]
    fn a_hash_step_is_verified_by_the_gate_and_reported_only_on_a_match() {
        let hash = crate::password::hash("right");
        let (backend, gate) = steps(KonamiIdStep::VerifyHash {
            account: account(3),
            hash,
        });
        assert_eq!(gate.check_konami_id("p", "wrong"), Resolution::Unknown);
        assert!(backend.lock().unwrap().matched.is_empty());
        assert_eq!(
            gate.check_konami_id("p", "right"),
            Resolution::Ok(account(3))
        );
        assert_eq!(backend.lock().unwrap().matched, ["right"]);
    }

    /// The registration policy runs with the backend unlocked, and a refusal
    /// writes nothing.
    #[test]
    fn registration_asks_first_without_holding_the_backend() {
        let (backend, gate) = steps(KonamiIdStep::Register);
        let refused = gate.check_konami_id_with("newcomer", "pw", |name| {
            assert_eq!(name, "newcomer");
            assert!(
                backend.try_lock().is_ok(),
                "the backend is locked while the policy runs"
            );
            false
        });
        assert_eq!(refused, Resolution::Unknown);
        assert!(backend.lock().unwrap().registered.is_empty());
        assert_eq!(
            gate.check_konami_id_with("newcomer", "pw", |_| true),
            Resolution::Ok(account(9))
        );
        assert_eq!(backend.lock().unwrap().registered, ["newcomer"]);
    }

    #[test]
    fn a_backend_error_is_a_refusal_not_a_panic() {
        struct AlwaysFails;
        impl LoginBackend for AlwaysFails {
            fn login(
                &mut self,
                _: &Credential,
                _: AuthMode,
                _: &str,
            ) -> Result<Resolution, IdentityError> {
                Err(IdentityError::Unavailable("down".into()))
            }
        }
        let gate = LoginGate::new(
            std::sync::Arc::new(std::sync::Mutex::new(AlwaysFails)),
            AuthMode::Open,
        );
        assert_eq!(
            gate.check(&Credential::Serial("x".into()), "x"),
            Resolution::Unknown
        );
    }
}
