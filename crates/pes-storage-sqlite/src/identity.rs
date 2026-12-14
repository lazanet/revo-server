//! Database-backed identity.
//!
//! An account holds many credentials, one per scheme. That is what lets the same
//! person log in from PES6 with a bearer token and from PES 2021 with a Steam
//! account without becoming two players, and it is the shape a forum integration
//! plugs into: the forum provisions a credential row and the game server keeps
//! doing nothing but lookup.

use pes_identity::{
    bearer_hex, Account, AccountStatus, AuthMode, Credential, IdentityError, IdentityProvider,
    KonamiIdStep, LoginBackend, Resolution, UserLink,
};
use pes_world::ids::UserId;
use pes_world::model::Name;
use pes_world::model::RelayPolicy;
use rusqlite::{params, Connection, OptionalExtension};

/// Schema. Applied on open; safe to re-run.
pub const IDENTITY_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS accounts (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    display_name TEXT NOT NULL,
    external_id  TEXT,
    status       TEXT NOT NULL DEFAULT 'active',
    ban_reason   TEXT,
    relay        TEXT NOT NULL DEFAULT 'direct'
);

CREATE TABLE IF NOT EXISTS credentials (
    scheme  TEXT NOT NULL,
    value   TEXT NOT NULL,
    account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    PRIMARY KEY (scheme, value)
);

CREATE INDEX IF NOT EXISTS idx_credentials_account ON credentials(account);
";

/// Columns added after the first release.
///
/// `CREATE TABLE IF NOT EXISTS` does nothing to a table that already exists, so a
/// database created before a column was added would never gain it and every
/// query naming it would fail. Adding them here is what makes an existing
/// deployment survive an upgrade.
///
/// Each is applied unconditionally and its "duplicate column" error ignored,
/// which is the ordinary SQLite idiom: there is no `ADD COLUMN IF NOT EXISTS`.
const MIGRATIONS: &[&str] = &[
    "ALTER TABLE accounts ADD COLUMN relay TEXT NOT NULL DEFAULT 'direct'",
    // The web panel's own login, layered onto the same table an implicitly
    // created game account lives in. `username` and `password_hash` are both
    // nullable: an account created by a title's own login (a bearer token, a
    // Steam id) has neither until its player visits the panel and sets one, and
    // an account is one row either way it started.
    "ALTER TABLE accounts ADD COLUMN username TEXT",
    "ALTER TABLE accounts ADD COLUMN password_hash TEXT",
    "ALTER TABLE accounts ADD COLUMN admin INTEGER NOT NULL DEFAULT 0",
    // The PES6/WE2007 CD key a player entered, kept so a later password
    // change can recompute the login digest it feeds
    // (`pes_identity::pes6_login_digest`). Not a secret by itself - the
    // digest is what the client compares - but there is nothing to gain by
    // exposing it either, so it is only ever read back to recompute, never
    // shown.
    "ALTER TABLE accounts ADD COLUMN pes6_cdkey TEXT",
    // A Steam profile linked through the account page, kept alongside the
    // `serial` credential so the page can show a name instead of a bare
    // SteamID64. `steam_verified` is set once a fetch of Steam's own public
    // profile confirmed the id (or the id was accepted unchecked, in
    // `steam_verify = "none"`), so the page can say which happened.
    "ALTER TABLE accounts ADD COLUMN steam_persona TEXT",
    "ALTER TABLE accounts ADD COLUMN steam_verified INTEGER NOT NULL DEFAULT 0",
    // The server-generated credential PES6/WE2007 and PES 2013 log in with
    // instead of the account's own website password. Plaintext, not hashed:
    // see `pes_identity::generate_game_password`'s doc for why. Null until
    // something asks for one - [`SqliteIdentity::ensure_game_password`] - so
    // an account nobody has ever linked a game to costs nothing extra.
    "ALTER TABLE accounts ADD COLUMN game_password TEXT",
    // The PES5 CD key, kept the same way as `pes6_cdkey` above and for the
    // same reason: a later game-password change has to recompute the login
    // digest it feeds. **Chosen**: nothing in this project has read a PES5
    // client's own login, so this reuses PES6/WE2007's digest formula
    // (`pes_identity::pes6_login_digest`) on the assumption that PES5 shares
    // it, which is the simplest assumption available and not yet checked
    // against a real client.
    "ALTER TABLE accounts ADD COLUMN pes5_cdkey TEXT",
    // WE2007, WE9 and WE9 LE, each with a CD key of its own (a player may
    // own several of these games), under the same **chosen** digest as PES5.
    "ALTER TABLE accounts ADD COLUMN we2007_cdkey TEXT",
    "ALTER TABLE accounts ADD COLUMN we9le_cdkey TEXT",
    "ALTER TABLE accounts ADD COLUMN we9_cdkey TEXT",
    // PES 2009-2013 read a CD key from the registry to start, and log in with
    // a Konami ID, so these keys feed no login digest.
    "ALTER TABLE accounts ADD COLUMN pes2009_cdkey TEXT",
    "ALTER TABLE accounts ADD COLUMN pes2010_cdkey TEXT",
    "ALTER TABLE accounts ADD COLUMN pes2011_cdkey TEXT",
    "ALTER TABLE accounts ADD COLUMN pes2012_cdkey TEXT",
    "ALTER TABLE accounts ADD COLUMN pes2013_cdkey TEXT",
    // An address for the web panel's optional email verification and
    // password reset (`crate::mail`, wired from `pes_server::web`). Both
    // null until a player sets one; `email_verified` starts unset even for
    // an address just typed in, since nothing has proven receipt of it yet.
    "ALTER TABLE accounts ADD COLUMN email TEXT",
    "ALTER TABLE accounts ADD COLUMN email_verified INTEGER NOT NULL DEFAULT 0",
    // Every game's CD key, by the game name the deployment's `[[cd_keys]]`
    // configuration gives it. `login_digest` marks a key the game's own login
    // is built from, so a new game password recomputes it. The per-game
    // columns above predate this table and are copied into it.
    "CREATE TABLE IF NOT EXISTS cd_keys (\
     account INTEGER NOT NULL, game TEXT NOT NULL, cd_key TEXT NOT NULL, \
     login_digest INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (account, game))",
    "INSERT OR IGNORE INTO cd_keys (account, game, cd_key, login_digest) \
     SELECT id, 'pes5', pes5_cdkey, 1 FROM accounts WHERE pes5_cdkey IS NOT NULL",
    "INSERT OR IGNORE INTO cd_keys (account, game, cd_key, login_digest) \
     SELECT id, 'we9', we9_cdkey, 1 FROM accounts WHERE we9_cdkey IS NOT NULL",
    "INSERT OR IGNORE INTO cd_keys (account, game, cd_key, login_digest) \
     SELECT id, 'we9le', we9le_cdkey, 1 FROM accounts WHERE we9le_cdkey IS NOT NULL",
    "INSERT OR IGNORE INTO cd_keys (account, game, cd_key, login_digest) \
     SELECT id, 'pes6', pes6_cdkey, 1 FROM accounts WHERE pes6_cdkey IS NOT NULL",
    "INSERT OR IGNORE INTO cd_keys (account, game, cd_key, login_digest) \
     SELECT id, 'we2007', we2007_cdkey, 1 FROM accounts WHERE we2007_cdkey IS NOT NULL",
    "INSERT OR IGNORE INTO cd_keys (account, game, cd_key, login_digest) \
     SELECT id, 'pes2009', pes2009_cdkey, 0 FROM accounts WHERE pes2009_cdkey IS NOT NULL",
    "INSERT OR IGNORE INTO cd_keys (account, game, cd_key, login_digest) \
     SELECT id, 'pes2010', pes2010_cdkey, 0 FROM accounts WHERE pes2010_cdkey IS NOT NULL",
    "INSERT OR IGNORE INTO cd_keys (account, game, cd_key, login_digest) \
     SELECT id, 'pes2011', pes2011_cdkey, 0 FROM accounts WHERE pes2011_cdkey IS NOT NULL",
    "INSERT OR IGNORE INTO cd_keys (account, game, cd_key, login_digest) \
     SELECT id, 'pes2012', pes2012_cdkey, 0 FROM accounts WHERE pes2012_cdkey IS NOT NULL",
    "INSERT OR IGNORE INTO cd_keys (account, game, cd_key, login_digest) \
     SELECT id, 'pes2013', pes2013_cdkey, 0 FROM accounts WHERE pes2013_cdkey IS NOT NULL",
    // An account's warnings, bans and inactive marks, with when each ends
    // (`expires` 0 is permanent) and whether it still stands. See
    // [`SqliteIdentity::add_sanction`].
    "CREATE TABLE IF NOT EXISTS sanctions (\
     id INTEGER PRIMARY KEY AUTOINCREMENT, account INTEGER NOT NULL, kind TEXT NOT NULL, \
     reason TEXT NOT NULL, created INTEGER NOT NULL, expires INTEGER NOT NULL, \
     active INTEGER NOT NULL DEFAULT 1)",
    // The PES4 lobby's launcher ticket (`pes-server`'s `web_pes4`), so the
    // launch line a player copied once survives a restart.
    "ALTER TABLE accounts ADD COLUMN pes4_ticket TEXT",
    // The panel's profile card: country (an ISO 3166 alpha-2 code), a
    // favourite team's name and a short bio, all typed on the website. Null
    // until set.
    "ALTER TABLE accounts ADD COLUMN country TEXT",
    "ALTER TABLE accounts ADD COLUMN fav_team TEXT",
    "ALTER TABLE accounts ADD COLUMN bio TEXT",
    // Server announcements by email are opt-in: a verified address alone is
    // not consent to be mailed anything but what the player asked for.
    "ALTER TABLE accounts ADD COLUMN announce_opt_in INTEGER NOT NULL DEFAULT 0",
    // Registration invites for a closed test. `used_at` 0 is unused; a code
    // is spent by the one UPDATE that moves it off 0.
    "CREATE TABLE IF NOT EXISTS invites (\
     code TEXT PRIMARY KEY, created INTEGER NOT NULL, expires INTEGER NOT NULL, \
     created_by INTEGER NOT NULL, used_by INTEGER, used_at INTEGER NOT NULL DEFAULT 0)",
    // Problem reports from testers. `resolved_at` 0 is open.
    "CREATE TABLE IF NOT EXISTS problem_reports (\
     id INTEGER PRIMARY KEY AUTOINCREMENT, account INTEGER NOT NULL, created INTEGER NOT NULL, \
     title TEXT NOT NULL, error_code TEXT NOT NULL, player TEXT NOT NULL, \
     other_player TEXT NOT NULL, happened TEXT NOT NULL, menu_path TEXT NOT NULL, \
     description TEXT NOT NULL, resolved_at INTEGER NOT NULL DEFAULT 0, resolved_by INTEGER)",
    // Which account logged in as which World user id, recorded at the login.
    // `scheme` is a title code, or `konami` for the name hash PES 2010 to
    // PES 2013 derive. The first account to claim a user id keeps it.
    "CREATE TABLE IF NOT EXISTS user_links (\
     scheme TEXT NOT NULL, user INTEGER NOT NULL, account INTEGER NOT NULL, \
     PRIMARY KEY (scheme, user))",
    "CREATE INDEX IF NOT EXISTS idx_user_links_account ON user_links (account)",
    // The non-Steam identity the panel issued an account: the id its client
    // reports as a Steam id and the secret its tickets are signed with. One per
    // account; the id is also a `nonsteam` credential so the usual lookup
    // finds the account. The secret is kept in the clear because the server
    // needs it to check a MAC and the panel shows it back to its owner.
    "CREATE TABLE IF NOT EXISTS nonsteam_ids (\
     account INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE, \
     id TEXT NOT NULL UNIQUE, secret TEXT NOT NULL)",
    // The secret an account's downloaded game files sign their tickets with.
    // The identity they sign for is the account's linked Steam id, so there is
    // no id column. Kept in the clear for the same reason as `nonsteam_ids`.
    "CREATE TABLE IF NOT EXISTS game_files_secrets (\
     account INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE, \
     secret TEXT NOT NULL)",
    // The token a PES 2008 download carries in place of a CD key. PES 2008's
    // login sends the key and nothing else, so a key that many copies share
    // cannot pick an account; the token can. One per account; it is also a
    // `pes2008:` serial credential, so the key-only login finds the account.
    "CREATE TABLE IF NOT EXISTS pes2008_tokens (\
     account INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE, \
     token TEXT NOT NULL UNIQUE)",
    // The key a PES6 download carries when the account linked none of its
    // own. The client's login is `MD5(key || game password)`, so the key
    // alone does not pick an account; this one is a code the game's own check
    // accepts (`pes_identity::pes6_code_accepted`), and the digest made from it
    // is a `bearer` credential of the account. One per account.
    "CREATE TABLE IF NOT EXISTS pes6_keys (\
     account INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE, \
     key TEXT NOT NULL UNIQUE)",
    // Ed25519 public keys bound to a Steam id, for the signed `NSID2` login
    // ticket. A key is bound only after the browser step proved the account
    // owns the id. `public_key` is the 43-character base64url text. A revoked
    // key stays as a row so the account's list shows it ended; it verifies
    // nothing.
    "CREATE TABLE IF NOT EXISTS launcher_keys (\
     id INTEGER PRIMARY KEY AUTOINCREMENT, \
     account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE, \
     steam_id TEXT NOT NULL, public_key TEXT NOT NULL, client TEXT NOT NULL DEFAULT '', \
     created INTEGER NOT NULL, last_used INTEGER NOT NULL DEFAULT 0, \
     revoked INTEGER NOT NULL DEFAULT 0, UNIQUE (steam_id, public_key))",
    "CREATE INDEX IF NOT EXISTS idx_launcher_keys_account ON launcher_keys (account)",
    // A registration the client started and the browser has yet to finish.
    // `device_code` is what only the polling client holds; `user_code` is what
    // the person types or follows. `status` is pending, bound or denied;
    // expiry is by `expires`, not a status.
    "CREATE TABLE IF NOT EXISTS pending_registrations (\
     device_code TEXT PRIMARY KEY, user_code TEXT NOT NULL UNIQUE, \
     steam_id TEXT NOT NULL, public_key TEXT NOT NULL, \
     title TEXT NOT NULL DEFAULT '', client TEXT NOT NULL DEFAULT '', \
     created INTEGER NOT NULL, expires INTEGER NOT NULL, \
     status TEXT NOT NULL DEFAULT 'pending', account INTEGER)",
];

/// Applied every open, unlike [`MIGRATIONS`]: an index has no "already exists"
/// error to swallow, `CREATE ... IF NOT EXISTS` already does that.
///
/// Case-insensitive and partial: only rows that actually have a username
/// compete for one, so the many accounts a game's own login provisioned before
/// this existed - `username IS NULL` - never collide with each other or with
/// a name a player later chooses.
const INDEXES: &[&str] = &[
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_accounts_username \
     ON accounts (LOWER(username)) WHERE username IS NOT NULL",
    // Same shape as the username index and for the same reason: only rows
    // that actually have an email compete for one, so two accounts with
    // `email IS NULL` never collide.
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_accounts_email \
     ON accounts (LOWER(email)) WHERE email IS NOT NULL",
];

fn migrate(conn: &Connection) -> Result<(), IdentityError> {
    for statement in MIGRATIONS {
        match conn.execute(statement, []) {
            Ok(_) => tracing::debug!(statement, "applied schema migration"),
            // Already there, which is the usual case and not a problem.
            Err(rusqlite::Error::SqliteFailure(_, Some(ref msg)))
                if msg.contains("duplicate column name") => {}
            Err(e) => return Err(to_err(e)),
        }
    }
    for statement in INDEXES {
        conn.execute(statement, []).map_err(to_err)?;
    }
    Ok(())
}

fn to_err(e: rusqlite::Error) -> IdentityError {
    IdentityError::Unavailable(e.to_string())
}

/// The stored form of a credential: a scheme and an opaque value.
///
/// Secrets are hex-encoded rather than stored raw so the column is text and safe
/// to move between databases.
fn stored_form(credential: &Credential) -> (&'static str, String) {
    match credential {
        Credential::BearerToken(t) => ("bearer", bearer_hex(t)),
        Credential::Serial(s) => ("serial", s.clone()),
        Credential::KonamiId { game_id, secret } => {
            ("konami-id", format!("{game_id}:{}", bearer_hex(secret)))
        }
        // A raw ticket is never a stable identifier: it changes every session.
        // Steam logins must go through a validator that turns the ticket into a
        // SteamID, which is then stored as a serial.
        Credential::SteamTicket(_) => ("steam-ticket-unresolved", String::new()),
        Credential::NonSteam(id) => ("nonsteam", id.clone()),
    }
}

/// What [`SqliteIdentity::link_credential_exclusive`] decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkOutcome {
    Linked,
    /// Already held by a different account, named so the caller can say so
    /// rather than silently doing nothing.
    AlreadyLinkedTo(UserId),
}

/// What a sanction is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SanctionKind {
    /// A warning: nothing is refused while it stands.
    Warning,
    /// A ban: the account's logins are refused while it stands.
    Ban,
    /// Marked inactive by an operator; nothing is refused.
    Inactive,
}

impl SanctionKind {
    pub fn code(self) -> &'static str {
        match self {
            Self::Warning => "W",
            Self::Ban => "B",
            Self::Inactive => "I",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "W" => Some(Self::Warning),
            "B" => Some(Self::Ban),
            "I" => Some(Self::Inactive),
            _ => None,
        }
    }
}

/// One row of an account's sanction history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanctionRow {
    pub id: i64,
    pub account: UserId,
    pub kind: SanctionKind,
    pub reason: String,
    pub created: i64,
    /// Unix seconds; 0 is permanent.
    pub expires: i64,
    pub active: bool,
}

/// SQLite-backed identity.
pub struct SqliteIdentity {
    conn: Connection,
}

impl SqliteIdentity {
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self, IdentityError> {
        let conn = Connection::open(path).map_err(to_err)?;
        Self::init(conn)
    }

    pub fn in_memory() -> Result<Self, IdentityError> {
        let conn = Connection::open_in_memory().map_err(to_err)?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, IdentityError> {
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(to_err)?;
        conn.execute_batch(IDENTITY_SCHEMA).map_err(to_err)?;
        migrate(&conn)?;
        let mut store = Self { conn };
        store.settle_shared_cd_keys()?;
        Ok(store)
    }

    /// Create an account and return its id.
    pub fn create_account(
        &mut self,
        display_name: &str,
        external_id: Option<&str>,
    ) -> Result<UserId, IdentityError> {
        self.conn
            .execute(
                "INSERT INTO accounts (display_name, external_id) VALUES (?1, ?2)",
                params![display_name, external_id],
            )
            .map_err(to_err)?;
        Ok(UserId(self.conn.last_insert_rowid() as u32))
    }

    /// Attach a credential to an account.
    ///
    /// Replaces any existing binding for the same scheme and value, so
    /// re-provisioning is idempotent.
    pub fn add_credential(
        &mut self,
        account: UserId,
        credential: &Credential,
    ) -> Result<(), IdentityError> {
        let (scheme, value) = stored_form(credential);
        if value.is_empty() {
            return Err(IdentityError::UnsupportedScheme(credential.scheme()));
        }
        self.conn
            .execute(
                "INSERT INTO credentials (scheme, value, account) VALUES (?1, ?2, ?3)
                 ON CONFLICT(scheme, value) DO UPDATE SET account = ?3",
                params![scheme, value, account.get()],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// Whether this account's matches are relayed. See [`RelayPolicy`].
    ///
    /// The admin control for the feature. There is deliberately no way to set it
    /// for everyone at once: relaying costs the operator bandwidth for the
    /// length of every match, so turning it on is a decision about one player.
    pub fn set_relay(&mut self, account: UserId, policy: RelayPolicy) -> Result<(), IdentityError> {
        let changed = self
            .conn
            .execute(
                "UPDATE accounts SET relay = ?2 WHERE id = ?1",
                params![account.get(), policy.as_str()],
            )
            .map_err(to_err)?;
        if changed == 0 {
            return Err(IdentityError::Unavailable(format!(
                "no account with id {}",
                account.get()
            )));
        }
        Ok(())
    }

    /// What an account's relay policy currently is.
    pub fn relay(&self, account: UserId) -> Result<RelayPolicy, IdentityError> {
        let stored: Option<String> = self
            .conn
            .query_row(
                "SELECT relay FROM accounts WHERE id = ?1",
                params![account.get()],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)?;
        Ok(stored
            .and_then(|s| RelayPolicy::parse(&s))
            .unwrap_or_default())
    }

    /// Every account an operator has turned relaying on for.
    ///
    /// So a deployment can be asked what it is paying bandwidth for without
    /// reading the table by hand.
    pub fn relayed_accounts(&self) -> Result<Vec<(UserId, String)>, IdentityError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, display_name FROM accounts WHERE relay = 'relayed' ORDER BY id")
            .map_err(to_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((UserId(r.get::<_, i64>(0)? as u32), r.get::<_, String>(1)?))
            })
            .map_err(to_err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(to_err)
    }

    /// Ban an account, or lift a ban by passing `None`.
    pub fn set_ban(&mut self, account: UserId, reason: Option<&str>) -> Result<(), IdentityError> {
        // Lifting a ban leaves a deleted account deleted.
        let sql = if reason.is_some() {
            "UPDATE accounts SET status = ?2, ban_reason = ?3 WHERE id = ?1"
        } else {
            "UPDATE accounts SET status = ?2, ban_reason = ?3 WHERE id = ?1 AND status != 'deleted'"
        };
        let status = if reason.is_some() { "banned" } else { "active" };
        self.conn
            .execute(sql, params![account.get(), status, reason])
            .map_err(to_err)?;
        Ok(())
    }

    /// Record a sanction from `now` for `days` (0 is permanent). A ban also
    /// bans the account ([`Self::set_ban`]) with the same reason.
    pub fn add_sanction(
        &mut self,
        account: UserId,
        kind: SanctionKind,
        reason: &str,
        now: i64,
        days: i64,
    ) -> Result<i64, IdentityError> {
        let expires = if days <= 0 { 0 } else { now + days * 86_400 };
        self.conn
            .execute(
                "INSERT INTO sanctions (account, kind, reason, created, expires, active) VALUES (?1, ?2, ?3, ?4, ?5, 1)",
                params![account.get(), kind.code(), reason, now, expires],
            )
            .map_err(to_err)?;
        let id = self.conn.last_insert_rowid();
        if kind == SanctionKind::Ban {
            self.set_ban(account, Some(reason))?;
        }
        Ok(id)
    }

    /// An account's sanctions, newest first.
    pub fn sanctions(&self, account: UserId) -> Result<Vec<SanctionRow>, IdentityError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, account, kind, reason, created, expires, active FROM sanctions \
                 WHERE account = ?1 ORDER BY id DESC",
            )
            .map_err(to_err)?;
        let rows = stmt
            .query_map(params![account.get()], |r| {
                Ok(SanctionRow {
                    id: r.get(0)?,
                    account: UserId(r.get::<_, i64>(1)? as u32),
                    kind: SanctionKind::from_code(&r.get::<_, String>(2)?)
                        .unwrap_or(SanctionKind::Warning),
                    reason: r.get(3)?,
                    created: r.get(4)?,
                    expires: r.get(5)?,
                    active: r.get::<_, i64>(6)? != 0,
                })
            })
            .map_err(to_err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(to_err)
    }

    /// End every sanction whose time is up. A ban ending lifts the account's
    /// ban when no other ban stands; returns the accounts so unbanned.
    pub fn expire_sanctions(&mut self, now: i64) -> Result<Vec<UserId>, IdentityError> {
        let ending: Vec<(i64, i64, String)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id, account, kind FROM sanctions WHERE active = 1 AND expires > 0 AND expires <= ?1")
                .map_err(to_err)?;
            let rows = stmt
                .query_map(params![now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(to_err)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(to_err)?
        };
        let mut lifted = Vec::new();
        for (id, account, kind) in ending {
            self.conn
                .execute("UPDATE sanctions SET active = 0 WHERE id = ?1", params![id])
                .map_err(to_err)?;
            if kind == "B"
                && !self.has_active_sanction(UserId(account as u32), SanctionKind::Ban)?
            {
                self.set_ban(UserId(account as u32), None)?;
                lifted.push(UserId(account as u32));
            }
        }
        Ok(lifted)
    }

    /// End an account's standing sanctions of one kind now; a ban also lifts
    /// the account's ban.
    pub fn lift_sanctions(
        &mut self,
        account: UserId,
        kind: SanctionKind,
    ) -> Result<(), IdentityError> {
        self.conn
            .execute(
                "UPDATE sanctions SET active = 0 WHERE account = ?1 AND kind = ?2 AND active = 1",
                params![account.get(), kind.code()],
            )
            .map_err(to_err)?;
        if kind == SanctionKind::Ban {
            self.set_ban(account, None)?;
        }
        Ok(())
    }

    /// Whether a sanction of this kind stands on the account.
    pub fn has_active_sanction(
        &self,
        account: UserId,
        kind: SanctionKind,
    ) -> Result<bool, IdentityError> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM sanctions WHERE account = ?1 AND kind = ?2 AND active = 1",
                params![account.get(), kind.code()],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)
            .map_err(to_err)
    }

    /// Bans of this account that have ended.
    pub fn expired_bans(&self, account: UserId) -> Result<u32, IdentityError> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM sanctions WHERE account = ?1 AND kind = 'B' AND active = 0",
                params![account.get()],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n as u32)
            .map_err(to_err)
    }

    /// Whether the account was banned at or after `since`.
    pub fn banned_since(&self, account: UserId, since: i64) -> Result<bool, IdentityError> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM sanctions WHERE account = ?1 AND kind = 'B' AND created >= ?2",
                params![account.get(), since],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)
            .map_err(to_err)
    }

    /// Credentials attached to an account, as scheme names.
    pub fn credential_schemes(&self, account: UserId) -> Result<Vec<String>, IdentityError> {
        let mut stmt = self
            .conn
            .prepare("SELECT scheme FROM credentials WHERE account = ?1 ORDER BY scheme")
            .map_err(to_err)?;
        let rows = stmt
            .query_map(params![account.get()], |r| r.get::<_, String>(0))
            .map_err(to_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(to_err)
    }

    /// Every credential attached to an account, scheme and stored value both.
    ///
    /// **The stored value is a real secret for a bearer token or a Konami ID** -
    /// see [`stored_form`] -- so this is safe to show back to the account's
    /// own player, who is meant to see their own login token, and wrong to show
    /// to anyone else. A caller answering an admin's request should show the
    /// scheme alone (`credential_schemes`) and never this.
    pub fn credentials_of(&self, account: UserId) -> Result<Vec<(String, String)>, IdentityError> {
        let mut stmt = self
            .conn
            .prepare("SELECT scheme, value FROM credentials WHERE account = ?1 ORDER BY scheme")
            .map_err(to_err)?;
        let rows = stmt
            .query_map(params![account.get()], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(to_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(to_err)
    }

    /// Detach one credential, so a player can drop a link without an admin.
    pub fn remove_credential(&mut self, scheme: &str, value: &str) -> Result<(), IdentityError> {
        self.conn
            .execute(
                "DELETE FROM credentials WHERE scheme = ?1 AND value = ?2",
                params![scheme, value],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// Attach a credential to an account, first detaching one specific stale
    /// value of the same scheme, if named.
    ///
    /// [`Self::add_credential`] always reassigns a credential to the account
    /// asking for it, which is right for an admin relinking a mislinked
    /// account by hand but wrong for a digest recomputed whenever the linked
    /// CD key or the account's own game password changes: inserting without
    /// clearing the old value first would leave the stale digest still
    /// resolving to this account alongside the new one. `old_value` names
    /// exactly the row to drop rather than every row of the scheme for this
    /// account, because PES5 and PES6/WE2007 both store a bearer digest under
    /// the same "bearer" scheme on one account - deleting the whole scheme
    /// here would erase whichever of the two this call is not recomputing.
    fn replace_credential(
        &mut self,
        account: UserId,
        old_value: Option<&str>,
        credential: &Credential,
    ) -> Result<(), IdentityError> {
        let (scheme, _) = stored_form(credential);
        if let Some(old_value) = old_value {
            self.conn
                .execute(
                    "DELETE FROM credentials WHERE account = ?1 AND scheme = ?2 AND value = ?3",
                    params![account.get(), scheme, old_value],
                )
                .map_err(to_err)?;
        }
        self.add_credential(account, credential)
    }

    /// Attach a credential to an account, refusing rather than reassigning it
    /// when another account already holds it.
    ///
    /// For a player linking their own Steam id from the account page: unlike
    /// [`Self::add_credential`], a credential someone else already holds must
    /// not be silently taken from them.
    pub fn link_credential_exclusive(
        &mut self,
        account: UserId,
        credential: &Credential,
    ) -> Result<LinkOutcome, IdentityError> {
        match self.resolve(credential)? {
            Resolution::Ok(other) | Resolution::Refused(other) if other.id != account => {
                Ok(LinkOutcome::AlreadyLinkedTo(other.id))
            }
            _ => {
                self.add_credential(account, credential)?;
                Ok(LinkOutcome::Linked)
            }
        }
    }

    /// The account's non-Steam identity, as `(id, secret)`.
    pub fn nonsteam_identity(
        &self,
        account: UserId,
    ) -> Result<Option<(String, String)>, IdentityError> {
        self.conn
            .query_row(
                "SELECT id, secret FROM nonsteam_ids WHERE account = ?1",
                params![account.get()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(to_err)
    }

    /// Issue the account a non-Steam identity, or return the one it has. With
    /// `rotate` the secret is replaced and the id kept, which is how a leaked
    /// secret is retired.
    pub fn issue_nonsteam_identity(
        &mut self,
        account: UserId,
        rotate: bool,
    ) -> Result<(String, String), IdentityError> {
        if let Some((id, secret)) = self.nonsteam_identity(account)? {
            if !rotate {
                return Ok((id, secret));
            }
            let fresh = pes_identity::nonsteam::generate_secret();
            self.conn
                .execute(
                    "UPDATE nonsteam_ids SET secret = ?2 WHERE account = ?1",
                    params![account.get(), fresh],
                )
                .map_err(to_err)?;
            return Ok((id, fresh));
        }
        let secret = pes_identity::nonsteam::generate_secret();
        loop {
            let id = pes_identity::nonsteam::generate_id().to_string();
            let inserted = self.conn.execute(
                "INSERT OR IGNORE INTO nonsteam_ids (account, id, secret) VALUES (?1, ?2, ?3)",
                params![account.get(), id, secret],
            );
            match inserted.map_err(to_err)? {
                1 => {
                    self.add_credential(account, &Credential::NonSteam(id.clone()))?;
                    return Ok((id, secret));
                }
                // The id was taken (the account cannot already have a row):
                // draw another.
                _ => continue,
            }
        }
    }

    /// Take the account's non-Steam identity away; its client's logins are
    /// refused from then on.
    pub fn revoke_nonsteam_identity(&mut self, account: UserId) -> Result<(), IdentityError> {
        if let Some((id, _)) = self.nonsteam_identity(account)? {
            self.remove_credential("nonsteam", &id)?;
        }
        self.conn
            .execute(
                "DELETE FROM nonsteam_ids WHERE account = ?1",
                params![account.get()],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// The account's PES 2008 token, if one was ever made.
    pub fn pes2008_token(&self, account: UserId) -> Result<Option<String>, IdentityError> {
        self.conn
            .query_row(
                "SELECT token FROM pes2008_tokens WHERE account = ?1",
                params![account.get()],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)
    }

    /// The account's PES 2008 token, made on first use. With `rotate` it is
    /// replaced and the old one stops resolving, which ends every earlier
    /// download.
    pub fn ensure_pes2008_token(
        &mut self,
        account: UserId,
        rotate: bool,
    ) -> Result<String, IdentityError> {
        let old = self.pes2008_token(account)?;
        // A token made before tokens were valid registration codes does not
        // pass the game's own check, so the next download gets a valid one.
        // The old value keeps resolving, so downloads already handed out
        // (which carry a patch that skips the check) keep working.
        let legacy = old
            .as_deref()
            .is_some_and(|t| !pes_identity::pes2008_code_accepted(t));
        if let (Some(token), false, false) = (&old, rotate, legacy) {
            return Ok(token.clone());
        }
        let fresh = loop {
            let candidate = pes_identity::generate_pes2008_token();
            let taken: Option<i64> = self
                .conn
                .query_row(
                    "SELECT 1 FROM pes2008_tokens WHERE token = ?1",
                    params![candidate],
                    |r| r.get(0),
                )
                .optional()
                .map_err(to_err)?;
            if taken.is_none() {
                break candidate;
            }
        };
        if let (Some(old), false) = (old, legacy && !rotate) {
            if let Some(credential) = pes_identity::pes2008_key_credential(&old) {
                self.remove_credential("serial", &stored_form(&credential).1)?;
            }
        }
        self.conn
            .execute(
                "INSERT INTO pes2008_tokens (account, token) VALUES (?1, ?2) \
                 ON CONFLICT(account) DO UPDATE SET token = excluded.token",
                params![account.get(), fresh],
            )
            .map_err(to_err)?;
        if let Some(credential) = pes_identity::pes2008_key_credential(&fresh) {
            self.add_credential(account, &credential)?;
        }
        Ok(fresh)
    }

    /// The account's issued PES6 key, if one was ever made.
    pub fn pes6_issued_key(&self, account: UserId) -> Result<Option<String>, IdentityError> {
        self.conn
            .query_row(
                "SELECT key FROM pes6_keys WHERE account = ?1",
                params![account.get()],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)
    }

    /// The account's issued PES6 key, made on first use. With `rotate` it is
    /// replaced and the login digest built from the old one stops resolving.
    /// The key's login digest is a `bearer` credential, kept in step with the
    /// game password by [`Self::regenerate_game_password`].
    pub fn ensure_pes6_key(
        &mut self,
        account: UserId,
        rotate: bool,
    ) -> Result<String, IdentityError> {
        let old = self.pes6_issued_key(account)?;
        let game_password = self.ensure_game_password(account)?;
        if let (Some(key), false) = (&old, rotate) {
            // Re-register the digest, so an account that existed before the
            // credential did (or lost it) still logs in.
            if let Some(digest) = pes_identity::pes6_login_digest(key, &game_password) {
                self.add_credential(account, &Credential::BearerToken(digest.to_vec()))?;
            }
            return Ok(key.clone());
        }
        let fresh = loop {
            let candidate = pes_identity::generate_pes6_key();
            let taken: Option<i64> = self
                .conn
                .query_row(
                    "SELECT 1 FROM pes6_keys WHERE key = ?1",
                    params![candidate],
                    |r| r.get(0),
                )
                .optional()
                .map_err(to_err)?;
            if taken.is_none() {
                break candidate;
            }
        };
        let old_digest = old
            .as_deref()
            .and_then(|k| pes_identity::pes6_login_digest(k, &game_password))
            .map(|d| bearer_hex(&d));
        self.conn
            .execute(
                "INSERT INTO pes6_keys (account, key) VALUES (?1, ?2) \
                 ON CONFLICT(account) DO UPDATE SET key = excluded.key",
                params![account.get(), fresh],
            )
            .map_err(to_err)?;
        if let Some(digest) = pes_identity::pes6_login_digest(&fresh, &game_password) {
            self.replace_credential(
                account,
                old_digest.as_deref(),
                &Credential::BearerToken(digest.to_vec()),
            )?;
        }
        Ok(fresh)
    }

    /// The secret the account's game files sign with, if one was ever made.
    pub fn game_files_secret(&self, account: UserId) -> Result<Option<String>, IdentityError> {
        self.conn
            .query_row(
                "SELECT secret FROM game_files_secrets WHERE account = ?1",
                params![account.get()],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)
    }

    /// The account's game files secret, made on first use. With `rotate` it is
    /// replaced, which ends every earlier download.
    pub fn ensure_game_files_secret(
        &mut self,
        account: UserId,
        rotate: bool,
    ) -> Result<String, IdentityError> {
        if !rotate {
            if let Some(secret) = self.game_files_secret(account)? {
                return Ok(secret);
            }
        }
        let secret = pes_identity::nonsteam::generate_secret();
        self.conn
            .execute(
                "INSERT INTO game_files_secrets (account, secret) VALUES (?1, ?2) \
                 ON CONFLICT(account) DO UPDATE SET secret = excluded.secret",
                params![account.get(), secret],
            )
            .map_err(to_err)?;
        Ok(secret)
    }

    /// The CD key stored for `game`, if any. See [`Self::link_cd_key`].
    pub fn cd_key(&self, account: UserId, game: &str) -> Result<Option<String>, IdentityError> {
        self.conn
            .query_row(
                "SELECT cd_key FROM cd_keys WHERE account = ?1 AND game = ?2",
                params![account.get(), game],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)
    }

    /// Every account holding `game`'s `cd_key`, earliest link first. Keys are
    /// compared by their letters and digits, upper-cased, so dashes, spaces
    /// and case do not make two spellings of one key different.
    pub fn cd_key_holders(&self, game: &str, cd_key: &str) -> Result<Vec<UserId>, IdentityError> {
        fn canon(key: &str) -> String {
            key.chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_uppercase())
                .collect()
        }
        let wanted = canon(cd_key);
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        let mut statement = self
            .conn
            .prepare("SELECT account, cd_key FROM cd_keys WHERE game = ?1 ORDER BY rowid")
            .map_err(to_err)?;
        let rows = statement
            .query_map(params![game], |r| {
                Ok((r.get::<_, u32>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(rows
            .into_iter()
            .filter(|(_, key)| canon(key) == wanted)
            .map(|(account, _)| UserId(account))
            .collect())
    }

    /// Every `(game, key)` linked to more than one account, with the holders
    /// earliest first. Keys linked before the one-account rule can be here.
    pub fn shared_cd_keys(&self) -> Result<Vec<(String, String, Vec<UserId>)>, IdentityError> {
        let mut statement = self
            .conn
            .prepare("SELECT game, cd_key, account FROM cd_keys ORDER BY rowid")
            .map_err(to_err)?;
        let rows = statement
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, u32>(2)?,
                ))
            })
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        let mut groups: Vec<(String, String, Vec<UserId>)> = Vec::new();
        for (game, key, account) in rows {
            let canon: String = key
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_uppercase())
                .collect();
            match groups.iter_mut().find(|(g, k, _)| {
                *g == game
                    && k.chars()
                        .filter(char::is_ascii_alphanumeric)
                        .map(|c| c.to_ascii_uppercase())
                        .collect::<String>()
                        == canon
            }) {
                Some((_, _, holders)) => holders.push(UserId(account)),
                None => groups.push((game, key, vec![UserId(account)])),
            }
        }
        groups.retain(|(_, _, holders)| holders.len() > 1);
        Ok(groups)
    }

    /// Drop `account`'s CD key for `game` and the credentials built from it,
    /// so an admin can free a key for its rightful owner.
    pub fn unlink_cd_key(&mut self, account: UserId, game: &str) -> Result<bool, IdentityError> {
        let Some(key) = self.cd_key(account, game)? else {
            return Ok(false);
        };
        let digest_row: Option<bool> = self
            .conn
            .query_row(
                "SELECT login_digest FROM cd_keys WHERE account = ?1 AND game = ?2",
                params![account.get(), game],
                |r| Ok(r.get::<_, i64>(0)? != 0),
            )
            .optional()
            .map_err(to_err)?;
        if digest_row == Some(true) {
            if let Some(password) = self.game_password(account)? {
                if let Some(d) = pes_identity::pes6_login_digest(&key, &password) {
                    self.remove_credential("bearer", &bearer_hex(&d))?;
                }
            }
        }
        let key_credential = match game {
            "pes2008" => pes_identity::pes2008_key_credential(&key),
            "pes2009" => pes_identity::pes2009_key_credential(&key),
            _ => None,
        };
        if let Some(credential) = key_credential {
            let (scheme, value) = stored_form(&credential);
            self.conn
                .execute(
                    "DELETE FROM credentials WHERE account = ?1 AND scheme = ?2 AND value = ?3",
                    params![account.get(), scheme, value],
                )
                .map_err(to_err)?;
        }
        self.conn
            .execute(
                "DELETE FROM cd_keys WHERE account = ?1 AND game = ?2",
                params![account.get(), game],
            )
            .map_err(to_err)?;
        // A key still held elsewhere keeps its key-only credential.
        if let Some(first) = self.cd_key_holders(game, &key)?.first().copied() {
            let remaining = match game {
                "pes2008" => pes_identity::pes2008_key_credential(&key),
                "pes2009" => pes_identity::pes2009_key_credential(&key),
                _ => None,
            };
            if let Some(credential) = remaining {
                self.add_credential(first, &credential)?;
            }
        }
        Ok(true)
    }

    /// Point every key-derived credential of a key that several accounts
    /// hold at the earliest holder, so login stops depending on which
    /// account linked last. Returns how many keys were shared. Rows are left
    /// in place for an admin to unlink.
    pub fn settle_shared_cd_keys(&mut self) -> Result<usize, IdentityError> {
        let shared = self.shared_cd_keys()?;
        for (game, key, holders) in &shared {
            let first = holders[0];
            tracing::warn!(
                game,
                accounts = ?holders.iter().map(|h| h.get()).collect::<Vec<_>>(),
                "CD key linked to several accounts; login resolves to the first"
            );
            let credential = match game.as_str() {
                "pes2008" => pes_identity::pes2008_key_credential(key),
                "pes2009" => pes_identity::pes2009_key_credential(key),
                _ => None,
            };
            if let Some(credential) = credential {
                self.add_credential(first, &credential)?;
            }
        }
        Ok(shared.len())
    }

    /// Every CD key this account has linked, as `(game, key)`.
    pub fn cd_keys(&self, account: UserId) -> Result<Vec<(String, String)>, IdentityError> {
        let mut statement = self
            .conn
            .prepare("SELECT game, cd_key FROM cd_keys WHERE account = ?1 ORDER BY game")
            .map_err(to_err)?;
        let rows = statement
            .query_map(params![account.get()], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(to_err)?
            .collect::<Result<Vec<(String, String)>, _>>()
            .map_err(to_err);
        rows
    }

    /// The account's PES4 launcher ticket, if one was ever issued.
    pub fn pes4_ticket(&self, account: UserId) -> Result<Option<String>, IdentityError> {
        self.conn
            .query_row(
                "SELECT pes4_ticket FROM accounts WHERE id = ?1",
                params![account.get()],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)
            .map(Option::flatten)
    }

    /// Keep the account's PES4 launcher ticket.
    pub fn set_pes4_ticket(&mut self, account: UserId, ticket: &str) -> Result<(), IdentityError> {
        self.conn
            .execute(
                "UPDATE accounts SET pes4_ticket = ?2 WHERE id = ?1",
                params![account.get(), ticket],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// The account a PES4 launcher ticket belongs to.
    pub fn account_for_pes4_ticket(&self, ticket: &str) -> Result<Option<UserId>, IdentityError> {
        self.conn
            .query_row(
                "SELECT id FROM accounts WHERE pes4_ticket = ?1",
                params![ticket],
                |r| r.get::<_, u32>(0),
            )
            .optional()
            .map_err(to_err)
            .map(|id| id.map(UserId))
    }

    pub fn pes6_cdkey(&self, account: UserId) -> Result<Option<String>, IdentityError> {
        self.cd_key(account, "pes6")
    }

    pub fn pes5_cdkey(&self, account: UserId) -> Result<Option<String>, IdentityError> {
        self.cd_key(account, "pes5")
    }

    /// Store `game`'s CD key exactly as given. With `login_digest`, also
    /// store the login digest the game's own login is inferred to send for
    /// this key, the account's username and its **game password** (see
    /// [`pes_identity::pes6_login_digest`]), replacing this game's previous
    /// digest and only that one (see [`Self::replace_credential`]).
    ///
    /// Returns whether a digest was stored: a key too long for the digest's
    /// input is still stored, with no digest.
    pub fn link_cd_key(
        &mut self,
        account: UserId,
        game: &str,
        cd_key: &str,
        login_digest: bool,
    ) -> Result<bool, IdentityError> {
        // Only PES 2008's login is decided by the key alone, so only there two
        // accounts holding it would make the credential built from it resolve
        // to whichever linked last. Every other title's account is decided by
        // username and password (or a digest of them), and the key is only a
        // check, so several accounts may hold one key.
        let other_holders = self
            .cd_key_holders(game, cd_key)?
            .iter()
            .any(|holder| *holder != account);
        if other_holders && game == "pes2008" {
            return Err(IdentityError::CdKeyTaken);
        }
        let game_password = self.ensure_game_password(account)?;
        let old: Option<(String, bool)> = self
            .conn
            .query_row(
                "SELECT cd_key, login_digest FROM cd_keys WHERE account = ?1 AND game = ?2",
                params![account.get(), game],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)),
            )
            .optional()
            .map_err(to_err)?;
        let old_digest = old
            .clone()
            .filter(|(_, had_digest)| *had_digest)
            .and_then(|(old_key, _)| pes_identity::pes6_login_digest(&old_key, &game_password))
            .map(|d| bearer_hex(&d));
        self.conn
            .execute(
                "INSERT INTO cd_keys (account, game, cd_key, login_digest) VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT (account, game) DO UPDATE SET cd_key = excluded.cd_key, \
                 login_digest = excluded.login_digest",
                params![account.get(), game, cd_key, login_digest as i64],
            )
            .map_err(to_err)?;
        // PES 2008's and PES 2009's logins carry the key itself, so the key
        // is the credential their `auth.mode = "registered"` checks; see
        // `pes_identity::pes2009_key_credential`.
        let key_credential: Option<fn(&str) -> Option<Credential>> = match game {
            "pes2008" => Some(pes_identity::pes2008_key_credential),
            "pes2009" => Some(pes_identity::pes2009_key_credential),
            _ => None,
        };
        if let Some(credential_of) = key_credential {
            let old_value = old
                .as_ref()
                .and_then(|(old_key, _)| credential_of(old_key))
                .map(|c| stored_form(&c).1);
            if let Some(credential) = credential_of(cd_key) {
                // A key another account already holds keeps pointing at its
                // first holder: the key-only fallback must not move to
                // whoever linked last.
                if other_holders {
                    if let Some(old_value) = old_value.as_deref() {
                        self.conn
                            .execute(
                                "DELETE FROM credentials WHERE account = ?1 AND scheme = 'serial' AND value = ?2",
                                params![account.get(), old_value],
                            )
                            .map_err(to_err)?;
                    }
                } else {
                    self.replace_credential(account, old_value.as_deref(), &credential)?;
                }
            }
        }
        let new_digest = if login_digest {
            pes_identity::pes6_login_digest(cd_key, &game_password)
        } else {
            None
        };
        match new_digest {
            Some(digest) => {
                self.replace_credential(
                    account,
                    old_digest.as_deref(),
                    &Credential::BearerToken(digest.to_vec()),
                )?;
                Ok(true)
            }
            None => {
                if let Some(old_digest) = old_digest {
                    self.remove_credential("bearer", &old_digest)?;
                }
                Ok(false)
            }
        }
    }

    pub fn link_pes6(
        &mut self,
        account: UserId,
        cd_key: &str,
    ) -> Result<Option<()>, IdentityError> {
        self.link_cd_key(account, "pes6", cd_key, true)
            .map(|stored| stored.then_some(()))
    }

    pub fn link_pes5(
        &mut self,
        account: UserId,
        cd_key: &str,
    ) -> Result<Option<()>, IdentityError> {
        self.link_cd_key(account, "pes5", cd_key, true)
            .map(|stored| stored.then_some(()))
    }

    /// The account's game password, generating and storing one on first use
    /// if it has none yet - an account created before this column existed,
    /// or one that has never linked a game or opened the panel.
    pub fn ensure_game_password(&mut self, account: UserId) -> Result<String, IdentityError> {
        if let Some(existing) = self.game_password(account)? {
            return Ok(existing);
        }
        let password = pes_identity::generate_game_password();
        self.set_game_password(account, &password)?;
        Ok(password)
    }

    /// The account's game password, if one has ever been generated for it.
    pub fn game_password(&self, account: UserId) -> Result<Option<String>, IdentityError> {
        self.conn
            .query_row(
                "SELECT game_password FROM accounts WHERE id = ?1",
                params![account.get()],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)
            .map(Option::flatten)
    }

    fn set_game_password(&mut self, account: UserId, password: &str) -> Result<(), IdentityError> {
        self.conn
            .execute(
                "UPDATE accounts SET game_password = ?2 WHERE id = ?1",
                params![account.get(), password],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// Replace an account's game password with a freshly generated one, for
    /// the panel's "Regenerate" button.
    ///
    /// Every linked CD key's stored login digest is recomputed against the new password in the same step, since the
    /// digest embeds it; the player has to retype the new password in the
    /// client to match. PES 2013's Konami ID password needs no such
    /// recomputation: [`Self::pes2013_password_step`] reads the column
    /// directly at login time.
    pub fn regenerate_game_password(&mut self, account: UserId) -> Result<String, IdentityError> {
        let old_password = self.game_password(account)?;
        let password = pes_identity::generate_game_password();
        self.set_game_password(account, &password)?;
        {
            let keys: Vec<String> = {
                let mut statement = self
                    .conn
                    .prepare("SELECT cd_key FROM cd_keys WHERE account = ?1 AND login_digest != 0")
                    .map_err(to_err)?;
                let rows = statement
                    .query_map(params![account.get()], |r| r.get(0))
                    .map_err(to_err)?
                    .collect::<Result<Vec<String>, _>>()
                    .map_err(to_err)?;
                rows
            };
            for cd_key in keys {
                self.recompute_bearer_digest(account, &cd_key, old_password.as_deref(), &password)?;
            }
            if let Some(issued) = self.pes6_issued_key(account)? {
                self.recompute_bearer_digest(account, &issued, old_password.as_deref(), &password)?;
            }
        }
        Ok(password)
    }

    /// Move a linked PES5/PES6/WE2007 bearer digest from `old_password` to
    /// `new_password` for the same account, username and CD key - the
    /// [`Self::regenerate_game_password`] step, pulled out because it has to
    /// run once per linked title and each run must only touch its own row
    /// (see [`Self::replace_credential`]).
    fn recompute_bearer_digest(
        &mut self,
        account: UserId,
        cd_key: &str,
        old_password: Option<&str>,
        new_password: &str,
    ) -> Result<(), IdentityError> {
        let Some(new_digest) = pes_identity::pes6_login_digest(cd_key, new_password) else {
            return Ok(());
        };
        let old_digest = old_password
            .and_then(|old| pes_identity::pes6_login_digest(cd_key, old))
            .map(|d| bearer_hex(&d));
        self.replace_credential(
            account,
            old_digest.as_deref(),
            &Credential::BearerToken(new_digest.to_vec()),
        )
    }

    /// Record what a Steam profile fetch found for a linked SteamID64, or
    /// that none was fetched at all (`persona = None`, `verified = false`,
    /// under `steam_verify = "none"`).
    pub fn set_steam_profile(
        &mut self,
        account: UserId,
        persona: Option<&str>,
        verified: bool,
    ) -> Result<(), IdentityError> {
        self.conn
            .execute(
                "UPDATE accounts SET steam_persona = ?2, steam_verified = ?3 WHERE id = ?1",
                params![account.get(), persona, verified as i64],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// The persona name and verification state stored for this account's
    /// linked Steam id, if any fetch has ever recorded one.
    pub fn steam_profile(&self, account: UserId) -> Result<(Option<String>, bool), IdentityError> {
        self.conn
            .query_row(
                "SELECT steam_persona, steam_verified FROM accounts WHERE id = ?1",
                params![account.get()],
                |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)? != 0)),
            )
            .optional()
            .map_err(to_err)
            .map(|row| row.unwrap_or((None, false)))
    }

    /// Register a new web account: a username and password, with no game
    /// credential attached yet.
    ///
    /// `username` is compared case-insensitively against [`INDEXES`]'s unique
    /// index, so a duplicate surfaces as a constraint violation here rather than
    /// two accounts quietly sharing a login.
    pub fn register(&mut self, username: &str, password: &str) -> Result<UserId, IdentityError> {
        self.register_hashed(username, &pes_identity::password::hash(password))
    }

    /// [`Self::register`] with the password already hashed by
    /// [`pes_identity::password::hash`], so a caller holding this behind a
    /// lock can do the slow part before taking it.
    pub fn register_hashed(&mut self, username: &str, hash: &str) -> Result<UserId, IdentityError> {
        self.conn
            .execute(
                "INSERT INTO accounts (display_name, username, password_hash) VALUES (?1, ?1, ?2)",
                params![username, hash],
            )
            .map_err(|e| match e {
                rusqlite::Error::SqliteFailure(_, Some(ref msg)) if msg.contains("UNIQUE") => {
                    IdentityError::Unavailable(format!("username {username:?} is already taken"))
                }
                e => to_err(e),
            })?;
        Ok(UserId(self.conn.last_insert_rowid() as u32))
    }

    /// Check a username and password against the web panel's own login.
    ///
    /// `Ok(None)` covers both "no such username" and "wrong password", which is
    /// deliberate: telling the two apart is how a login form is used to
    /// enumerate which usernames exist.
    pub fn verify_login(
        &self,
        username: &str,
        password: &str,
    ) -> Result<Option<Account>, IdentityError> {
        Ok(self
            .login_hash(username)?
            .filter(|(_, hash)| pes_identity::password::verify(password, hash))
            .map(|(account, _)| account))
    }

    /// The account a web login names and the hash its password must match,
    /// for a caller that verifies with [`pes_identity::password::verify`]
    /// after releasing whatever lock guards this.
    ///
    /// `None` for no such username and for an account with no website
    /// password, which a login answers the same way. See
    /// [`Self::verify_login`].
    pub fn login_hash(&self, username: &str) -> Result<Option<(Account, String)>, IdentityError> {
        let row = self
            .conn
            .query_row(
                "SELECT id, display_name, external_id, status, ban_reason, relay, password_hash \
                 FROM accounts WHERE LOWER(username) = LOWER(?1)",
                params![username],
                |r| {
                    Ok((
                        account_from_row(r)?,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, String>(3)? == "deleted",
                    ))
                },
            )
            .optional()
            .map_err(to_err)?;
        // An account this game side created for itself has no password at
        // all; a web login attempt against it is a wrong username, not a
        // wrong password, and is refused the same way. So is a deleted one.
        // A player's own deactivation still reaches the password check: a
        // web login is how it is undone.
        Ok(row
            .filter(|(_, _, deleted)| !deleted)
            .and_then(|(account, hash, _)| Some((account, hash?))))
    }

    /// [`Self::login_hash`] by the account's email address, for a login that
    /// types the address in place of the username. A username cannot hold
    /// an `@`, so the two never name different accounts.
    pub fn login_hash_by_email(
        &self,
        email: &str,
    ) -> Result<Option<(Account, String)>, IdentityError> {
        let row = self
            .conn
            .query_row(
                "SELECT id, display_name, external_id, status, ban_reason, relay, password_hash \
                 FROM accounts WHERE LOWER(email) = LOWER(?1)",
                params![email],
                |r| {
                    Ok((
                        account_from_row(r)?,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, String>(3)? == "deleted",
                    ))
                },
            )
            .optional()
            .map_err(to_err)?;
        // A player's own deactivation still reaches the password check: a
        // web login is how it is undone.
        Ok(row
            .filter(|(_, _, deleted)| !deleted)
            .and_then(|(account, hash, _)| Some((account, hash?))))
    }

    /// The profile card the panel's settings page edits.
    pub fn account_profile(&self, account: UserId) -> Result<AccountProfile, IdentityError> {
        self.conn
            .query_row(
                "SELECT country, fav_team, bio FROM accounts WHERE id = ?1",
                params![account.get()],
                |r| {
                    Ok(AccountProfile {
                        country: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        favourite_team: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        bio: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    })
                },
            )
            .optional()
            .map_err(to_err)
            .map(Option::unwrap_or_default)
    }

    /// Store the profile card; an empty field clears it.
    pub fn set_account_profile(
        &mut self,
        account: UserId,
        profile: &AccountProfile,
    ) -> Result<(), IdentityError> {
        let none_if_empty = |s: &str| (!s.is_empty()).then(|| s.to_string());
        self.conn
            .execute(
                "UPDATE accounts SET country = ?2, fav_team = ?3, bio = ?4 WHERE id = ?1",
                params![
                    account.get(),
                    none_if_empty(&profile.country),
                    none_if_empty(&profile.favourite_team),
                    none_if_empty(&profile.bio)
                ],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// Store a new invite code, valid until `expires` (Unix seconds).
    pub fn create_invite(
        &mut self,
        code: &str,
        now: i64,
        expires: i64,
        created_by: UserId,
    ) -> Result<(), IdentityError> {
        self.conn
            .execute(
                "INSERT INTO invites (code, created, expires, created_by) VALUES (?1, ?2, ?3, ?4)",
                params![code, now, expires, created_by.get()],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// Spend an invite: true only for a code that exists, is unused and has
    /// not expired, and in the same statement that marks it used, so two
    /// registrations racing on one code cannot both win.
    pub fn consume_invite(&mut self, code: &str, now: i64) -> Result<bool, IdentityError> {
        let changed = self
            .conn
            .execute(
                "UPDATE invites SET used_at = ?2 WHERE code = ?1 AND used_at = 0 AND expires > ?2",
                params![code, now],
            )
            .map_err(to_err)?;
        Ok(changed == 1)
    }

    /// Give a spent invite back, for a registration that failed after it
    /// was spent.
    pub fn release_invite(&mut self, code: &str) -> Result<(), IdentityError> {
        self.conn
            .execute(
                "UPDATE invites SET used_at = 0, used_by = NULL WHERE code = ?1",
                params![code],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// Record which account a spent invite made.
    pub fn set_invite_user(&mut self, code: &str, account: UserId) -> Result<(), IdentityError> {
        self.conn
            .execute(
                "UPDATE invites SET used_by = ?2 WHERE code = ?1",
                params![code, account.get()],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// Every invite, newest first.
    pub fn invites(&self) -> Result<Vec<InviteRow>, IdentityError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT code, created, expires, used_at, used_by FROM invites ORDER BY created DESC, rowid DESC",
            )
            .map_err(to_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(InviteRow {
                    code: r.get(0)?,
                    created: r.get(1)?,
                    expires: r.get(2)?,
                    used_at: r.get(3)?,
                    used_by: r.get::<_, Option<u32>>(4)?.map(UserId),
                })
            })
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(rows)
    }

    /// Remove an invite, spent or not.
    pub fn delete_invite(&mut self, code: &str) -> Result<(), IdentityError> {
        self.conn
            .execute("DELETE FROM invites WHERE code = ?1", params![code])
            .map_err(to_err)?;
        Ok(())
    }

    /// Store a tester's problem report; returns its id.
    pub fn add_problem_report(
        &mut self,
        account: UserId,
        now: i64,
        report: &NewProblemReport,
    ) -> Result<i64, IdentityError> {
        self.conn
            .execute(
                "INSERT INTO problem_reports (account, created, title, error_code, player, \
                 other_player, happened, menu_path, description) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    account.get(),
                    now,
                    report.title,
                    report.error_code,
                    report.player,
                    report.other_player,
                    report.happened,
                    report.menu_path,
                    report.description
                ],
            )
            .map_err(to_err)?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Every problem report, newest first.
    pub fn problem_reports(&self) -> Result<Vec<ProblemReportRow>, IdentityError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, account, created, title, error_code, player, other_player, happened, \
                 menu_path, description, resolved_at, resolved_by \
                 FROM problem_reports ORDER BY created DESC, id DESC",
            )
            .map_err(to_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ProblemReportRow {
                    id: r.get(0)?,
                    account: UserId(r.get(1)?),
                    created: r.get(2)?,
                    report: NewProblemReport {
                        title: r.get(3)?,
                        error_code: r.get(4)?,
                        player: r.get(5)?,
                        other_player: r.get(6)?,
                        happened: r.get(7)?,
                        menu_path: r.get(8)?,
                        description: r.get(9)?,
                    },
                    resolved_at: r.get(10)?,
                    resolved_by: r.get::<_, Option<u32>>(11)?.map(UserId),
                })
            })
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(rows)
    }

    /// Mark a report resolved; true when an open report of that id existed.
    pub fn resolve_problem_report(
        &mut self,
        id: i64,
        now: i64,
        by: UserId,
    ) -> Result<bool, IdentityError> {
        let changed = self
            .conn
            .execute(
                "UPDATE problem_reports SET resolved_at = ?2, resolved_by = ?3 \
                 WHERE id = ?1 AND resolved_at = 0",
                params![id, now, by.get()],
            )
            .map_err(to_err)?;
        Ok(changed == 1)
    }

    /// Set or change an account's web panel password.
    pub fn set_password(&mut self, account: UserId, password: &str) -> Result<(), IdentityError> {
        self.set_password_hash(account, &pes_identity::password::hash(password))
    }

    /// [`Self::set_password`] with the hash already computed. See
    /// [`Self::register_hashed`].
    pub fn set_password_hash(&mut self, account: UserId, hash: &str) -> Result<(), IdentityError> {
        self.conn
            .execute(
                "UPDATE accounts SET password_hash = ?2 WHERE id = ?1",
                params![account.get(), hash],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// Give an account a username, without touching its password.
    ///
    /// For an account a game's own login provisioned, which has neither until
    /// its player visits the panel and claims one.
    pub fn set_username(&mut self, account: UserId, username: &str) -> Result<(), IdentityError> {
        self.conn
            .execute(
                "UPDATE accounts SET username = ?2 WHERE id = ?1",
                params![account.get(), username],
            )
            .map_err(|e| match e {
                rusqlite::Error::SqliteFailure(_, Some(ref msg)) if msg.contains("UNIQUE") => {
                    IdentityError::Unavailable(format!("username {username:?} is already taken"))
                }
                e => to_err(e),
            })?;
        Ok(())
    }

    /// Set or change an account's email, unverified until
    /// [`Self::mark_email_verified`] says otherwise. Changing it re-locks
    /// verification, since nothing has proven receipt at the new address.
    pub fn set_email(&mut self, account: UserId, email: &str) -> Result<(), IdentityError> {
        self.conn
            .execute(
                "UPDATE accounts SET email = ?2, email_verified = 0 WHERE id = ?1",
                params![account.get(), email],
            )
            .map_err(|e| match e {
                rusqlite::Error::SqliteFailure(_, Some(ref msg)) if msg.contains("UNIQUE") => {
                    IdentityError::Unavailable(format!("{email:?} is already in use"))
                }
                e => to_err(e),
            })?;
        Ok(())
    }

    /// `(email, verified)`, or `None` if this account has no email set.
    pub fn email_of(&self, account: UserId) -> Result<Option<(String, bool)>, IdentityError> {
        self.conn
            .query_row(
                "SELECT email, email_verified FROM accounts WHERE id = ?1",
                params![account.get()],
                |r| {
                    let email: Option<String> = r.get(0)?;
                    let verified: bool = r.get::<_, i64>(1)? != 0;
                    Ok(email.map(|e| (e, verified)))
                },
            )
            .optional()
            .map_err(to_err)
            .map(Option::flatten)
    }

    /// Record that a verification link for this account's current email was
    /// followed. A later [`Self::set_email`] unsets this again.
    pub fn mark_email_verified(&mut self, account: UserId) -> Result<(), IdentityError> {
        self.conn
            .execute(
                "UPDATE accounts SET email_verified = 1 WHERE id = ?1",
                params![account.get()],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// Whether this account asked for server announcements by email.
    pub fn announce_opt_in(&self, account: UserId) -> Result<bool, IdentityError> {
        self.conn
            .query_row(
                "SELECT announce_opt_in FROM accounts WHERE id = ?1",
                params![account.get()],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .map_err(to_err)
            .map(|v| v.unwrap_or(0) != 0)
    }

    pub fn set_announce_opt_in(&mut self, account: UserId, on: bool) -> Result<(), IdentityError> {
        self.conn
            .execute(
                "UPDATE accounts SET announce_opt_in = ?2 WHERE id = ?1",
                params![account.get(), on as i64],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// `(account, email)` for every active account with a verified address
    /// that opted in to announcements: the recipients of an admin's mass
    /// mail.
    pub fn announcement_recipients(&self) -> Result<Vec<(UserId, String)>, IdentityError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, email FROM accounts WHERE announce_opt_in = 1 \
                 AND email_verified = 1 AND email IS NOT NULL AND status = 'active' \
                 ORDER BY id",
            )
            .map_err(to_err)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(to_err)?;
        rows.map(|row| {
            row.map(|(id, email)| (UserId(id as u32), email))
                .map_err(to_err)
        })
        .collect()
    }

    /// A mail relay permanently refused this address: it no longer counts
    /// as verified, so nothing further is sent to it until the player
    /// confirms it again.
    pub fn mark_email_bounced(&mut self, account: UserId) -> Result<(), IdentityError> {
        self.conn
            .execute(
                "UPDATE accounts SET email_verified = 0 WHERE id = ?1",
                params![account.get()],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// The account holding `email`, case-insensitively, for a password-reset
    /// request naming an address rather than a username. `None` for an
    /// address nobody has set, which a reset request answers identically to
    /// a request that sends the email - see `pes_server::web`'s handler,
    /// which must not let this distinguish "not found" from "sent" in its
    /// response.
    pub fn find_by_email(&self, email: &str) -> Result<Option<Account>, IdentityError> {
        self.conn
            .query_row(
                "SELECT id, display_name, external_id, status, ban_reason, relay \
                 FROM accounts WHERE LOWER(email) = LOWER(?1)",
                params![email],
                account_from_row,
            )
            .optional()
            .map_err(to_err)
    }

    /// Grant or revoke the admin panel.
    pub fn set_admin(&mut self, account: UserId, admin: bool) -> Result<(), IdentityError> {
        self.conn
            .execute(
                "UPDATE accounts SET admin = ?2 WHERE id = ?1",
                params![account.get(), admin as i64],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// Delete an account, keeping it to be restored (`deleted` false). A
    /// deleted account's logins are refused everywhere. Restoring only
    /// touches a deleted account, so it lifts no ban.
    pub fn set_deleted(&mut self, account: UserId, deleted: bool) -> Result<(), IdentityError> {
        let sql = if deleted {
            "UPDATE accounts SET status = 'deleted' WHERE id = ?1"
        } else {
            "UPDATE accounts SET status = 'active' WHERE id = ?1 AND status = 'deleted'"
        };
        self.conn
            .execute(sql, params![account.get()])
            .map_err(to_err)?;
        Ok(())
    }

    /// A player turning their own account off (`deactivated`) or back on.
    /// Only moves an account between `active` and `deactivated`, so it lifts
    /// no ban and undoes no operator's delete.
    pub fn set_deactivated(&mut self, account: UserId, off: bool) -> Result<(), IdentityError> {
        let sql = if off {
            "UPDATE accounts SET status = 'deactivated' WHERE id = ?1 AND status = 'active'"
        } else {
            "UPDATE accounts SET status = 'active' WHERE id = ?1 AND status = 'deactivated'"
        };
        self.conn
            .execute(sql, params![account.get()])
            .map_err(to_err)?;
        Ok(())
    }

    /// Hold a new account for approval (`pending`), or let it in (`active`).
    /// Only moves an account between those two.
    pub fn set_pending(&mut self, account: UserId, pending: bool) -> Result<(), IdentityError> {
        let sql = if pending {
            "UPDATE accounts SET status = 'pending' WHERE id = ?1 AND status = 'active'"
        } else {
            "UPDATE accounts SET status = 'active' WHERE id = ?1 AND status = 'pending'"
        };
        self.conn
            .execute(sql, params![account.get()])
            .map_err(to_err)?;
        Ok(())
    }

    /// Every account holding the admin panel and not banned.
    pub fn admin_accounts(&self) -> Result<Vec<UserId>, IdentityError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM accounts WHERE admin != 0 AND status != 'banned' ORDER BY id")
            .map_err(to_err)?;
        let rows = stmt.query_map([], |r| r.get::<_, i64>(0)).map_err(to_err)?;
        rows.map(|r| r.map(|id| UserId(id as u32)).map_err(to_err))
            .collect()
    }

    /// Every account waiting for an admin's approval, `(id, name)`.
    pub fn pending_accounts(&self) -> Result<Vec<(UserId, String)>, IdentityError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, display_name FROM accounts WHERE status = 'pending' ORDER BY id")
            .map_err(to_err)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(to_err)?;
        rows.map(|r| {
            r.map(|(id, name)| (UserId(id as u32), name))
                .map_err(to_err)
        })
        .collect()
    }

    /// The verified addresses of every admin able to log in.
    pub fn admin_emails(&self) -> Result<Vec<String>, IdentityError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT email FROM accounts WHERE admin != 0 AND status = 'active' \
                 AND email_verified = 1 AND email IS NOT NULL ORDER BY id",
            )
            .map_err(to_err)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(to_err)?;
        rows.map(|r| r.map_err(to_err)).collect()
    }

    /// Whether an account holds the admin panel.
    pub fn is_admin(&self, account: UserId) -> Result<bool, IdentityError> {
        self.conn
            .query_row(
                "SELECT admin FROM accounts WHERE id = ?1",
                params![account.get()],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .map_err(to_err)
            .map(|v| v.unwrap_or(0) != 0)
    }

    /// One account, by id. For reloading a web session and for the admin panel.
    pub fn account(&self, account: UserId) -> Result<Option<Account>, IdentityError> {
        self.conn
            .query_row(
                "SELECT id, display_name, external_id, status, ban_reason, relay FROM accounts WHERE id = ?1",
                params![account.get()],
                account_from_row,
            )
            .optional()
            .map_err(to_err)
    }

    /// The account holding this username, if any. Case-insensitive, matching
    /// the unique index.
    pub fn account_by_username(&self, username: &str) -> Result<Option<Account>, IdentityError> {
        self.conn
            .query_row(
                "SELECT id, display_name, external_id, status, ban_reason, relay \
                 FROM accounts WHERE LOWER(username) = LOWER(?1)",
                params![username],
                account_from_row,
            )
            .optional()
            .map_err(to_err)
    }

    /// Every account, for the admin panel, newest first and optionally
    /// filtered by a case-insensitive substring of the username or display
    /// name.
    ///
    /// Paged rather than returned whole: an admin panel that loads every
    /// account on every request is the kind of query that is fine at ten
    /// accounts and a query nobody notices is slow until there are ten
    /// thousand.
    pub fn list_accounts(
        &self,
        search: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<AccountRow>, IdentityError> {
        let pattern = search.map(|s| format!("%{}%", s.replace(['%', '_'], "")));
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, display_name, username, status, ban_reason, admin, relay FROM accounts \
                 WHERE ?1 IS NULL OR LOWER(display_name) LIKE LOWER(?1) OR LOWER(username) LIKE LOWER(?1) \
                 ORDER BY id DESC LIMIT ?2 OFFSET ?3",
            )
            .map_err(to_err)?;
        let rows = stmt
            .query_map(params![pattern, limit, offset], account_row_from)
            .map_err(to_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(to_err)
    }

    /// How many accounts exist, ignoring a search filter. For the admin
    /// panel's pager.
    pub fn account_count(&self) -> Result<i64, IdentityError> {
        self.conn
            .query_row("SELECT COUNT(*) FROM accounts", [], |r| r.get(0))
            .map_err(to_err)
    }

    /// One account, in the admin panel's row shape. See
    /// [`Self::list_accounts`], which this is the by-id form of.
    pub fn account_row(&self, account: UserId) -> Result<Option<AccountRow>, IdentityError> {
        self.conn
            .query_row(
                "SELECT id, display_name, username, status, ban_reason, admin, relay \
                 FROM accounts WHERE id = ?1",
                params![account.get()],
                account_row_from,
            )
            .optional()
            .map_err(to_err)
    }
}

/// What a player types about themselves on the website. Every field may be
/// empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountProfile {
    /// ISO 3166 alpha-2, upper case.
    pub country: String,
    pub favourite_team: String,
    pub bio: String,
}

/// The fields a tester fills in on the "Report a problem" page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProblemReport {
    /// A `pes_proto::Title` identifier.
    pub title: String,
    pub error_code: String,
    pub player: String,
    pub other_player: String,
    /// As typed, UTC.
    pub happened: String,
    pub menu_path: String,
    pub description: String,
}

/// A stored problem report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemReportRow {
    pub id: i64,
    pub account: UserId,
    pub created: i64,
    pub report: NewProblemReport,
    /// Zero while open.
    pub resolved_at: i64,
    pub resolved_by: Option<UserId>,
}

/// One registration invite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteRow {
    pub code: String,
    pub created: i64,
    pub expires: i64,
    /// Zero while unused.
    pub used_at: i64,
    pub used_by: Option<UserId>,
}

/// Build an [`AccountRow`] from the seven columns [`SqliteIdentity::list_accounts`]
/// and [`SqliteIdentity::account_row`] both select, in that order.
fn account_row_from(r: &rusqlite::Row) -> rusqlite::Result<AccountRow> {
    Ok(AccountRow {
        id: UserId(r.get::<_, i64>(0)? as u32),
        display_name: r.get(1)?,
        username: r.get(2)?,
        status: r.get(3)?,
        ban_reason: r.get(4)?,
        admin: r.get::<_, i64>(5)? != 0,
        relay: r.get(6)?,
    })
}

/// The row shape [`SqliteIdentity::list_accounts`] answers with.
///
/// Deliberately not [`Account`]: the admin panel wants the raw `status` string
/// and the `admin` flag, neither of which that type carries, and it never needs
/// [`Account::relay`] parsed since the panel only ever displays or toggles it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
    pub id: UserId,
    pub display_name: String,
    pub username: Option<String>,
    pub status: String,
    /// Set only when `status` is `"banned"`.
    pub ban_reason: Option<String>,
    pub admin: bool,
    pub relay: String,
}

/// Build an [`Account`] from the five columns every lookup above selects, in
/// that order. Kept in one place because [`IdentityProvider::resolve`] and the
/// four lookups above it all need the same mapping and used to each spell it
/// out by hand.
fn account_from_row(r: &rusqlite::Row) -> rusqlite::Result<Account> {
    let id = r.get::<_, i64>(0)?;
    let display_name: String = r.get(1)?;
    let external_id: Option<String> = r.get(2)?;
    let status: String = r.get(3)?;
    let ban_reason: Option<String> = r.get(4)?;
    let relay: String = r.get(5)?;
    Ok(Account {
        id: UserId(id as u32),
        display_name: Name::new(display_name),
        external_id,
        status: match status.as_str() {
            "banned" => AccountStatus::Banned {
                reason: ban_reason.unwrap_or_else(|| "no reason recorded".into()),
            },
            "pending" => AccountStatus::Pending,
            // A player's own deactivation reads as deleted to every login
            // and board; `set_deactivated` and a web login undo it.
            "deleted" | "deactivated" => AccountStatus::Deleted,
            _ => AccountStatus::Active,
        },
        relay: RelayPolicy::parse(&relay).unwrap_or_default(),
    })
}

impl LoginBackend for SqliteIdentity {
    /// Whether `account` has a linked CD key that produces `credential`,
    /// read from the account's own key rows. Not the credential table: a key
    /// some other account also holds must not decide this account's answer.
    fn account_has_credential(
        &mut self,
        account: UserId,
        credential: &Credential,
    ) -> Result<bool, IdentityError> {
        Ok(self.cd_keys(account)?.iter().any(|(game, key)| {
            let derived = match game.as_str() {
                "pes2008" => pes_identity::pes2008_key_credential(key),
                "pes2009" => pes_identity::pes2009_key_credential(key),
                _ => None,
            };
            derived.is_some_and(|c| c.ct_eq(credential))
        }))
    }

    /// Resolve a game credential, provisioning a fresh account for it in
    /// [`AuthMode::Open`] and refusing it outright in [`AuthMode::Registered`].
    ///
    /// A banned account is refused in both modes: `resolve` already reports it
    /// as [`Resolution::Refused`] rather than [`Resolution::Unknown`], and this
    /// only adds a case on top of that, never a way around it.
    fn login(
        &mut self,
        credential: &Credential,
        mode: AuthMode,
        default_name: &str,
    ) -> Result<Resolution, IdentityError> {
        match self.resolve(credential)? {
            // A non-Steam id exists only because the panel issued it; a login
            // naming one that was not issued creates nothing.
            Resolution::Unknown
                if mode == AuthMode::Open && !matches!(credential, Credential::NonSteam(_)) =>
            {
                let id = self.create_account(default_name, None)?;
                self.add_credential(id, credential)?;
                Ok(Resolution::Ok(Account {
                    id,
                    display_name: Name::new(default_name),
                    external_id: None,
                    status: AccountStatus::Active,
                    relay: RelayPolicy::default(),
                }))
            }
            other => Ok(other),
        }
    }

    fn linked_steam_secret(&mut self, steam_id: &str) -> Result<Option<String>, IdentityError> {
        self.conn
            .query_row(
                "SELECT s.secret FROM game_files_secrets s \
                 JOIN credentials c ON c.account = s.account \
                 WHERE c.scheme = 'serial' AND c.value = ?1",
                params![steam_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)
    }

    fn bound_keys(
        &mut self,
        steam_id: &str,
    ) -> Result<Vec<pes_identity::signed::BoundKey>, IdentityError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, public_key FROM launcher_keys WHERE steam_id = ?1 AND revoked = 0")
            .map_err(to_err)?;
        let rows = stmt
            .query_map(params![steam_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(to_err)?;
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>().map_err(to_err)?;
        Ok(rows
            .into_iter()
            .filter_map(|(id, text)| {
                pes_identity::signed::parse_public_key(&text)
                    .map(|public| pes_identity::signed::BoundKey { id, public })
            })
            .collect())
    }

    fn note_key_used(&mut self, key_id: i64, now: u64) -> Result<(), IdentityError> {
        self.conn
            .execute(
                "UPDATE launcher_keys SET last_used = ?2 WHERE id = ?1",
                params![key_id, now as i64],
            )
            .map_err(to_err)?;
        Ok(())
    }

    fn bind_first_key(
        &mut self,
        steam_id: &str,
        public_key: &str,
        now: u64,
    ) -> Result<Option<i64>, IdentityError> {
        let account: Option<u32> = self
            .conn
            .query_row(
                "SELECT account FROM credentials WHERE scheme = 'serial' AND value = ?1",
                params![steam_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)?;
        let Some(account) = account.map(UserId) else {
            return Ok(None);
        };
        let id_has_key: bool = self
            .conn
            .query_row(
                "SELECT 1 FROM launcher_keys WHERE steam_id = ?1 AND revoked = 0",
                params![steam_id],
                |_| Ok(()),
            )
            .optional()
            .map_err(to_err)?
            .is_some();
        if id_has_key || self.active_launcher_keys(account)? > 0 {
            return Ok(None);
        }
        match self.bind_launcher_key(account, steam_id, public_key, "first login", now as i64)? {
            BindOutcome::Bound => self
                .conn
                .query_row(
                    "SELECT id FROM launcher_keys WHERE steam_id = ?1 AND public_key = ?2",
                    params![steam_id, public_key],
                    |r| r.get(0),
                )
                .optional()
                .map_err(to_err),
            _ => Ok(None),
        }
    }

    fn nonsteam_secret(&mut self, id: &str) -> Result<Option<String>, IdentityError> {
        self.conn
            .query_row(
                "SELECT secret FROM nonsteam_ids WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)
    }

    /// PES 2013's Konami ID is the account's own username; its password is
    /// the account's own **game password**, not its website password - so a
    /// game credential leaking never exposes the password that guards the
    /// account panel. Checked by [`SqliteIdentity::pes2013_password_step`].
    ///
    /// A `konami-id` credential row from before this existed - set through
    /// the web panel's old "Set Konami ID" form, or auto-provisioned by the
    /// old opaque-credential `login` path - is tried first and keeps
    /// resolving exactly as it always did, so nobody who already has one is
    /// logged out by this change.
    ///
    /// An unknown username in [`AuthMode::Open`] auto-registers an account:
    /// **CHOSEN**, the simplest coherent option, `username` becomes both the
    /// display name and the Konami ID, and the typed password becomes the
    /// account's game password rather than its website password, which stays
    /// unset. Such an account reaches the web panel only through an admin's
    /// own password reset (`SqliteIdentity::set_password`), which is
    /// documented in `docs/setup.md` rather than given its own login flow,
    /// since nothing else in this project needs one either.
    ///
    /// A username that exists but whose password does not match is refused
    /// outright, in both auth modes: falling through to provisioning would
    /// let a wrong-password attempt silently create a second, unrelated
    /// account under the name it just failed to log into.
    fn login_konami_id(
        &mut self,
        game_id: &str,
        password: &str,
        mode: AuthMode,
    ) -> Result<Resolution, IdentityError> {
        match self.konami_id_begin(game_id, password, mode)? {
            KonamiIdStep::Done(resolution) => Ok(resolution),
            KonamiIdStep::VerifyHash { account, hash } => {
                if !pes_identity::password::verify(password, &hash) {
                    return Ok(Resolution::Unknown);
                }
                self.konami_id_hash_matched(&account, password)?;
                Ok(Resolution::Ok(account))
            }
            KonamiIdStep::Register => self.konami_id_register(game_id, password),
        }
    }

    /// PES 2009's Konami ID: the username, and the hex MD5 of the game
    /// password (the client hashes it before posting; READ, see
    /// `pes_identity::md5_hex`). Checked against the stored game password, in
    /// the clear, so the website password is never involved: an account with
    /// no game password yet cannot log in this way, because an MD5 cannot be
    /// checked against the website password's argon2 hash.
    ///
    /// An unknown username in [`AuthMode::Open`] registers an account the way
    /// PES 2013's does, with the posted digest as its game password
    /// (**CHOSEN**): the same digest arrives on every later login and matches
    /// it verbatim, and the plain password is never known to the server.
    fn login_konami_id_md5(
        &mut self,
        game_id: &str,
        md5_hex: &str,
        mode: AuthMode,
    ) -> Result<Resolution, IdentityError> {
        match self.account_by_username(game_id)? {
            Some(account) if !account.is_usable() => Ok(Resolution::Refused(account)),
            Some(account) => Ok(match self.game_password(account.id)? {
                Some(stored) if pes_identity::verify_game_password_md5(md5_hex, &stored) => {
                    Resolution::Ok(account)
                }
                _ => Resolution::Unknown,
            }),
            None if mode == AuthMode::Open => {
                self.konami_id_register(game_id, &md5_hex.to_ascii_lowercase())
            }
            None => Ok(Resolution::Unknown),
        }
    }

    fn konami_id_begin(
        &mut self,
        game_id: &str,
        password: &str,
        mode: AuthMode,
    ) -> Result<KonamiIdStep, IdentityError> {
        let legacy = Credential::KonamiId {
            game_id: game_id.to_string(),
            secret: password.as_bytes().to_vec(),
        };
        match self.resolve(&legacy)? {
            Resolution::Unknown => {}
            resolved => return Ok(KonamiIdStep::Done(resolved)),
        }

        match self.account_by_username(game_id)? {
            Some(account) => {
                if !account.is_usable() {
                    return Ok(KonamiIdStep::Done(Resolution::Refused(account)));
                }
                self.pes2013_password_step(account, password)
            }
            None if mode == AuthMode::Open => Ok(KonamiIdStep::Register),
            None => Ok(KonamiIdStep::Done(Resolution::Unknown)),
        }
    }

    /// Captures the password that matched the website hash as the game
    /// password. See [`SqliteIdentity::pes2013_password_step`].
    fn konami_id_hash_matched(
        &mut self,
        account: &Account,
        password: &str,
    ) -> Result<(), IdentityError> {
        // Only while the account still has none: another login may have set
        // one between the lookup and this.
        self.conn
            .execute(
                "UPDATE accounts SET game_password = ?2 WHERE id = ?1 AND game_password IS NULL",
                params![account.id.get(), password],
            )
            .map_err(to_err)?;
        Ok(())
    }

    fn link_user(
        &mut self,
        scheme: &str,
        user: i64,
        account: UserId,
    ) -> Result<UserLink, IdentityError> {
        self.record_user_link(scheme, user, account)
    }

    fn konami_id_register(
        &mut self,
        game_id: &str,
        password: &str,
    ) -> Result<Resolution, IdentityError> {
        let id = self.register_pes2013(game_id, password)?;
        Ok(Resolution::Ok(Account {
            id,
            display_name: Name::new(game_id),
            external_id: None,
            status: AccountStatus::Active,
            relay: RelayPolicy::default(),
        }))
    }
}

impl SqliteIdentity {
    /// Store that `account` logged in as World user `user` under `scheme`.
    /// Idempotent; a user id already stored for another account (under any
    /// scheme) is left with that account and reported.
    pub fn record_user_link(
        &mut self,
        scheme: &str,
        user: i64,
        account: UserId,
    ) -> Result<UserLink, IdentityError> {
        let owner: Option<i64> = self
            .conn
            .query_row(
                "SELECT account FROM user_links WHERE user = ?1 ORDER BY (scheme = ?2) DESC LIMIT 1",
                params![user, scheme],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)?;
        match owner {
            Some(o) if o == i64::from(account.get()) => {
                self.conn
                    .execute(
                        "INSERT OR IGNORE INTO user_links (scheme, user, account) VALUES (?1, ?2, ?3)",
                        params![scheme, user, account.get()],
                    )
                    .map_err(to_err)?;
                Ok(UserLink::Already)
            }
            Some(o) => Ok(UserLink::Conflict {
                owner: UserId(o as u32),
            }),
            None => {
                self.conn
                    .execute(
                        "INSERT INTO user_links (scheme, user, account) VALUES (?1, ?2, ?3)",
                        params![scheme, user, account.get()],
                    )
                    .map_err(to_err)?;
                Ok(UserLink::Recorded)
            }
        }
    }

    /// The (scheme, user id) pairs recorded for `account`.
    pub fn linked_users(&self, account: UserId) -> Result<Vec<(String, i64)>, IdentityError> {
        let mut stmt = self
            .conn
            .prepare("SELECT scheme, user FROM user_links WHERE account = ?1 ORDER BY scheme, user")
            .map_err(to_err)?;
        let rows = stmt
            .query_map(params![account.get()], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(to_err)?;
        rows.collect::<Result<_, _>>().map_err(to_err)
    }

    /// Whether `user` is recorded for an account other than `account`.
    pub fn user_linked_elsewhere(&self, user: i64, account: UserId) -> Result<bool, IdentityError> {
        self.conn
            .query_row(
                "SELECT 1 FROM user_links WHERE user = ?1 AND account != ?2 LIMIT 1",
                params![user, account.get()],
                |_| Ok(()),
            )
            .optional()
            .map(|r| r.is_some())
            .map_err(to_err)
    }

    /// Register an account through PES 2013's own login. See
    /// [`LoginBackend::login_konami_id`]'s doc for why this differs from
    /// [`Self::register`]: `game_password` is stored as the game password,
    /// and the account's website `password_hash` is left unset.
    fn register_pes2013(
        &mut self,
        username: &str,
        game_password: &str,
    ) -> Result<UserId, IdentityError> {
        self.conn
            .execute(
                "INSERT INTO accounts (display_name, username, game_password) VALUES (?1, ?1, ?2)",
                params![username, game_password],
            )
            .map_err(|e| match e {
                rusqlite::Error::SqliteFailure(_, Some(ref msg)) if msg.contains("UNIQUE") => {
                    IdentityError::Unavailable(format!("username {username:?} is already taken"))
                }
                e => to_err(e),
            })?;
        Ok(UserId(self.conn.last_insert_rowid() as u32))
    }

    /// Check a PES 2013 login's password against the account's game
    /// password.
    ///
    /// An account with none set yet - linked to PES 2013 before this scheme
    /// existed, back when this login checked the website password - falls
    /// back to that once: a password that verifies against the website hash
    /// is captured as the account's own game password on the spot
    /// ([`LoginBackend::konami_id_hash_matched`]), so its player is asked to
    /// do nothing and every later login checks the game password like any
    /// other account's. That verification is argon2, and is handed back to
    /// the caller as [`KonamiIdStep::VerifyHash`] to run outside the lock.
    fn pes2013_password_step(
        &mut self,
        account: Account,
        password: &str,
    ) -> Result<KonamiIdStep, IdentityError> {
        if let Some(stored) = self.game_password(account.id)? {
            // PES 2011 posts the lower-case hex MD5 of what was typed
            // (OBSERVED 2026-10-14: a 32-character `passwd`, and a login
            // with the game password set to MD5("PASS1234") passed with
            // PASS1234 typed), so a 32-hex post is also checked as one.
            let md5 = password.len() == 32 && password.bytes().all(|b| b.is_ascii_hexdigit());
            let matched = pes_identity::verify_game_password(password, &stored)
                || (md5 && pes_identity::verify_game_password_md5(password, &stored));
            let verdict = if matched {
                Resolution::Ok(account)
            } else {
                Resolution::Unknown
            };
            return Ok(KonamiIdStep::Done(verdict));
        }
        let hash: Option<String> = self
            .conn
            .query_row(
                "SELECT password_hash FROM accounts WHERE id = ?1",
                params![account.id.get()],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)?
            .flatten();
        Ok(match hash {
            Some(hash) => KonamiIdStep::VerifyHash { account, hash },
            None => KonamiIdStep::Done(Resolution::Unknown),
        })
    }
}

/// Most active launcher keys one account may hold. CHOSEN.
pub const MAX_LAUNCHER_KEYS: usize = 5;

/// One key in an account's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LauncherKeyRow {
    pub id: i64,
    pub steam_id: String,
    pub public_key: String,
    pub client: String,
    pub created: i64,
    /// Unix seconds; 0 when it has not signed a login yet.
    pub last_used: i64,
    pub revoked: bool,
}

/// What binding a key came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindOutcome {
    Bound,
    /// This exact key was already bound to this id and not revoked.
    AlreadyBound,
    /// The account already holds [`MAX_LAUNCHER_KEYS`] active keys.
    TooManyKeys,
}

/// A registration the client started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingRegistration {
    pub device_code: String,
    pub user_code: String,
    pub steam_id: String,
    pub public_key: String,
    pub title: String,
    pub client: String,
    pub created: i64,
    pub expires: i64,
    /// `pending`, `bound` or `denied`.
    pub status: String,
    pub account: Option<UserId>,
}

impl SqliteIdentity {
    /// Bind `public_key` to `steam_id` for `account`. The caller has already
    /// proved the account owns the id. A revoked row for the same key is
    /// made active again.
    pub fn bind_launcher_key(
        &mut self,
        account: UserId,
        steam_id: &str,
        public_key: &str,
        client: &str,
        now: i64,
    ) -> Result<BindOutcome, IdentityError> {
        let existing: Option<(i64, i64, i64)> = self
            .conn
            .query_row(
                "SELECT id, account, revoked FROM launcher_keys \
                 WHERE steam_id = ?1 AND public_key = ?2",
                params![steam_id, public_key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(to_err)?;
        if matches!(existing, Some((_, owner, 0)) if owner == i64::from(account.get())) {
            return Ok(BindOutcome::AlreadyBound);
        }
        if self.active_launcher_keys(account)? >= MAX_LAUNCHER_KEYS {
            return Ok(BindOutcome::TooManyKeys);
        }
        self.conn
            .execute(
                "INSERT INTO launcher_keys (account, steam_id, public_key, client, created) \
                 VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT(steam_id, public_key) DO UPDATE SET \
                 account = excluded.account, client = excluded.client, \
                 created = excluded.created, last_used = 0, revoked = 0",
                params![account.get(), steam_id, public_key, client, now],
            )
            .map_err(to_err)?;
        Ok(BindOutcome::Bound)
    }

    /// How many non-revoked keys the account holds.
    pub fn active_launcher_keys(&self, account: UserId) -> Result<usize, IdentityError> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM launcher_keys WHERE account = ?1 AND revoked = 0",
                params![account.get()],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n as usize)
            .map_err(to_err)
    }

    /// Whether `public_key` is bound, and not revoked, to `steam_id`.
    pub fn launcher_key_active(
        &self,
        steam_id: &str,
        public_key: &str,
    ) -> Result<bool, IdentityError> {
        self.conn
            .query_row(
                "SELECT 1 FROM launcher_keys \
                 WHERE steam_id = ?1 AND public_key = ?2 AND revoked = 0",
                params![steam_id, public_key],
                |_| Ok(()),
            )
            .optional()
            .map(|r| r.is_some())
            .map_err(to_err)
    }

    /// The account's keys, newest first, revoked ones included.
    pub fn launcher_keys(&self, account: UserId) -> Result<Vec<LauncherKeyRow>, IdentityError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, steam_id, public_key, client, created, last_used, revoked \
                 FROM launcher_keys WHERE account = ?1 ORDER BY created DESC, id DESC",
            )
            .map_err(to_err)?;
        let rows = stmt
            .query_map(params![account.get()], |r| {
                Ok(LauncherKeyRow {
                    id: r.get(0)?,
                    steam_id: r.get(1)?,
                    public_key: r.get(2)?,
                    client: r.get(3)?,
                    created: r.get(4)?,
                    last_used: r.get(5)?,
                    revoked: r.get::<_, i64>(6)? != 0,
                })
            })
            .map_err(to_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(to_err)
    }

    /// Revoke one of the account's keys. False when it is not theirs or is
    /// already revoked.
    pub fn revoke_launcher_key(
        &mut self,
        account: UserId,
        key_id: i64,
    ) -> Result<bool, IdentityError> {
        self.conn
            .execute(
                "UPDATE launcher_keys SET revoked = 1 \
                 WHERE id = ?1 AND account = ?2 AND revoked = 0",
                params![key_id, account.get()],
            )
            .map(|n| n > 0)
            .map_err(to_err)
    }

    /// Revoke every key the account holds. Returns how many were active.
    pub fn revoke_all_launcher_keys(&mut self, account: UserId) -> Result<usize, IdentityError> {
        self.conn
            .execute(
                "UPDATE launcher_keys SET revoked = 1 WHERE account = ?1 AND revoked = 0",
                params![account.get()],
            )
            .map_err(to_err)
    }

    /// Whether `steam_id` is linked to an account (a `serial` credential).
    pub fn steam_id_linked(&self, steam_id: &str) -> Result<bool, IdentityError> {
        self.conn
            .query_row(
                "SELECT 1 FROM credentials WHERE scheme = 'serial' AND value = ?1",
                params![steam_id],
                |_| Ok(()),
            )
            .optional()
            .map(|r| r.is_some())
            .map_err(to_err)
    }

    /// Record a started registration. The caller made both codes.
    pub fn create_pending_registration(
        &mut self,
        pending: &PendingRegistration,
    ) -> Result<(), IdentityError> {
        // Expired rows are dropped here so the table cannot grow without bound.
        self.conn
            .execute(
                "DELETE FROM pending_registrations WHERE expires < ?1",
                params![pending.created - 3600],
            )
            .map_err(to_err)?;
        self.conn
            .execute(
                "INSERT INTO pending_registrations \
                 (device_code, user_code, steam_id, public_key, title, client, created, expires, status) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending')",
                params![
                    pending.device_code,
                    pending.user_code,
                    pending.steam_id,
                    pending.public_key,
                    pending.title,
                    pending.client,
                    pending.created,
                    pending.expires
                ],
            )
            .map_err(to_err)?;
        Ok(())
    }

    fn pending_where(
        &self,
        column: &str,
        value: &str,
    ) -> Result<Option<PendingRegistration>, IdentityError> {
        self.conn
            .query_row(
                &format!(
                    "SELECT device_code, user_code, steam_id, public_key, title, client, \
                     created, expires, status, account FROM pending_registrations \
                     WHERE {column} = ?1"
                ),
                params![value],
                |r| {
                    Ok(PendingRegistration {
                        device_code: r.get(0)?,
                        user_code: r.get(1)?,
                        steam_id: r.get(2)?,
                        public_key: r.get(3)?,
                        title: r.get(4)?,
                        client: r.get(5)?,
                        created: r.get(6)?,
                        expires: r.get(7)?,
                        status: r.get(8)?,
                        account: r.get::<_, Option<u32>>(9)?.map(UserId),
                    })
                },
            )
            .optional()
            .map_err(to_err)
    }

    pub fn pending_by_device_code(
        &self,
        device_code: &str,
    ) -> Result<Option<PendingRegistration>, IdentityError> {
        self.pending_where("device_code", device_code)
    }

    pub fn pending_by_user_code(
        &self,
        user_code: &str,
    ) -> Result<Option<PendingRegistration>, IdentityError> {
        self.pending_where("user_code", user_code)
    }

    /// Settle a pending registration as `bound` or `denied`. Only a row still
    /// `pending` changes; returns whether one did.
    pub fn settle_pending_registration(
        &mut self,
        user_code: &str,
        status: &str,
        account: Option<UserId>,
    ) -> Result<bool, IdentityError> {
        self.conn
            .execute(
                "UPDATE pending_registrations SET status = ?2, account = ?3 \
                 WHERE user_code = ?1 AND status = 'pending'",
                params![user_code, status, account.map(|a| a.get())],
            )
            .map(|n| n > 0)
            .map_err(to_err)
    }
}

impl IdentityProvider for SqliteIdentity {
    fn resolve(&mut self, credential: &Credential) -> Result<Resolution, IdentityError> {
        if matches!(credential, Credential::SteamTicket(_)) {
            // A raw ticket cannot be looked up. Wrapping this backend in a
            // validator turns it into a SteamID first.
            return Err(IdentityError::UnsupportedScheme("steam"));
        }
        let (scheme, value) = stored_form(credential);

        // An indexed lookup is not constant-time, unlike the in-memory comparison
        // elsewhere. That is accepted: the tokens carry enough entropy that the
        // timing signal is far below network jitter, and the alternative is
        // scanning every row on every login.
        let account = self
            .conn
            .query_row(
                "SELECT a.id, a.display_name, a.external_id, a.status, a.ban_reason, a.relay
                 FROM credentials c JOIN accounts a ON a.id = c.account
                 WHERE c.scheme = ?1 AND c.value = ?2",
                params![scheme, value],
                account_from_row,
            )
            .optional()
            .map_err(to_err)?;

        let Some(account) = account else {
            return Ok(Resolution::Unknown);
        };

        Ok(if account.is_usable() {
            Resolution::Ok(account)
        } else {
            Resolution::Refused(account)
        })
    }
}

#[cfg(test)]
mod pes2008_token_tests {
    use super::*;

    #[test]
    fn a_token_made_before_tokens_were_valid_codes_is_reissued_and_still_resolves() {
        let mut db = SqliteIdentity::in_memory().unwrap();
        let account = db.register("kira", "pw one").unwrap();
        let legacy = "XZCMLPM9TYXW34RRLLLW";
        assert!(!pes_identity::pes2008_code_accepted(legacy));
        db.conn
            .execute(
                "INSERT INTO pes2008_tokens (account, token) VALUES (?1, ?2)",
                params![account.get(), legacy],
            )
            .unwrap();
        let old = pes_identity::pes2008_key_credential(legacy).unwrap();
        db.add_credential(account, &old).unwrap();
        let fresh = db.ensure_pes2008_token(account, false).unwrap();
        assert_ne!(fresh, legacy);
        assert!(pes_identity::pes2008_code_accepted(&fresh));
        assert_eq!(db.ensure_pes2008_token(account, false).unwrap(), fresh);
        assert!(matches!(db.resolve(&old).unwrap(), Resolution::Ok(a) if a.id == account));
        let new = pes_identity::pes2008_key_credential(&fresh).unwrap();
        assert!(matches!(db.resolve(&new).unwrap(), Resolution::Ok(a) if a.id == account));
    }
}

#[cfg(test)]
mod pes6_issued_key_tests {
    use super::*;

    fn login_of(db: &SqliteIdentity, key: &str, account: UserId) -> Credential {
        let password = db.game_password(account).unwrap().unwrap();
        Credential::BearerToken(
            pes_identity::pes6_login_digest(key, &password)
                .unwrap()
                .to_vec(),
        )
    }

    #[test]
    fn an_issued_key_is_valid_unique_stable_and_resolves_to_its_account() {
        let mut db = SqliteIdentity::in_memory().unwrap();
        let a = db.register("kira", "pw one").unwrap();
        let b = db.register("lena", "pw two").unwrap();
        let ka = db.ensure_pes6_key(a, false).unwrap();
        let kb = db.ensure_pes6_key(b, false).unwrap();
        assert!(pes_identity::pes6_code_accepted(&ka));
        assert_ne!(ka, kb);
        assert_eq!(db.ensure_pes6_key(a, false).unwrap(), ka);
        let login = login_of(&db, &ka, a);
        assert!(matches!(db.resolve(&login).unwrap(), Resolution::Ok(x) if x.id == a));
        assert!(!matches!(db.resolve(&login).unwrap(), Resolution::Ok(x) if x.id == b));
    }

    #[test]
    fn a_reset_and_a_new_game_password_retire_the_old_login() {
        let mut db = SqliteIdentity::in_memory().unwrap();
        let a = db.register("kira", "pw one").unwrap();
        let first = db.ensure_pes6_key(a, false).unwrap();
        let first_login = login_of(&db, &first, a);
        let second = db.ensure_pes6_key(a, true).unwrap();
        assert_ne!(first, second);
        assert!(!matches!(
            db.resolve(&first_login).unwrap(),
            Resolution::Ok(_)
        ));
        let second_login = login_of(&db, &second, a);
        assert!(matches!(db.resolve(&second_login).unwrap(), Resolution::Ok(x) if x.id == a));
        db.regenerate_game_password(a).unwrap();
        assert!(!matches!(
            db.resolve(&second_login).unwrap(),
            Resolution::Ok(_)
        ));
        let third_login = login_of(&db, &second, a);
        assert!(matches!(db.resolve(&third_login).unwrap(), Resolution::Ok(x) if x.id == a));
    }
}
