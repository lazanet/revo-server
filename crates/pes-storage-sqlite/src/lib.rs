//! SQLite persistence.
//!
//! Chosen as the default backend because the deployment target is a single small
//! machine, where an embedded file database costs a few megabytes against the
//! several hundred a separate database server would want.
//!
//! Two properties matter more than speed here:
//!
//! - **Each batch and its checkpoint are written in one transaction.** A crash
//!   between storing data and recording progress would otherwise lose one or the
//!   other, and no amount of replay could tell which.
//! - **Applying a batch at or below the checkpoint is a no-op.** Recovery replays
//!   the write-ahead log from its start, so the backend is routinely re-offered
//!   work it already has.

pub mod announcements;
pub mod identity;
pub mod sightings;
pub use announcements::{AnnouncementLobby, AnnouncementNews, Announcements, SqliteAnnouncements};
pub use identity::{
    AccountProfile, AccountRow, BindOutcome, InviteRow, LauncherKeyRow, LinkOutcome,
    NewProblemReport, PendingRegistration, ProblemReportRow, SanctionKind, SanctionRow,
    SqliteIdentity, MAX_LAUNCHER_KEYS,
};
pub use sightings::{SightingRow, SqliteSightings};

use std::path::Path;

use pes_storage::storage::{Storage, StorageError};
use pes_world::command::Event;
use rusqlite::{params, Connection, OptionalExtension};

/// Schema. Applied on open; safe to re-run.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS checkpoint (
    id  INTEGER PRIMARY KEY CHECK (id = 1),
    seq INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS matches (
    match_id     INTEGER PRIMARY KEY,
    home_profile INTEGER NOT NULL,
    away_profile INTEGER NOT NULL,
    score_home   INTEGER NOT NULL,
    score_away   INTEGER NOT NULL,
    abandoned_by INTEGER
);

-- Which title a profile belongs to; ids are one counter across titles.
CREATE TABLE IF NOT EXISTS profile_titles (
    profile INTEGER PRIMARY KEY,
    title   TEXT    NOT NULL
);

-- The profile each account last selected (`Event::ProfileChosen`).
CREATE TABLE IF NOT EXISTS last_profiles (
    user    INTEGER PRIMARY KEY,
    profile INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS profile_stats (
    profile       INTEGER PRIMARY KEY,
    played        INTEGER NOT NULL DEFAULT 0,
    won           INTEGER NOT NULL DEFAULT 0,
    drawn         INTEGER NOT NULL DEFAULT 0,
    lost          INTEGER NOT NULL DEFAULT 0,
    goals_for     INTEGER NOT NULL DEFAULT 0,
    goals_against INTEGER NOT NULL DEFAULT 0,
    disconnects   INTEGER NOT NULL DEFAULT 0
);

-- The profiles an account owns.
--
-- A profile created on one connection has to exist on the next one: PES 2013
-- creates a player, disconnects, reconnects and then asks for that player by
-- id. Without this the login path can only invent a profile list, and the id
-- it invents does not match the one the client was handed.
CREATE TABLE IF NOT EXISTS profiles (
    profile INTEGER PRIMARY KEY,
    user    INTEGER NOT NULL,
    name    TEXT    NOT NULL,
    slot    INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_profiles_user ON profiles(user);

-- When each disconnect was charged, for the moderation job's weekly and
-- monthly counts.
CREATE TABLE IF NOT EXISTS disconnect_log (
    profile INTEGER NOT NULL,
    at      INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_disconnect_log_at ON disconnect_log(at);

-- Settings an operator changed at run time, kept for the next start: the
-- server's name, and each title's lobby list as JSON (`lobbies:<title>`).
CREATE TABLE IF NOT EXISTS server_settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- The roster hash each account's latest fixed-binary login carried, as hex.
CREATE TABLE IF NOT EXISTS account_rosters (
    account INTEGER PRIMARY KEY,
    roster  TEXT    NOT NULL
);

-- Every login: the account, the address it came from, the title and when.
CREATE TABLE IF NOT EXISTS login_log (
    account INTEGER NOT NULL,
    address TEXT    NOT NULL,
    title   TEXT    NOT NULL,
    at      INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_login_log_at ON login_log(at);

CREATE INDEX IF NOT EXISTS idx_matches_home ON matches(home_profile);
CREATE INDEX IF NOT EXISTS idx_matches_away ON matches(away_profile);

-- The social graph. Account-scoped, because `Event::FriendAdded` is: a
-- friendship is between two people, not between two of their player slots.
--
-- Friendship is symmetric and stored once, with the pair ordered so that
-- (a,b) and (b,a) are the same row and a repeated event cannot make two.
-- Blocking is not symmetric and is stored as sent.
CREATE TABLE IF NOT EXISTS friends (
    low  INTEGER NOT NULL,
    high INTEGER NOT NULL,
    PRIMARY KEY (low, high),
    CHECK (low < high)
);

CREATE TABLE IF NOT EXISTS blocks (
    blocker INTEGER NOT NULL,
    blocked INTEGER NOT NULL,
    PRIMARY KEY (blocker, blocked)
);

CREATE INDEX IF NOT EXISTS idx_blocks_blocked ON blocks(blocked);

-- Follows (PES 2021) and match rejects (PES 2013's CMD_SET_MATCHREJECTPID,
-- PES 2021's CMD_SET_COOP_REJECT). Account-scoped and directed, like blocks.
CREATE TABLE IF NOT EXISTS follows (
    follower INTEGER NOT NULL,
    followed INTEGER NOT NULL,
    locked   INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (follower, followed)
);

CREATE INDEX IF NOT EXISTS idx_follows_followed ON follows(followed);

-- `list` is `match` or `coop`; see `pes_world::model::RejectList`.
CREATE TABLE IF NOT EXISTS match_rejects (
    rejecter INTEGER NOT NULL,
    rejected INTEGER NOT NULL,
    list     TEXT    NOT NULL,
    PRIMARY KEY (rejecter, rejected, list)
);

-- What a profile shows others. One row per profile, replaced whole, because
-- the event carries the whole of it.
CREATE TABLE IF NOT EXISTS public_profiles (
    profile          INTEGER PRIMARY KEY,
    favourite_team   TEXT NOT NULL,
    favourite_player TEXT NOT NULL,
    intro            TEXT NOT NULL
);

-- Short mail. Each end deletes its own copy; the row goes when both have.
CREATE TABLE IF NOT EXISTS mail (
    mail_id      INTEGER PRIMARY KEY,
    from_profile INTEGER NOT NULL,
    to_profile   INTEGER NOT NULL,
    subject      TEXT NOT NULL,
    body         TEXT NOT NULL,
    sent_at      INTEGER NOT NULL,
    in_inbox     INTEGER NOT NULL DEFAULT 1,
    in_sent      INTEGER NOT NULL DEFAULT 1
);

CREATE INDEX IF NOT EXISTS idx_mail_to ON mail(to_profile);
CREATE INDEX IF NOT EXISTS idx_mail_from ON mail(from_profile);

-- Groups: PES 2013 calls them communities, the fixed-binary era calls them
-- groups, and the World models one thing. `disbanded` rather than a delete, so
-- a match row that names a group keeps something to point at.
CREATE TABLE IF NOT EXISTS groups (
    group_id  INTEGER PRIMARY KEY,
    name      TEXT NOT NULL,
    owner     INTEGER NOT NULL,
    disbanded INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS group_members (
    group_id INTEGER NOT NULL,
    user_id  INTEGER NOT NULL,
    role     INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (group_id, user_id)
);

CREATE INDEX IF NOT EXISTS idx_group_members_user ON group_members(user_id);

-- Records a client set about its own player and reads back later, one row per
-- profile and record name. `fields` is a JSON array of [name, value] pairs, in
-- the order they were saved: the server does not interpret them, and the read
-- side needs them back exactly.
CREATE TABLE IF NOT EXISTS profile_data (
    profile INTEGER NOT NULL,
    key     TEXT    NOT NULL,
    fields  TEXT    NOT NULL,
    PRIMARY KEY (profile, key)
);

-- Applications and standing invitations waiting for an answer. `kind` 0 is an
-- application (the user asked to join), 1 an invitation (the group, through
-- `invited_by`, asked the user). `at` is seconds since the Unix epoch, 0 when
-- the request carried no time.
CREATE TABLE IF NOT EXISTS group_requests (
    group_id   INTEGER NOT NULL,
    user_id    INTEGER NOT NULL,
    kind       INTEGER NOT NULL,
    invited_by INTEGER,
    at         INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (group_id, user_id, kind)
);

CREATE INDEX IF NOT EXISTS idx_group_requests_user ON group_requests(user_id);

-- Competitions being entered or played, one row each: the World's whole
-- record (`pes_world::competition::CompetitionRecord`, as JSON), replaced on
-- every change and deleted once the competition has a champion.
CREATE TABLE IF NOT EXISTS competitions (
    compe_id INTEGER PRIMARY KEY,
    record   TEXT    NOT NULL
);

-- Competitions that have ended, oldest first by `seq`: the record with its
-- bracket and champion, kept for the results and title-holder views. The
-- newest `FINISHED_KEPT` rows are kept (`Event::CompetitionSaved` with a
-- finished record trims the rest).
CREATE TABLE IF NOT EXISTS finished_competitions (
    seq      INTEGER PRIMARY KEY AUTOINCREMENT,
    compe_id INTEGER NOT NULL,
    record   TEXT    NOT NULL
);

-- Chat, for the moderation panel: `Event::ChatLogged`. `scope` is one of
-- 'lobby', 'room', 'group' or 'private'; `to_profile` is set only for the
-- last. Retention is enforced by the caller (`web::chat_log`), not by the
-- schema, so it can be a row cap or an age cutoff without a migration.
CREATE TABLE IF NOT EXISTS chat_log (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    at          INTEGER NOT NULL,
    title       TEXT    NOT NULL,
    scope       TEXT    NOT NULL,
    lobby_id    INTEGER NOT NULL,
    from_profile INTEGER NOT NULL,
    from_name   TEXT    NOT NULL,
    to_profile  INTEGER,
    text        TEXT    NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_chat_log_at ON chat_log(at);

-- Each closed fixed-binary season's places (`Event::SeasonClosed`): the
-- history the hall of fame is counted from.
CREATE TABLE IF NOT EXISTS season_history (
    season      INTEGER NOT NULL,
    pool        TEXT    NOT NULL,
    profile     INTEGER NOT NULL,
    name        TEXT    NOT NULL,
    position    INTEGER NOT NULL,
    points      INTEGER NOT NULL,
    games       INTEGER NOT NULL,
    won         INTEGER NOT NULL,
    lost        INTEGER NOT NULL,
    drawn       INTEGER NOT NULL,
    disconnects INTEGER NOT NULL,
    PRIMARY KEY (season, profile)
);

-- When each fixed-binary season closed (`Event::SeasonClosed`); a season
-- began when the one before it closed.
CREATE TABLE IF NOT EXISTS season_dates (
    season    INTEGER PRIMARY KEY,
    closed_at INTEGER NOT NULL
);

-- Cups an operator runs for the fixed-binary titles, one row per cup, the
-- whole cup as JSON (`pes_world::cup::Cup`). Rewritten on every change.
CREATE TABLE IF NOT EXISTS cups (
    cup_id INTEGER PRIMARY KEY,
    detail TEXT    NOT NULL
);

-- Runtime IP bans an admin added through the panel, merged at startup with
-- `[access] banned_ips` from the config file. `reason` is shown back on the
-- panel; `at` is when the ban was added.
CREATE TABLE IF NOT EXISTS banned_ips (
    address TEXT    PRIMARY KEY,
    reason  TEXT    NOT NULL DEFAULT '',
    at      INTEGER NOT NULL
);

-- An admin's mute of an account's chat, through `Command::AdminMuteAccount`.
-- One row per account: a later mute replaces the earlier one's `until`
-- rather than stacking, the same as the World's own in-memory map. Restored
-- at start-up (`World::restore_mutes`), which drops any row whose `until`
-- has already passed rather than reinstating an expired mute.
CREATE TABLE IF NOT EXISTS muted_accounts (
    account_id INTEGER PRIMARY KEY,
    until      INTEGER NOT NULL
);

-- Every admin action taken through the panel, for the audit view. `target` is
-- a free-form description (an account id, a room, an address) rather than a
-- typed reference, since the actions it covers name unrelated kinds of thing.
CREATE TABLE IF NOT EXISTS admin_audit_log (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    at      INTEGER NOT NULL,
    admin   TEXT    NOT NULL,
    action  TEXT    NOT NULL,
    target  TEXT    NOT NULL,
    detail  TEXT    NOT NULL DEFAULT ''
);

CREATE INDEX IF NOT EXISTS idx_admin_audit_log_at ON admin_audit_log(at);
";

/// Columns added after the first release.
///
/// `CREATE TABLE IF NOT EXISTS` does nothing to a table that already exists, so
/// a database created before a column was added would never gain it. Each is
/// applied unconditionally and its "duplicate column" error ignored, the same
/// idiom `crate::identity` uses: SQLite has no `ADD COLUMN IF NOT EXISTS`.
/// Fill `past_*` from the season history, once, when those columns are new.
const BACKFILL_PAST_SEASONS: &str = "
UPDATE profile_stats SET
  past_won = COALESCE((SELECT SUM(won) FROM season_history h WHERE h.profile = profile_stats.profile), 0),
  past_drawn = COALESCE((SELECT SUM(drawn) FROM season_history h WHERE h.profile = profile_stats.profile), 0),
  past_lost = COALESCE((SELECT SUM(lost) FROM season_history h WHERE h.profile = profile_stats.profile), 0),
  past_disconnects = COALESCE((SELECT SUM(disconnects) FROM season_history h WHERE h.profile = profile_stats.profile), 0);
";

const MIGRATIONS: &[&str] = &[
    "ALTER TABLE groups ADD COLUMN comment TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE groups ADD COLUMN recruiting INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE groups ADD COLUMN recruit_comment TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE groups ADD COLUMN matches INTEGER NOT NULL DEFAULT 0",
    // The whole of a finished match as the World keeps it
    // (`pes_world::records::MatchRecord`, as JSON): who won and why, goals by
    // period, teams, names and date. Null for a match stored before it was
    // carried, which lists nowhere.
    "ALTER TABLE matches ADD COLUMN detail TEXT",
    "ALTER TABLE profile_stats ADD COLUMN disconnect_wins INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE profile_stats ADD COLUMN disconnect_losses INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE profile_stats ADD COLUMN win_streak INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE profile_stats ADD COLUMN best_win_streak INTEGER NOT NULL DEFAULT 0",
    // A player's rating (zero before the first rated match) and Online
    // Division standing (division zero before the first counted match). See
    // `pes_world::standings`.
    "ALTER TABLE profile_stats ADD COLUMN rating INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE profile_stats ADD COLUMN division INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE profile_stats ADD COLUMN season INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE profile_stats ADD COLUMN season_played INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE profile_stats ADD COLUMN season_points INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE profile_stats ADD COLUMN division_change INTEGER NOT NULL DEFAULT 0",
    // Seconds played, summed over counted matches (`PlayerStats::play_seconds`).
    "ALTER TABLE profile_stats ADD COLUMN play_seconds INTEGER NOT NULL DEFAULT 0",
    // The co-op profile's numbers (`PlayerStats::coop_*`; `pes_world::records`,
    // "Co-op matches").
    "ALTER TABLE profile_stats ADD COLUMN coop_online INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE profile_stats ADD COLUMN coop_vscom INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE profile_stats ADD COLUMN coop_points INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE profile_stats ADD COLUMN coop_walkouts INTEGER NOT NULL DEFAULT 0",
    // Closed seasons' results (`PlayerStats::past`), for the lifetime rating.
    // Whether a `login_log` row is a login or the end of that session.
    "ALTER TABLE login_log ADD COLUMN kind TEXT NOT NULL DEFAULT 'login'",
    "ALTER TABLE profile_stats ADD COLUMN past_won INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE profile_stats ADD COLUMN past_drawn INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE profile_stats ADD COLUMN past_lost INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE profile_stats ADD COLUMN past_disconnects INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE profile_stats ADD COLUMN ladder INTEGER NOT NULL DEFAULT 0",
    // Whether the recipient opened the mail (`Event::MailRead`).
    "ALTER TABLE mail ADD COLUMN read INTEGER NOT NULL DEFAULT 0",
];

/// Roles written as 0 by builds that did not record them.
///
/// Zero is `GroupRole::None`, which the World never gives a member, so a zero
/// here can only be one of those rows. The owner was the leader and everyone
/// else joined as a plain member, which is what the World assigns on creation
/// and on joining. Idempotent: once no zero is left it changes nothing.
const REPAIR_ROLES: &str = "
UPDATE group_members SET role = 3
 WHERE role = 0
   AND user_id = (SELECT owner FROM groups WHERE groups.group_id = group_members.group_id);
UPDATE group_members SET role = 1 WHERE role = 0;
";

/// The role codes the World uses, as stored. See `pes_world::groups::GroupRole`.
const ROLE_MEMBER: i64 = pes_world::groups::GroupRole::Member.code() as i64;
const ROLE_LEADER: i64 = pes_world::groups::GroupRole::Leader.code() as i64;

/// `group_requests.kind` for an application.
pub const GROUP_REQUEST_APPLICATION: u8 = 0;
/// `group_requests.kind` for a standing invitation.
pub const GROUP_REQUEST_INVITATION: u8 = 1;

/// One row of `group_requests`, for seeding
/// `pes_world::groups::Groups::restore_requests`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredGroupRequest {
    pub group: i32,
    pub user: u32,
    /// [`GROUP_REQUEST_APPLICATION`] or [`GROUP_REQUEST_INVITATION`].
    pub kind: u8,
    /// Who sent an invitation; `None` for an application.
    pub invited_by: Option<u32>,
    pub at: i64,
}

/// The one title all of a record's entrants belong to, by the profile tags
/// storage holds; `None` when there are no entrants, none is tagged, or they
/// are of several titles.
fn attributed_title(
    record: &pes_world::competition::CompetitionRecord,
    tags: &std::collections::HashMap<i32, String>,
) -> Option<pes_proto::Title> {
    let mut found: Option<pes_proto::Title> = None;
    for e in &record.entrants {
        let title = tags
            .get(&e.profile.0)
            .and_then(|t| pes_proto::Title::from_str(t))?;
        if found.is_some_and(|f| f != title) {
            return None;
        }
        found = Some(title);
    }
    found
}

fn to_err(e: rusqlite::Error) -> StorageError {
    StorageError::Rejected(e.to_string())
}

fn reject_list_name(list: pes_world::model::RejectList) -> &'static str {
    match list {
        pes_world::model::RejectList::Match => "match",
        pes_world::model::RejectList::Coop => "coop",
    }
}

fn reject_list_from_name(name: &str) -> Option<pes_world::model::RejectList> {
    match name {
        "match" => Some(pes_world::model::RejectList::Match),
        "coop" => Some(pes_world::model::RejectList::Coop),
        _ => None,
    }
}

/// A friendship, ordered so the pair is one row whichever way round it arrives.
fn ordered_pair(a: u32, b: u32) -> (i64, i64) {
    if a <= b {
        (a as i64, b as i64)
    } else {
        (b as i64, a as i64)
    }
}

/// Aggregate statistics for one profile: the World's own type, because the
/// projection counts a match with the World's own rule
/// (`pes_world::records::PlayerStats::apply`) and a restart must read back
/// exactly what the running World had.
pub type ProfileStats = pes_world::records::PlayerStats;

/// Every column of `profile_stats` but the key, in [`read_stats`]'s order.
const STATS_COLUMNS: &str = "played, won, drawn, lost, goals_for, goals_against, disconnects,
     disconnect_wins, disconnect_losses, win_streak, best_win_streak,
     rating, division, season, season_played, season_points, division_change, play_seconds,
     coop_online, coop_vscom, coop_points, coop_walkouts, ladder,
     past_won, past_drawn, past_lost, past_disconnects";

fn read_stats(r: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<ProfileStats> {
    Ok(ProfileStats {
        played: r.get(first)?,
        won: r.get(first + 1)?,
        drawn: r.get(first + 2)?,
        lost: r.get(first + 3)?,
        goals_for: r.get(first + 4)?,
        goals_against: r.get(first + 5)?,
        disconnects: r.get(first + 6)?,
        disconnect_wins: r.get(first + 7)?,
        disconnect_losses: r.get(first + 8)?,
        win_streak: r.get(first + 9)?,
        best_win_streak: r.get(first + 10)?,
        rating: r.get(first + 11)?,
        standing: pes_world::standings::DivisionStanding {
            division: r.get(first + 12)?,
            season: r.get(first + 13)?,
            season_played: r.get(first + 14)?,
            season_points: r.get(first + 15)?,
            last_change: r.get(first + 16)?,
        },
        play_seconds: r.get(first + 17)?,
        coop_online: r.get(first + 18)?,
        coop_vscom: r.get(first + 19)?,
        coop_points: r.get(first + 20)?,
        coop_walkouts: r.get(first + 21)?,
        ladder: r.get(first + 22)?,
        past: pes_world::records::PastSeasons {
            won: r.get(first + 23)?,
            drawn: r.get(first + 24)?,
            lost: r.get(first + 25)?,
            disconnects: r.get(first + 26)?,
        },
    })
}

/// One stored profile and the account that owns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredProfile {
    pub profile: i32,
    pub user: u32,
    pub name: String,
    pub slot: u8,
}

/// One stored group, as far as storage keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredGroup {
    pub group: i32,
    pub name: String,
    /// The account leading it.
    pub owner: u32,
    pub comment: String,
    pub recruiting: u8,
    pub recruit_comment: String,
    /// Matches played in the group's own lobby.
    pub matches: u16,
}

/// One record a client kept about its own player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredProfileData {
    pub profile: i32,
    pub key: String,
    pub fields: Vec<(String, String)>,
}

/// One stored mail, as [`SqliteStorage::all_mail`] reads it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMail {
    pub id: i32,
    pub from: i32,
    pub from_name: String,
    pub to: i32,
    pub to_name: String,
    pub subject: String,
    pub body: String,
    pub sent_at: u64,
    pub in_inbox: bool,
    pub in_sent: bool,
    pub read: bool,
}

/// Take an online, consistent snapshot of the database at `database` and
/// write it to `dest`.
///
/// Opens its own connection rather than borrowing a live one, so a caller
/// never has to reach whichever component happens to have the database open
/// at the moment - the projector's, the identity store's and the
/// announcements store's connections are all to the same file (see
/// `pes-server`'s `run`, which opens `config.database` three times for
/// exactly that reason) and any one of them would do.
///
/// `VACUUM INTO` is SQLite's own online-backup statement: it reads a
/// transactionally consistent snapshot as of the moment it runs and does not
/// block a concurrent writer, which in this project is always in WAL mode
/// (`SqliteStorage::init` sets it, and the mode is stored in the file itself,
/// so a fresh connection here inherits it). A backup taken while the server
/// is live is therefore never torn - this is SQLite's guarantee for this
/// statement, not a property of anything in this crate.
///
/// The write-ahead log in front of this database (`pes-server`'s
/// `durability` module) is the actual durability boundary; this snapshot is
/// only ever as current as the projection is, which is every event up to the
/// database's own checkpoint. An operator restoring from one of these should
/// expect to lose whatever the event log held past that checkpoint at backup
/// time - see `docs/operations.md`.
///
/// `dest` must not already exist; `VACUUM INTO` refuses to overwrite a file,
/// which is why a caller names a fresh, timestamped path each time rather
/// than one it reuses.
pub fn backup_to(database: impl AsRef<Path>, dest: impl AsRef<Path>) -> Result<(), StorageError> {
    let dest = dest.as_ref();
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            StorageError::Unavailable(format!("creating {}: {e}", parent.display()))
        })?;
    }
    let conn = Connection::open(database.as_ref()).map_err(|e| {
        StorageError::Unavailable(format!("opening {}: {e}", database.as_ref().display()))
    })?;
    conn.execute("VACUUM INTO ?1", params![dest.to_string_lossy().as_ref()])
        .map_err(to_err)?;
    Ok(())
}

/// SQLite-backed storage.
/// One row of `chat_log`, as [`SqliteStorage::chat_log`] reads it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatLogRow {
    pub at: i64,
    pub title: String,
    /// `"lobby"`, `"room"`, `"group"` or `"private"`.
    pub scope: String,
    pub lobby_id: u16,
    pub from_profile: i32,
    pub from_name: String,
    /// Set only when `scope` is `"private"`.
    pub to_profile: Option<i32>,
    pub text: String,
}

/// One row of `admin_audit_log`, as [`SqliteStorage::audit_log_recent`] reads
/// it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditLogRow {
    pub at: i64,
    pub admin: String,
    pub action: String,
    pub target: String,
    pub detail: String,
}

pub struct SqliteStorage {
    conn: Connection,
}

impl SqliteStorage {
    /// Open or create a database at `path`.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let conn = Connection::open(path).map_err(to_err)?;
        Self::init(conn)
    }

    /// Open an in-memory database, for tests.
    pub fn in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory().map_err(to_err)?;
        Self::init(conn)
    }

    /// Rows changed by every `INSERT`/`UPDATE`/`DELETE` this connection has
    /// ever run, cumulative since it was opened.
    ///
    /// For `tests/event_coverage.rs`: the only way to tell "this `Event`
    /// reached an `apply_event` arm that wrote nothing because nothing here
    /// matched yet" apart from "this `Event` reached no arm at all" is to
    /// watch the row count actually move. Every call to `Storage::apply`
    /// below also writes the checkpoint row regardless of what the batch
    /// contains, so one call always moves this by at least one; a caller
    /// checking whether a specific event was projected has to look for more
    /// than that.
    pub fn total_changes(&self) -> u64 {
        self.conn.total_changes()
    }

    fn init(conn: Connection) -> Result<Self, StorageError> {
        // WAL keeps readers from blocking the writer, and matters more on slow
        // storage than anywhere else.
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(to_err)?;
        // Durability is traded for latency deliberately: the write-ahead log
        // upstream is the real durability boundary, and this backend is a
        // projection that can be rebuilt from it.
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(to_err)?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(to_err)?;
        // Another connection mid-write is waited for. Chosen: a few seconds is
        // longer than any batch takes and short enough to surface a stuck lock.
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(to_err)?;
        conn.execute_batch(SCHEMA).map_err(to_err)?;
        // Closed seasons' results, carried for the lifetime rating, are
        // filled once from the season history when their columns first appear.
        let had_past: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('profile_stats') WHERE name = 'past_won'")
            .and_then(|mut q| q.exists([]))
            .map_err(to_err)?;
        for statement in MIGRATIONS {
            match conn.execute(statement, []) {
                Ok(_) => tracing::debug!(statement, "applied schema migration"),
                Err(rusqlite::Error::SqliteFailure(_, Some(ref msg)))
                    if msg.contains("duplicate column name") => {}
                Err(e) => return Err(to_err(e)),
            }
        }
        if !had_past {
            conn.execute_batch(BACKFILL_PAST_SEASONS).map_err(to_err)?;
        }
        conn.execute_batch(REPAIR_ROLES).map_err(to_err)?;
        Ok(Self { conn })
    }

    /// Every stored profile's id and name, for seeding a new process's World
    /// (`pes_world::World::restore_profiles`) so it neither reuses an id nor
    /// hands out a name somebody already owns.
    /// The title each tagged profile belongs to (`Event::ProfileTitled`).
    pub fn profile_titles(&self) -> Result<Vec<(i32, String)>, StorageError> {
        self.rows("SELECT profile, title FROM profile_titles", |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
    }

    /// The profile each account last selected, as (account, profile).
    pub fn last_profiles(&self) -> Result<Vec<(u32, i32)>, StorageError> {
        self.rows("SELECT user, profile FROM last_profiles", |r| {
            Ok((r.get::<_, i64>(0)? as u32, r.get(1)?))
        })
    }

    pub fn all_profiles(&self) -> Result<Vec<(i32, String)>, StorageError> {
        let mut q = self
            .conn
            .prepare("SELECT profile, name FROM profiles")
            .map_err(to_err)?;
        let rows = q
            .query_map([], |r| Ok((r.get::<_, i32>(0)?, r.get::<_, String>(1)?)))
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(rows)
    }

    /// Every stored profile with its owner, for seeding the World's directory
    /// of who plays as whom (`pes_world::World::restore_directory`).
    /// Profiles whose account is banned or deleted: kept, but off every
    /// ranking and standings board.
    pub fn unranked_profiles(&self) -> Result<Vec<i32>, StorageError> {
        // A store opened without the account tables (tests, a deployment
        // with no identity) has nobody to leave off.
        let accounts: i64 = self
            .conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'accounts'",
                [],
                |r| r.get(0),
            )
            .map_err(|e| StorageError::Unavailable(e.to_string()))?;
        if accounts == 0 {
            return Ok(Vec::new());
        }
        let mut out: Vec<i32> = self.rows(
            "SELECT p.profile FROM profiles p JOIN accounts a ON a.id = p.user \
             WHERE a.status IN ('banned', 'deleted', 'deactivated')",
            |r| r.get(0),
        )?;
        let days = pes_world::records::scoring().inactive_after_days;
        if days > 0 {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            out.extend(self.inactive_profiles(now - i64::from(days) * 86_400)?);
        }
        Ok(out)
    }

    /// Profiles of accounts whose last login was before `cutoff`. An account
    /// with no login logged is not counted inactive.
    pub fn inactive_profiles(&self, cutoff: i64) -> Result<Vec<i32>, StorageError> {
        self.rows(
            &format!(
                "SELECT p.profile FROM profiles p JOIN \
                 (SELECT account, MAX(at) AS last FROM login_log WHERE kind = 'login' GROUP BY account) l \
                 ON l.account = p.user WHERE l.last < {cutoff}"
            ),
            |r| r.get(0),
        )
    }

    pub fn all_profile_owners(&self) -> Result<Vec<StoredProfile>, StorageError> {
        self.rows(
            "SELECT profile, user, name, slot FROM profiles ORDER BY user, slot",
            |r| {
                Ok(StoredProfile {
                    profile: r.get(0)?,
                    user: r.get::<_, i64>(1)? as u32,
                    name: r.get(2)?,
                    slot: r.get::<_, i64>(3)? as u8,
                })
            },
        )
    }

    /// Every friendship, once each, as the stored ordered pair.
    ///
    /// The World keeps friendship as two directed edges, so a caller seeding it
    /// adds both directions of each pair. See the `friends` table.
    pub fn all_friends(&self) -> Result<Vec<(u32, u32)>, StorageError> {
        self.rows("SELECT low, high FROM friends ORDER BY low, high", |r| {
            Ok((r.get::<_, i64>(0)? as u32, r.get::<_, i64>(1)? as u32))
        })
    }

    /// Every block, as (blocker, blocked).
    pub fn all_blocks(&self) -> Result<Vec<(u32, u32)>, StorageError> {
        self.rows(
            "SELECT blocker, blocked FROM blocks ORDER BY blocker, blocked",
            |r| Ok((r.get::<_, i64>(0)? as u32, r.get::<_, i64>(1)? as u32)),
        )
    }

    /// Every group that has not been disbanded.
    pub fn all_groups(&self) -> Result<Vec<StoredGroup>, StorageError> {
        self.rows(
            "SELECT group_id, name, owner, comment, recruiting, recruit_comment, matches
             FROM groups WHERE disbanded = 0 ORDER BY group_id",
            |r| {
                Ok(StoredGroup {
                    group: r.get(0)?,
                    name: r.get(1)?,
                    owner: r.get::<_, i64>(2)? as u32,
                    comment: r.get(3)?,
                    recruiting: r.get::<_, i64>(4)? as u8,
                    recruit_comment: r.get(5)?,
                    matches: r.get::<_, i64>(6)?.clamp(0, i64::from(u16::MAX)) as u16,
                })
            },
        )
    }

    /// Every membership of a group that has not been disbanded, as
    /// (group, user, role code).
    pub fn all_group_members(&self) -> Result<Vec<(i32, u32, u8)>, StorageError> {
        self.rows(
            "SELECT m.group_id, m.user_id, m.role FROM group_members m
             JOIN groups g ON g.group_id = m.group_id
             WHERE g.disbanded = 0 ORDER BY m.group_id, m.user_id",
            |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, i64>(1)? as u32,
                    r.get::<_, i64>(2)? as u8,
                ))
            },
        )
    }

    /// The highest group id ever stored, disbanded or not, or 0.
    ///
    /// A disbanded group keeps its row, so a new group must not be given its
    /// id; see `pes_world::groups::Groups::reserve_through`.
    pub fn max_group_id(&self) -> Result<i32, StorageError> {
        self.conn
            .query_row("SELECT COALESCE(MAX(group_id), 0) FROM groups", [], |r| {
                r.get(0)
            })
            .map_err(to_err)
    }

    /// The highest match id recorded, or 0.
    pub fn max_match_id(&self) -> Result<u64, StorageError> {
        self.conn
            .query_row("SELECT COALESCE(MAX(match_id), 0) FROM matches", [], |r| {
                r.get::<_, i64>(0)
            })
            .map(|v| v.max(0) as u64)
            .map_err(to_err)
    }

    /// Every record a client kept about its own player, for seeding whatever
    /// answers the read. See the `profile_data` table.
    ///
    /// A row whose fields do not parse is skipped and reported rather than
    /// failing the whole load, so one bad row cannot cost every other player
    /// their settings.
    pub fn all_profile_data(&self) -> Result<Vec<StoredProfileData>, StorageError> {
        let raw: Vec<(i32, String, String)> = self.rows(
            "SELECT profile, key, fields FROM profile_data ORDER BY profile, key",
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok(raw
            .into_iter()
            .filter_map(|(profile, key, fields)| match serde_json::from_str(&fields) {
                Ok(fields) => Some(StoredProfileData { profile, key, fields }),
                Err(e) => {
                    tracing::warn!(profile, %key, error = %e, "unreadable profile record; skipped");
                    None
                }
            })
            .collect())
    }

    /// Every competition still being entered or played.
    ///
    /// A row that does not parse is skipped and reported, so one bad row
    /// cannot cost every other competition.
    ///
    /// Competitions used to be one list for every title. A row stored that
    /// way has no title and is attributed here, from the titles of the
    /// profiles in it, and rewritten under its title's key: one title's
    /// entrants make it that title's, an empty one is dropped (the cup is
    /// created again by its next entry), and one with entrants of several
    /// titles is dropped too, since its places could never all be played.
    pub fn all_competitions(
        &self,
    ) -> Result<Vec<pes_world::competition::CompetitionRecord>, StorageError> {
        let raw: Vec<(i64, String)> = self.rows(
            "SELECT compe_id, record FROM competitions ORDER BY compe_id",
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let tags = self.profile_title_map()?;
        let mut out = Vec::new();
        for (key, record) in raw {
            let mut record: pes_world::competition::CompetitionRecord =
                match serde_json::from_str(&record) {
                    Ok(record) => record,
                    Err(e) => {
                        tracing::warn!(compe = key, error = %e, "unreadable competition; skipped");
                        continue;
                    }
                };
            if record.title().is_some() {
                out.push(record);
                continue;
            }
            let title = attributed_title(&record, &tags);
            self.conn
                .execute("DELETE FROM competitions WHERE compe_id = ?1", params![key])
                .map_err(to_err)?;
            match title {
                Some(title) => {
                    record = record.for_title(title);
                    let text = serde_json::to_string(&record)
                        .map_err(|e| StorageError::Rejected(e.to_string()))?;
                    self.conn
                        .execute(
                            "INSERT INTO competitions (compe_id, record) VALUES (?1, ?2) \
                             ON CONFLICT(compe_id) DO UPDATE SET record = excluded.record",
                            params![
                                pes_world::competition::storage_key(Some(title), record.compe),
                                text
                            ],
                        )
                        .map_err(to_err)?;
                    out.push(record);
                }
                None => tracing::warn!(
                    compe = record.compe,
                    "stored competition has no entrants of any one title; dropped"
                ),
            }
        }
        Ok(out)
    }

    fn profile_title_map(&self) -> Result<std::collections::HashMap<i32, String>, StorageError> {
        Ok(self.profile_titles()?.into_iter().collect())
    }

    /// Finished competitions, oldest first. One stored before competitions
    /// were per title is attributed to its entrants' title when they share
    /// one; otherwise it stays without a title and no title shows it.
    pub fn all_finished_competitions(
        &self,
    ) -> Result<Vec<pes_world::competition::CompetitionRecord>, StorageError> {
        let raw: Vec<(i64, String)> = self.rows(
            "SELECT compe_id, record FROM finished_competitions ORDER BY seq",
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let tags = self.profile_title_map()?;
        Ok(raw
            .into_iter()
            .filter_map(|(compe, record)| {
                match serde_json::from_str::<pes_world::competition::CompetitionRecord>(&record) {
                    Ok(mut record) => {
                        if record.title().is_none() {
                            if let Some(title) = attributed_title(&record, &tags) {
                                record = record.for_title(title);
                            }
                        }
                        Some(record)
                    }
                    Err(e) => {
                        tracing::warn!(compe, error = %e, "unreadable finished competition; skipped");
                        None
                    }
                }
            })
            .collect())
    }

    /// The highest closed season, or zero.
    pub fn max_season(&self) -> Result<u32, StorageError> {
        self.conn
            .query_row(
                "SELECT COALESCE(MAX(season), 0) FROM season_history",
                [],
                |r| r.get::<_, u32>(0),
            )
            .map_err(to_err)
    }

    /// Every closed season's places, newest season first, best place first.
    /// Each closed season's close time, Unix seconds, by season.
    pub fn season_dates(&self) -> Result<Vec<(u32, i64)>, StorageError> {
        self.rows(
            "SELECT season, closed_at FROM season_dates ORDER BY season",
            |r| Ok((r.get::<_, i64>(0)? as u32, r.get(1)?)),
        )
    }

    pub fn season_history(&self) -> Result<Vec<pes_world::records::SeasonRow>, StorageError> {
        self.rows(
            "SELECT season, pool, profile, name, position, points, games, won, lost, drawn, disconnects
             FROM season_history ORDER BY season DESC, pool, position, name",
            |r| {
                Ok(pes_world::records::SeasonRow {
                    season: r.get(0)?,
                    pool: r.get(1)?,
                    profile: pes_world::ids::ProfileId(r.get(2)?),
                    name: r.get(3)?,
                    position: r.get(4)?,
                    points: r.get(5)?,
                    games: r.get(6)?,
                    won: r.get(7)?,
                    lost: r.get(8)?,
                    drawn: r.get(9)?,
                    disconnects: r.get(10)?,
                })
            },
        )
    }

    /// Every stored cup, by id. One that does not read is skipped and
    /// reported.
    pub fn all_cups(&self) -> Result<Vec<pes_world::cup::Cup>, StorageError> {
        let raw: Vec<(i64, String)> = self
            .rows("SELECT cup_id, detail FROM cups ORDER BY cup_id", |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        Ok(raw
            .into_iter()
            .filter_map(|(id, detail)| match serde_json::from_str(&detail) {
                Ok(cup) => Some(cup),
                Err(e) => {
                    tracing::warn!(cup = id, error = %e, "unreadable cup; skipped");
                    None
                }
            })
            .collect())
    }

    /// One record a client kept about its own player, if it has one.
    pub fn profile_data(
        &self,
        profile: i32,
        key: &str,
    ) -> Result<Option<Vec<(String, String)>>, StorageError> {
        let text: Option<String> = self
            .conn
            .query_row(
                "SELECT fields FROM profile_data WHERE profile = ?1 AND key = ?2",
                params![profile, key],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)?;
        match text {
            Some(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|e| StorageError::Rejected(e.to_string())),
            None => Ok(None),
        }
    }

    /// Every row of a query that takes no arguments.
    fn rows<T>(
        &self,
        sql: &str,
        map: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>, StorageError> {
        let mut q = self.conn.prepare(sql).map_err(to_err)?;
        let rows = q
            .query_map([], map)
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(rows)
    }

    /// Every profile an account owns, in slot order.
    ///
    /// This is what the login path reads so that a profile created earlier is
    /// still there after the client reconnects.
    pub fn profiles_of(&self, user: i64) -> Result<Vec<(i32, String, u8)>, StorageError> {
        let mut q = self
            .conn
            .prepare("SELECT profile, name, slot FROM profiles WHERE user = ?1 ORDER BY slot")
            .map_err(to_err)?;
        let rows = q
            .query_map(params![user], |r| {
                Ok((
                    r.get::<_, i32>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)? as u8,
                ))
            })
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(rows)
    }

    /// Statistics for one profile, or zeroes if it has none yet.
    pub fn stats(&self, profile: i32) -> Result<ProfileStats, StorageError> {
        stats_of(&self.conn, profile).map_err(to_err)
    }

    /// Every stored match a profile played, for recounting it.
    pub fn matches_of(
        &self,
        profiles: &[i32],
    ) -> Result<Vec<pes_world::records::MatchRecord>, StorageError> {
        let mut out = Vec::new();
        let mut q = self
            .conn
            .prepare("SELECT detail FROM matches WHERE detail IS NOT NULL ORDER BY match_id")
            .map_err(to_err)?;
        let rows = q.query_map([], |r| r.get::<_, String>(0)).map_err(to_err)?;
        for detail in rows {
            let detail = detail.map_err(to_err)?;
            let Ok(record) = serde_json::from_str::<pes_world::records::MatchRecord>(&detail)
            else {
                continue;
            };
            if record
                .participants()
                .iter()
                .any(|p| profiles.contains(&p.get()))
            {
                out.push(record);
            }
        }
        Ok(out)
    }

    /// One stored match.
    pub fn match_record(
        &self,
        match_id: u64,
    ) -> Result<Option<pes_world::records::MatchRecord>, StorageError> {
        let detail: Option<String> = self
            .conn
            .query_row(
                "SELECT detail FROM matches WHERE match_id = ?1",
                params![match_id as i64],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)?
            .flatten();
        Ok(detail.and_then(|d| serde_json::from_str(&d).ok()))
    }

    /// A setting an operator changed at run time.
    pub fn setting(&self, key: &str) -> Result<Option<String>, StorageError> {
        self.conn
            .query_row(
                "SELECT value FROM server_settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)
    }

    /// Every title's lobby list as last edited, by title identifier.
    pub fn saved_lobbies(
        &self,
    ) -> Result<Vec<(String, Vec<pes_world::world::LobbyEdit>)>, StorageError> {
        let rows = self.rows(
            "SELECT key, value FROM server_settings WHERE key LIKE 'lobbies:%' ORDER BY key",
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )?;
        Ok(rows
            .into_iter()
            .filter_map(|(key, value)| {
                let title = key.strip_prefix("lobbies:")?.to_string();
                match serde_json::from_str(&value) {
                    Ok(lobbies) => Some((title, lobbies)),
                    Err(e) => {
                        tracing::warn!(%key, error = %e, "a saved lobby list does not read; the configured one stands");
                        None
                    }
                }
            })
            .collect())
    }

    /// The roster hash an account's latest fixed-binary login carried.
    pub fn account_roster(&self, account: u32) -> Result<Option<String>, StorageError> {
        self.conn
            .query_row(
                "SELECT roster FROM account_rosters WHERE account = ?1",
                params![account],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)
    }

    /// The latest logins and logouts, newest first:
    /// `(account, address, title, at, kind)`, kind `login` or `logout`.
    #[allow(clippy::type_complexity)]
    pub fn login_log(
        &self,
        limit: usize,
    ) -> Result<Vec<(u32, String, String, i64, String)>, StorageError> {
        let mut q = self
            .conn
            .prepare("SELECT account, address, title, at, kind FROM login_log ORDER BY at DESC, rowid DESC LIMIT ?1")
            .map_err(to_err)?;
        let rows = q
            .query_map(params![limit as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)? as u32,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                ))
            })
            .map_err(to_err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(to_err)
    }

    /// Addresses more than one account logged in from at or after `since`,
    /// each with its accounts, most accounts first.
    pub fn shared_login_addresses(
        &self,
        since: i64,
    ) -> Result<Vec<(String, Vec<u32>)>, StorageError> {
        let mut q = self
            .conn
            .prepare("SELECT DISTINCT address, account FROM login_log WHERE at >= ?1 AND kind = 'login' ORDER BY address, account")
            .map_err(to_err)?;
        let rows = q
            .query_map(params![since], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u32))
            })
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        let mut shared: Vec<(String, Vec<u32>)> = Vec::new();
        for (address, account) in rows {
            match shared.last_mut() {
                Some((a, accounts)) if *a == address => accounts.push(account),
                _ => shared.push((address, vec![account])),
            }
        }
        shared.retain(|(_, accounts)| accounts.len() > 1);
        shared.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
        Ok(shared)
    }

    /// Each profile's account country (ISO 3166 alpha-2, upper case), for
    /// profiles whose account set one.
    pub fn profile_countries(&self) -> Result<Vec<(i32, String)>, StorageError> {
        let accounts: i64 = self
            .conn
            .query_row(
                "SELECT count(*) FROM pragma_table_info('accounts') WHERE name = 'country'",
                [],
                |r| r.get(0),
            )
            .map_err(|e| StorageError::Unavailable(e.to_string()))?;
        if accounts == 0 {
            return Ok(Vec::new());
        }
        self.rows(
            "SELECT p.profile, upper(a.country) FROM profiles p JOIN accounts a ON a.id = p.user \
             WHERE a.country IS NOT NULL AND a.country <> ''",
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
    }

    /// Disconnects charged at or after `since`, per profile.
    pub fn profile_disconnects_since(&self, since: i64) -> Result<Vec<(i32, u32)>, StorageError> {
        self.rows(
            &format!(
                "SELECT profile, COUNT(*) FROM disconnect_log WHERE at >= {since} \
                 GROUP BY profile ORDER BY profile"
            ),
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u32)),
        )
    }

    /// Disconnects charged at or after `since`, per account (the profiles'
    /// owner), for the moderation job.
    pub fn disconnects_since(&self, since: i64) -> Result<Vec<(u32, u32)>, StorageError> {
        let mut q = self
            .conn
            .prepare(
                "SELECT p.user, COUNT(*) FROM disconnect_log d JOIN profiles p ON p.profile = d.profile \
                 WHERE d.at >= ?1 GROUP BY p.user ORDER BY p.user",
            )
            .map_err(to_err)?;
        let rows = q
            .query_map(params![since], |r| {
                Ok((r.get::<_, i64>(0)? as u32, r.get::<_, i64>(1)? as u32))
            })
            .map_err(to_err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(to_err)
    }

    /// Every profile's statistics, for seeding the World
    /// (`pes_world::records::Records::restore_stats`).
    pub fn all_profile_stats(&self) -> Result<Vec<(i32, ProfileStats)>, StorageError> {
        self.rows(
            &format!("SELECT profile, {STATS_COLUMNS} FROM profile_stats ORDER BY profile"),
            |r| Ok((r.get(0)?, read_stats(r, 1)?)),
        )
    }

    /// The last `per_profile` matches of every profile that has played, oldest
    /// first, for seeding the World's history
    /// (`pes_world::records::Records::restore_matches`).
    ///
    /// A match is returned once even when it is among the last of both its
    /// players. One whose detail is missing or does not parse is skipped and
    /// reported, the way an unreadable profile record is.
    pub fn recent_matches(
        &self,
        per_profile: usize,
    ) -> Result<Vec<pes_world::records::MatchRecord>, StorageError> {
        let mut q = self
            .conn
            .prepare(
                "SELECT m.match_id, m.detail FROM matches m
                 WHERE m.detail IS NOT NULL AND m.match_id IN (
                   SELECT match_id FROM (
                     SELECT match_id, ROW_NUMBER() OVER (PARTITION BY p ORDER BY match_id DESC) AS n
                     FROM (SELECT match_id, home_profile AS p FROM matches
                           UNION ALL SELECT match_id, away_profile FROM matches)
                   ) WHERE n <= ?1)
                 ORDER BY m.match_id",
            )
            .map_err(to_err)?;
        let raw = q
            .query_map(params![per_profile as i64], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(raw
            .into_iter()
            .filter_map(|(id, detail)| match serde_json::from_str(&detail) {
                Ok(record) => Some(record),
                Err(e) => {
                    tracing::warn!(match_id = id, error = %e, "unreadable match detail; skipped");
                    None
                }
            })
            .collect())
    }

    /// Up to `limit` stored matches older than `before` (a match id, exclusive;
    /// `u64::MAX` starts at the newest), newest first, for paging through all
    /// of history. A row whose detail is missing or does not parse is skipped
    /// and reported. Unlike [`Self::recent_matches`] this is not limited to
    /// each profile's latest.
    pub fn matches_before(
        &self,
        before: u64,
        limit: usize,
    ) -> Result<Vec<pes_world::records::MatchRecord>, StorageError> {
        let mut q = self
            .conn
            .prepare(
                "SELECT match_id, detail FROM matches
                 WHERE detail IS NOT NULL AND match_id < ?1
                 ORDER BY match_id DESC LIMIT ?2",
            )
            .map_err(to_err)?;
        let raw = q
            .query_map(
                params![before.min(i64::MAX as u64) as i64, limit as i64],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            )
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(raw
            .into_iter()
            .filter_map(|(id, detail)| match serde_json::from_str(&detail) {
                Ok(record) => Some(record),
                Err(e) => {
                    tracing::warn!(match_id = id, error = %e, "unreadable match detail; skipped");
                    None
                }
            })
            .collect())
    }

    /// The most recent chat lines, newest first, optionally narrowed to lines
    /// whose text or sender name contains `search` (case-insensitive).
    pub fn chat_log(
        &self,
        search: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChatLogRow>, StorageError> {
        self.chat_log_for(search, None, limit)
    }

    /// [`Self::chat_log`] narrowed to one title's lines (`title` is the
    /// stored key such as `pes2013`; `None` is every title).
    pub fn chat_log_for(
        &self,
        search: Option<&str>,
        title: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChatLogRow>, StorageError> {
        let sql = "SELECT at, title, scope, lobby_id, from_profile, from_name, to_profile, text
                    FROM chat_log
                    WHERE (?1 = '' OR from_name LIKE '%' || ?1 || '%' OR text LIKE '%' || ?1 || '%')
                      AND (?3 = '' OR title = ?3)
                    ORDER BY id DESC LIMIT ?2";
        let mut stmt = self.conn.prepare(sql).map_err(to_err)?;
        let needle = search.unwrap_or("");
        let rows = stmt
            .query_map(params![needle, limit as i64, title.unwrap_or("")], |r| {
                Ok(ChatLogRow {
                    at: r.get(0)?,
                    title: r.get(1)?,
                    scope: r.get(2)?,
                    lobby_id: r.get::<_, i64>(3)? as u16,
                    from_profile: r.get(4)?,
                    from_name: r.get(5)?,
                    to_profile: r.get(6)?,
                    text: r.get(7)?,
                })
            })
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(rows)
    }

    /// The titles that have any chat line, for a filter.
    pub fn chat_log_titles(&self) -> Result<Vec<String>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT title FROM chat_log")
            .map_err(to_err)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(rows)
    }

    /// Delete chat lines older than `now - retention_secs`. Called
    /// periodically rather than on every insert, since a row cap or age
    /// cutoff enforced per-write would cost a scan on every chat message.
    pub fn purge_chat_log(&self, now: i64, retention_secs: i64) -> Result<usize, StorageError> {
        self.conn
            .execute(
                "DELETE FROM chat_log WHERE at < ?1",
                params![now - retention_secs],
            )
            .map_err(to_err)
    }

    /// Delete login, disconnect and admin-audit rows older than
    /// `now - retention_secs`; returns how many went.
    pub fn purge_other_logs(&self, now: i64, retention_secs: i64) -> Result<usize, StorageError> {
        let cutoff = now - retention_secs;
        let mut deleted = 0;
        for table in ["login_log", "disconnect_log", "admin_audit_log"] {
            deleted += self
                .conn
                .execute(
                    &format!("DELETE FROM {table} WHERE at < ?1"),
                    params![cutoff],
                )
                .map_err(to_err)?;
        }
        Ok(deleted)
    }

    /// Every address an admin banned at runtime, merged by the caller with
    /// the config file's own list.
    pub fn banned_ips(&self) -> Result<Vec<(String, String)>, StorageError> {
        self.rows(
            "SELECT address, reason FROM banned_ips ORDER BY address",
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
    }

    pub fn add_banned_ip(&self, address: &str, reason: &str, at: i64) -> Result<(), StorageError> {
        self.conn
            .execute(
                "INSERT INTO banned_ips (address, reason, at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(address) DO UPDATE SET reason = excluded.reason, at = excluded.at",
                params![address, reason, at],
            )
            .map_err(to_err)?;
        Ok(())
    }

    pub fn remove_banned_ip(&self, address: &str) -> Result<(), StorageError> {
        self.conn
            .execute(
                "DELETE FROM banned_ips WHERE address = ?1",
                params![address],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// Every mute on record, whether or not it has expired: the caller
    /// (`World::restore_mutes`) is the one that knows "now" and drops what
    /// has passed, the same division as `banned_ips` leaving merging with the
    /// config file to its own caller.
    pub fn muted_accounts(&self) -> Result<Vec<(u32, i64)>, StorageError> {
        self.rows("SELECT account_id, until FROM muted_accounts", |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
    }

    /// Record one admin action for the audit view.
    pub fn audit_log_add(
        &self,
        at: i64,
        admin: &str,
        action: &str,
        target: &str,
        detail: &str,
    ) -> Result<(), StorageError> {
        self.conn
            .execute(
                "INSERT INTO admin_audit_log (at, admin, action, target, detail) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![at, admin, action, target, detail],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// The most recent admin actions, newest first.
    pub fn audit_log_recent(&self, limit: usize) -> Result<Vec<AuditLogRow>, StorageError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT at, admin, action, target, detail FROM admin_audit_log ORDER BY id DESC LIMIT ?1",
            )
            .map_err(to_err)?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(AuditLogRow {
                    at: r.get(0)?,
                    admin: r.get(1)?,
                    action: r.get(2)?,
                    target: r.get(3)?,
                    detail: r.get(4)?,
                })
            })
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(rows)
    }

    /// Everyone this account is friends with.
    ///
    /// Both columns are searched, because a friendship is one row and the
    /// account asking may be either end of it. See the `friends` table.
    pub fn friends(&self, user: u32) -> Result<Vec<u32>, StorageError> {
        self.ids(
            "SELECT high FROM friends WHERE low = ?1
             UNION SELECT low FROM friends WHERE high = ?1",
            user,
        )
    }

    /// Everyone this account has blocked. Not symmetric: see the `blocks` table.
    pub fn blocked(&self, user: u32) -> Result<Vec<u32>, StorageError> {
        self.ids("SELECT blocked FROM blocks WHERE blocker = ?1", user)
    }

    /// Every follow, as (follower, followed, locked), for
    /// `pes_world::social::SocialGraph::restore_follows`.
    pub fn all_follows(&self) -> Result<Vec<(u32, u32, bool)>, StorageError> {
        let mut q = self
            .conn
            .prepare("SELECT follower, followed, locked FROM follows")
            .map_err(to_err)?;
        let rows = q
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)? as u32,
                    r.get::<_, i64>(1)? as u32,
                    r.get::<_, i64>(2)? != 0,
                ))
            })
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(rows)
    }

    /// Every refusal, as (rejecter, rejected, list), for
    /// `pes_world::social::SocialGraph::restore_rejects`. A row naming a list
    /// this build does not know is skipped.
    pub fn all_match_rejects(
        &self,
    ) -> Result<Vec<(u32, u32, pes_world::model::RejectList)>, StorageError> {
        let mut q = self
            .conn
            .prepare("SELECT rejecter, rejected, list FROM match_rejects")
            .map_err(to_err)?;
        let rows = q
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)? as u32,
                    r.get::<_, i64>(1)? as u32,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(rows
            .into_iter()
            .filter_map(|(by, target, list)| Some((by, target, reject_list_from_name(&list)?)))
            .collect())
    }

    /// Every profile's public text, as (profile, favourite team, favourite
    /// player, intro), for `pes_world::World::restore_public_profiles`.
    pub fn all_public_profiles(&self) -> Result<Vec<(i32, String, String, String)>, StorageError> {
        let mut q = self
            .conn
            .prepare("SELECT profile, favourite_team, favourite_player, intro FROM public_profiles")
            .map_err(to_err)?;
        let rows = q
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(rows)
    }

    /// Every mail either end still holds, with both ends' profile names, for
    /// `pes_world::World::restore_mail`. A profile since deleted reads back
    /// with an empty name.
    pub fn all_mail(&self) -> Result<Vec<StoredMail>, StorageError> {
        let mut q = self
            .conn
            .prepare(
                "SELECT m.mail_id, m.from_profile, COALESCE(f.name, ''), m.to_profile,
                        COALESCE(t.name, ''), m.subject, m.body, m.sent_at, m.in_inbox, m.in_sent,
                        m.read
                 FROM mail m
                 LEFT JOIN profiles f ON f.profile = m.from_profile
                 LEFT JOIN profiles t ON t.profile = m.to_profile
                 ORDER BY m.mail_id",
            )
            .map_err(to_err)?;
        let rows = q
            .query_map([], |r| {
                Ok(StoredMail {
                    id: r.get(0)?,
                    from: r.get(1)?,
                    from_name: r.get(2)?,
                    to: r.get(3)?,
                    to_name: r.get(4)?,
                    subject: r.get(5)?,
                    body: r.get(6)?,
                    sent_at: r.get::<_, i64>(7)? as u64,
                    in_inbox: r.get::<_, i64>(8)? != 0,
                    in_sent: r.get::<_, i64>(9)? != 0,
                    read: r.get::<_, i64>(10)? != 0,
                })
            })
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(rows)
    }

    /// Every group this account is a member of.
    pub fn groups_of(&self, user: u32) -> Result<Vec<u32>, StorageError> {
        self.ids(
            "SELECT group_id FROM group_members WHERE user_id = ?1",
            user,
        )
    }

    /// Every member of a group.
    pub fn group_members(&self, group: u32) -> Result<Vec<u32>, StorageError> {
        self.ids(
            "SELECT user_id FROM group_members WHERE group_id = ?1",
            group,
        )
    }

    /// A group's stored name, disbanded or not.
    pub fn group_name(&self, group: i32) -> Result<Option<String>, StorageError> {
        self.conn
            .query_row(
                "SELECT name FROM groups WHERE group_id = ?1",
                params![group],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)
    }

    /// Every application and standing invitation still waiting, oldest first.
    pub fn group_requests(&self) -> Result<Vec<StoredGroupRequest>, StorageError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT group_id, user_id, kind, invited_by, at FROM group_requests
                 ORDER BY at, group_id, user_id",
            )
            .map_err(to_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(StoredGroupRequest {
                    group: r.get(0)?,
                    user: r.get::<_, i64>(1)? as u32,
                    kind: r.get::<_, i64>(2)? as u8,
                    invited_by: r.get::<_, Option<i64>>(3)?.map(|v| v as u32),
                    at: r.get(4)?,
                })
            })
            .map_err(to_err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(to_err)?;
        Ok(rows)
    }

    fn ids(&self, sql: &str, key: u32) -> Result<Vec<u32>, StorageError> {
        let mut stmt = self.conn.prepare(sql).map_err(to_err)?;
        let rows = stmt
            .query_map(params![key], |r| r.get::<_, i64>(0))
            .map_err(to_err)?
            .collect::<rusqlite::Result<Vec<i64>>>()
            .map_err(to_err)?;
        Ok(rows.into_iter().map(|v| v as u32).collect())
    }

    /// Number of matches recorded.
    pub fn match_count(&self) -> Result<u32, StorageError> {
        self.conn
            .query_row("SELECT COUNT(*) FROM matches", [], |r| r.get(0))
            .map_err(to_err)
    }
}

/// One profile's statistics, or zeroes.
fn stats_of(conn: &rusqlite::Connection, profile: i32) -> rusqlite::Result<ProfileStats> {
    conn.query_row(
        &format!("SELECT {STATS_COLUMNS} FROM profile_stats WHERE profile = ?1"),
        params![profile],
        |r| read_stats(r, 0),
    )
    .optional()
    .map(Option::unwrap_or_default)
}

/// Replace one profile's statistics.
fn write_stats(
    tx: &rusqlite::Transaction<'_>,
    profile: i32,
    s: &ProfileStats,
) -> rusqlite::Result<()> {
    tx.execute(
        &format!(
            "INSERT INTO profile_stats (profile, {STATS_COLUMNS})
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12,
                     ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24,
                     ?25, ?26, ?27, ?28)
             ON CONFLICT(profile) DO UPDATE SET
               played = excluded.played, won = excluded.won, drawn = excluded.drawn,
               lost = excluded.lost, goals_for = excluded.goals_for,
               goals_against = excluded.goals_against, disconnects = excluded.disconnects,
               disconnect_wins = excluded.disconnect_wins,
               disconnect_losses = excluded.disconnect_losses,
               win_streak = excluded.win_streak, best_win_streak = excluded.best_win_streak,
               rating = excluded.rating, division = excluded.division,
               season = excluded.season, season_played = excluded.season_played,
               season_points = excluded.season_points,
               division_change = excluded.division_change,
               play_seconds = excluded.play_seconds,
               coop_online = excluded.coop_online, coop_vscom = excluded.coop_vscom,
               coop_points = excluded.coop_points, coop_walkouts = excluded.coop_walkouts,
               ladder = excluded.ladder,
               past_won = excluded.past_won, past_drawn = excluded.past_drawn,
               past_lost = excluded.past_lost, past_disconnects = excluded.past_disconnects"
        ),
        params![
            profile,
            s.played,
            s.won,
            s.drawn,
            s.lost,
            s.goals_for,
            s.goals_against,
            s.disconnects,
            s.disconnect_wins,
            s.disconnect_losses,
            s.win_streak,
            s.best_win_streak,
            s.rating,
            s.standing.division,
            s.standing.season,
            s.standing.season_played,
            s.standing.season_points,
            s.standing.last_change,
            s.play_seconds,
            s.coop_online,
            s.coop_vscom,
            s.coop_points,
            s.coop_walkouts,
            s.ladder,
            s.past.won,
            s.past.drawn,
            s.past.lost,
            s.past.disconnects
        ],
    )?;
    Ok(())
}

fn json_err(e: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(e))
}

/// Whether [`Storage::apply`] does anything with `event`.
///
/// For a writer deciding what is worth logging at all: an event this returns
/// `false` for changes nothing in the database and nothing a restart reads
/// back, so logging it costs disk and start-up time for no state. It names the
/// events that are dropped, and not the ones that are kept, so a new variant is
/// logged until somebody decides otherwise; the other mistake would lose data.
/// `tests/event_coverage.rs` checks it against what `apply` actually writes.
pub fn projects(event: &Event) -> bool {
    !matches!(
        event,
        Event::PlayerOnline { .. }
            | Event::PlayerOffline { .. }
            | Event::RoomCreated { .. }
            | Event::RoomClosed { .. }
            | Event::ChatPosted { .. }
            | Event::MatchStarted { .. }
            | Event::MatchEndedEarly { .. }
            | Event::TeamMismatch { .. }
            | Event::ShutdownRequested { .. }
            | Event::BannedWordUsed { .. }
    )
}

/// Rows in `chat_log` older than this are purged when [`purge_chat_log`] runs.
/// **Chosen**: no capture or reference establishes a retention window, since
/// this is server-operator policy rather than protocol; a month is long
/// enough to review a report and short enough not to grow without bound.
pub const DEFAULT_CHAT_RETENTION_SECS: i64 = 30 * 24 * 60 * 60;

/// Apply one event within an open transaction.
fn apply_event(tx: &rusqlite::Transaction<'_>, event: &Event) -> rusqlite::Result<()> {
    match event {
        // Counted with the World's own rule, from the record the World
        // counted. See `pes_world::records`.
        Event::MatchCompleted {
            match_id,
            home,
            away,
            score,
            record: Some(record),
        } => {
            let detail = serde_json::to_string(record).map_err(json_err)?;
            tx.execute(
                "INSERT OR IGNORE INTO matches
                   (match_id, home_profile, away_profile, score_home, score_away, detail)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    match_id.get() as i64,
                    home.get(),
                    away.get(),
                    score.0,
                    score.1,
                    detail
                ],
            )?;
            for profile in record.participants() {
                let mut s = stats_of(tx, profile.get())?;
                s.apply(record, profile);
                write_stats(tx, profile.get(), &s)?;
            }
        }
        // A match logged before its record was carried: the score is all
        // there is, and it decides.
        Event::MatchCompleted {
            match_id,
            home,
            away,
            score,
            record: None,
        } => {
            let (h, a) = (score.0 as i64, score.1 as i64);
            // A match id is unique, so re-applying a batch cannot duplicate a row
            // even if the checkpoint guard is bypassed.
            tx.execute(
                "INSERT OR IGNORE INTO matches
                   (match_id, home_profile, away_profile, score_home, score_away)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![match_id.get() as i64, home.get(), away.get(), h, a],
            )?;

            let outcome = |mine: i64, theirs: i64| -> (i64, i64, i64) {
                match mine.cmp(&theirs) {
                    std::cmp::Ordering::Greater => (1, 0, 0),
                    std::cmp::Ordering::Equal => (0, 1, 0),
                    std::cmp::Ordering::Less => (0, 0, 1),
                }
            };
            for (profile, mine, theirs) in [(home.get(), h, a), (away.get(), a, h)] {
                let (w, d, l) = outcome(mine, theirs);
                tx.execute(
                    "INSERT INTO profile_stats
                       (profile, played, won, drawn, lost, goals_for, goals_against)
                     VALUES (?1, 1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(profile) DO UPDATE SET
                       played        = played + 1,
                       won           = won + ?2,
                       drawn         = drawn + ?3,
                       lost          = lost + ?4,
                       goals_for     = goals_for + ?5,
                       goals_against = goals_against + ?6",
                    params![profile, w, d, l, mine, theirs],
                )?;
            }
        }
        Event::MatchAbandoned { match_id, by, .. } => {
            tx.execute(
                "UPDATE matches SET abandoned_by = ?2 WHERE match_id = ?1",
                params![match_id.get() as i64, by.get()],
            )?;
            tx.execute(
                "INSERT INTO profile_stats (profile, disconnects) VALUES (?1, 1)
                 ON CONFLICT(profile) DO UPDATE SET disconnects = disconnects + 1",
                params![by.get()],
            )?;
            // Dated when stored: the event carries no time of its own.
            tx.execute(
                "INSERT INTO disconnect_log (profile, at) VALUES (?1, CAST(strftime('%s', 'now') AS INTEGER))",
                params![by.get()],
            )?;
        }
        Event::MatchTeamsRecorded {
            match_id,
            home,
            away,
        } => {
            let detail: Option<String> = tx
                .query_row(
                    "SELECT detail FROM matches WHERE match_id = ?1",
                    params![match_id.get() as i64],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();
            let Some(detail) = detail else { return Ok(()) };
            let mut record: pes_world::records::MatchRecord =
                serde_json::from_str(&detail).map_err(json_err)?;
            record.home.team = home.or(record.home.team);
            record.away.team = away.or(record.away.team);
            tx.execute(
                "UPDATE matches SET detail = ?2 WHERE match_id = ?1",
                params![
                    match_id.get() as i64,
                    serde_json::to_string(&record).map_err(json_err)?
                ],
            )?;
        }
        // --- The social graph ---
        //
        // Every one of these is written so that applying it twice is applying it
        // once. That is not belt and braces: `Storage::apply` is required to be
        // idempotent, recovery replays the log from its start, and the
        // checkpoint guard is the only other thing standing between a replay and
        // a duplicate row.
        Event::ProfileTitled { profile, title } => {
            tx.execute(
                "INSERT INTO profile_titles (profile, title) VALUES (?1, ?2) \
                 ON CONFLICT(profile) DO UPDATE SET title = excluded.title",
                rusqlite::params![profile.0, title],
            )?;
        }
        Event::ProfileChosen { user, profile } => {
            tx.execute(
                "INSERT INTO last_profiles (user, profile) VALUES (?1, ?2) \
                 ON CONFLICT(user) DO UPDATE SET profile = excluded.profile",
                rusqlite::params![user.0, profile.0],
            )?;
        }
        Event::ProfileCreated {
            profile,
            user,
            name,
            slot,
        } => {
            // Stored in the slot the client named. A repeated event for the
            // same id and account is a replay, not a second profile, and only
            // refreshes the name.
            //
            // The same id for a different account is never a replay: it is an
            // id handed out twice, which a World not seeded from this table
            // does. Moving the row would move a player to somebody else's
            // account without a word, so the stored owner wins and the event is
            // reported instead.
            let changed = tx.execute(
                "INSERT INTO profiles (profile, user, name, slot) \
                 VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT(profile) DO UPDATE SET name = excluded.name \
                 WHERE profiles.user = excluded.user",
                rusqlite::params![profile.0, user.0, name, slot],
            )?;
            if changed == 0 {
                tracing::warn!(
                    profile = profile.0,
                    user = user.0,
                    %name,
                    "a profile id another account already owns was created again; \
                     the stored owner is kept",
                );
            }
        }
        Event::ProfileDeleted { profile, user } => {
            // Only the owner's row, by the same rule as creation: an id another
            // account holds is not this account's to delete.
            let removed = tx.execute(
                "DELETE FROM profiles WHERE profile = ?1 AND user = ?2",
                rusqlite::params![profile.0, user.0],
            )?;
            if removed > 0 {
                tx.execute(
                    "DELETE FROM profile_data WHERE profile = ?1",
                    rusqlite::params![profile.0],
                )?;
            }
        }
        // A later save under the same key replaces the earlier one, which is
        // also what makes a replay harmless: the same record applied twice
        // leaves the one record.
        Event::ProfileDataSaved {
            profile,
            key,
            fields,
        } => {
            let text = serde_json::to_string(fields)
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
            tx.execute(
                "INSERT INTO profile_data (profile, key, fields) VALUES (?1, ?2, ?3)
                 ON CONFLICT(profile, key) DO UPDATE SET fields = excluded.fields",
                params![profile.0, key, text],
            )?;
        }
        // A finished record moves to its own table, so a replay of the same
        // event does not list the competition twice.
        Event::CompetitionSaved {
            title,
            compe,
            record: Some(record),
        } if record.finished => {
            let key =
                pes_world::competition::storage_key(pes_proto::Title::from_str(title), *compe);
            let text = serde_json::to_string(record)
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
            tx.execute("DELETE FROM competitions WHERE compe_id = ?1", params![key])?;
            tx.execute(
                "DELETE FROM finished_competitions WHERE compe_id = ?1",
                params![key],
            )?;
            tx.execute(
                "INSERT INTO finished_competitions (compe_id, record) VALUES (?1, ?2)",
                params![key, text],
            )?;
            tx.execute(
                "DELETE FROM finished_competitions WHERE seq <= \
                 (SELECT MAX(seq) FROM finished_competitions) - ?1",
                params![pes_world::competition::FINISHED_KEPT as i64],
            )?;
        }
        // The whole record each time, so a replay leaves the last one.
        Event::CompetitionSaved {
            title,
            compe,
            record: Some(record),
        } => {
            let key =
                pes_world::competition::storage_key(pes_proto::Title::from_str(title), *compe);
            let text = serde_json::to_string(record)
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
            tx.execute(
                "INSERT INTO competitions (compe_id, record) VALUES (?1, ?2)
                 ON CONFLICT(compe_id) DO UPDATE SET record = excluded.record",
                params![key, text],
            )?;
        }
        Event::CompetitionSaved {
            title,
            compe,
            record: None,
        } => {
            tx.execute(
                "DELETE FROM competitions WHERE compe_id = ?1",
                params![pes_world::competition::storage_key(
                    pes_proto::Title::from_str(title),
                    *compe
                )],
            )?;
        }
        Event::FriendAdded { a, b } => {
            let (low, high) = ordered_pair(a.0, b.0);
            tx.execute(
                "INSERT OR IGNORE INTO friends (low, high) VALUES (?1, ?2)",
                params![low, high],
            )?;
        }
        Event::FriendRemoved { a, b } => {
            let (low, high) = ordered_pair(a.0, b.0);
            tx.execute(
                "DELETE FROM friends WHERE low = ?1 AND high = ?2",
                params![low, high],
            )?;
        }
        Event::PlayerBlocked { by, target } => {
            tx.execute(
                "INSERT OR IGNORE INTO blocks (blocker, blocked) VALUES (?1, ?2)",
                params![by.0, target.0],
            )?;
        }
        Event::PlayerUnblocked { by, target } => {
            tx.execute(
                "DELETE FROM blocks WHERE blocker = ?1 AND blocked = ?2",
                params![by.0, target.0],
            )?;
        }
        Event::PlayerFollowed { by, target } => {
            // A new follow starts unlocked; a replayed one keeps its lock.
            tx.execute(
                "INSERT OR IGNORE INTO follows (follower, followed, locked) VALUES (?1, ?2, 0)",
                params![by.0, target.0],
            )?;
        }
        Event::PlayerUnfollowed { by, target } => {
            tx.execute(
                "DELETE FROM follows WHERE follower = ?1 AND followed = ?2",
                params![by.0, target.0],
            )?;
        }
        Event::FollowLockChanged { by, target, locked } => {
            tx.execute(
                "UPDATE follows SET locked = ?3 WHERE follower = ?1 AND followed = ?2",
                params![by.0, target.0, *locked as i64],
            )?;
        }
        Event::MatchRejectAdded { by, target, list } => {
            tx.execute(
                "INSERT OR IGNORE INTO match_rejects (rejecter, rejected, list) VALUES (?1, ?2, ?3)",
                params![by.0, target.0, reject_list_name(*list)],
            )?;
        }
        Event::MatchRejectRemoved { by, target, list } => {
            tx.execute(
                "DELETE FROM match_rejects WHERE rejecter = ?1 AND rejected = ?2 AND list = ?3",
                params![by.0, target.0, reject_list_name(*list)],
            )?;
        }
        Event::SeasonClosed {
            season,
            rows,
            closed_at,
        } => {
            tx.execute(
                "INSERT OR IGNORE INTO season_dates (season, closed_at) VALUES (?1, ?2)",
                params![season, closed_at],
            )?;
            for row in rows {
                tx.execute(
                    "INSERT OR IGNORE INTO season_history
                       (season, pool, profile, name, position, points, games, won, lost, drawn, disconnects)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        season, row.pool, row.profile.get(), row.name, row.position, row.points, row.games,
                        row.won, row.lost, row.drawn, row.disconnects
                    ],
                )?;
                let s = stats_of(tx, row.profile.get())?;
                write_stats(tx, row.profile.get(), &s.new_season())?;
            }
        }
        Event::CupSaved { cup } => {
            let detail = serde_json::to_string(cup).map_err(json_err)?;
            tx.execute(
                "INSERT INTO cups (cup_id, detail) VALUES (?1, ?2)
                 ON CONFLICT(cup_id) DO UPDATE SET detail = ?2",
                params![i64::from(cup.id), detail],
            )?;
        }
        Event::CupDeleted { cup } => {
            tx.execute(
                "DELETE FROM cups WHERE cup_id = ?1",
                params![i64::from(*cup)],
            )?;
        }
        Event::PublicProfileChanged {
            profile,
            favourite_team,
            favourite_player,
            intro,
        } => {
            tx.execute(
                "INSERT INTO public_profiles (profile, favourite_team, favourite_player, intro)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(profile) DO UPDATE SET
                   favourite_team = ?2, favourite_player = ?3, intro = ?4",
                params![profile.0, favourite_team, favourite_player, intro],
            )?;
        }
        Event::MailSent {
            mail,
            from,
            to,
            subject,
            body,
            sent_at,
        } => {
            // A mail id is unique, so a replay cannot write it twice, and it
            // cannot resurrect a copy a later delete removed: the delete comes
            // after it in the same log.
            tx.execute(
                "INSERT OR IGNORE INTO mail
                   (mail_id, from_profile, to_profile, subject, body, sent_at, in_inbox, in_sent)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, 1)",
                params![mail.0, from.0, to.0, subject, body, *sent_at as i64],
            )?;
        }
        Event::MailDeleted { mail, folder } => {
            let column = match folder {
                pes_world::model::MailFolder::Inbox => "in_inbox",
                pes_world::model::MailFolder::Sent => "in_sent",
            };
            tx.execute(
                &format!("UPDATE mail SET {column} = 0 WHERE mail_id = ?1"),
                params![mail.0],
            )?;
            tx.execute(
                "DELETE FROM mail WHERE mail_id = ?1 AND in_inbox = 0 AND in_sent = 0",
                params![mail.0],
            )?;
        }

        Event::MailRead { mail } => {
            tx.execute(
                "UPDATE mail SET read = 1 WHERE mail_id = ?1",
                params![mail.0],
            )?;
        }

        // --- Groups ---
        Event::GroupCreated { group, by, name } => {
            // Insert, never replace: an existing row under this id is a replay
            // of this same event or a group from an earlier process, and
            // writing over the second would hand one community's history to
            // another. The World is seeded past every stored id, so the second
            // is reported rather than expected.
            let added = tx.execute(
                "INSERT OR IGNORE INTO groups (group_id, name, owner, disbanded)
                 VALUES (?1, ?2, ?3, 0)",
                params![group.0, name, by.0],
            )?;
            if added == 0 {
                let same: bool = tx.query_row(
                    "SELECT name = ?2 AND owner = ?3 FROM groups WHERE group_id = ?1",
                    params![group.0, name, by.0],
                    |r| r.get(0),
                )?;
                if !same {
                    tracing::warn!(
                        group = group.0,
                        %name,
                        "a group id storage already holds was created again; \
                         the stored group is kept",
                    );
                    return Ok(());
                }
            }
            // The founder is a member, and its leader, which is the role the
            // World gives a creator. Leaving them out made a group whose owner
            // was not in it, which the member list then disagreed with.
            tx.execute(
                "INSERT OR IGNORE INTO group_members (group_id, user_id, role)
                 VALUES (?1, ?2, ?3)",
                params![group.0, by.0, ROLE_LEADER],
            )?;
        }
        // Joining, by either route, makes a plain member; see
        // `pes_world::groups::Groups::decide_applicant`.
        Event::GroupJoined { group, user } => {
            tx.execute(
                "INSERT OR IGNORE INTO group_members (group_id, user_id, role)
                 VALUES (?1, ?2, ?3)",
                params![group.0, user.0, ROLE_MEMBER],
            )?;
        }
        Event::GroupLeft { group, user } | Event::GroupKicked { group, user, .. } => {
            tx.execute(
                "DELETE FROM group_members WHERE group_id = ?1 AND user_id = ?2",
                params![group.0, user.0],
            )?;
            // The World closes a group its last member walks out of, so it must
            // not come back at the next start as an empty group holding a name.
            tx.execute(
                "UPDATE groups SET disbanded = 1 WHERE group_id = ?1
                 AND NOT EXISTS (SELECT 1 FROM group_members WHERE group_id = ?1)",
                params![group.0],
            )?;
        }
        Event::GroupRoleChanged { group, user, role } => {
            tx.execute(
                "UPDATE group_members SET role = ?3 WHERE group_id = ?1 AND user_id = ?2",
                params![group.0, user.0, *role as i64],
            )?;
            // A handover is two role changes, and the new leader's is the one
            // that says who leads now.
            if i64::from(*role) == ROLE_LEADER {
                tx.execute(
                    "UPDATE groups SET owner = ?2 WHERE group_id = ?1",
                    params![group.0, user.0],
                )?;
            }
        }
        Event::GroupDisbanded { group, .. } => {
            tx.execute(
                "UPDATE groups SET disbanded = 1 WHERE group_id = ?1",
                params![group.0],
            )?;
            tx.execute(
                "DELETE FROM group_members WHERE group_id = ?1",
                params![group.0],
            )?;
            tx.execute(
                "DELETE FROM group_requests WHERE group_id = ?1",
                params![group.0],
            )?;
        }
        Event::GroupApplied { group, user, at } => {
            tx.execute(
                "INSERT OR REPLACE INTO group_requests (group_id, user_id, kind, invited_by, at)
                 VALUES (?1, ?2, ?3, NULL, ?4)",
                params![group.0, user.0, GROUP_REQUEST_APPLICATION, at],
            )?;
        }
        Event::GroupApplicationClosed { group, user } => {
            tx.execute(
                "DELETE FROM group_requests WHERE group_id = ?1 AND user_id = ?2 AND kind = ?3",
                params![group.0, user.0, GROUP_REQUEST_APPLICATION],
            )?;
        }
        Event::GroupInvited {
            group,
            by,
            user,
            at,
        } => {
            tx.execute(
                "INSERT OR REPLACE INTO group_requests (group_id, user_id, kind, invited_by, at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![group.0, user.0, GROUP_REQUEST_INVITATION, by.0, at],
            )?;
        }
        Event::GroupInvitationClosed { group, user } => {
            tx.execute(
                "DELETE FROM group_requests WHERE group_id = ?1 AND user_id = ?2 AND kind = ?3",
                params![group.0, user.0, GROUP_REQUEST_INVITATION],
            )?;
        }
        Event::GroupMatchCounted { group, matches } => {
            tx.execute(
                "UPDATE groups SET matches = ?2 WHERE group_id = ?1",
                params![group.0, i64::from(*matches)],
            )?;
        }
        Event::GroupDetailsChanged {
            group,
            name,
            comment,
            recruiting,
            recruit_comment,
        } => {
            tx.execute(
                "UPDATE groups SET comment = ?2, recruiting = ?3, recruit_comment = ?4
                 WHERE group_id = ?1",
                params![group.0, comment, i64::from(*recruiting), recruit_comment],
            )?;
            if let Some(name) = name {
                tx.execute(
                    "UPDATE groups SET name = ?2 WHERE group_id = ?1",
                    params![group.0, name],
                )?;
            }
        }

        // A moderation record, unlike `Event::ChatPosted` just below the
        // wildcard this replaces for that variant: this is what the panel's
        // chat log reads back, so it is the one presence/room/chat event that
        // is actually written.
        Event::ChatLogged {
            at,
            title,
            scope,
            lobby,
            from,
            from_name,
            text,
        } => {
            // `to_profile` doubles as the row's target id: a profile for a
            // private line, a group id for a group line (both are `i32`, and
            // the column has no foreign key to enforce which). `scope` is
            // what a reader keys off to tell the two apart.
            let (scope_name, to_profile) = match scope {
                pes_world::command::ChatScope::Lobby => ("lobby", None),
                pes_world::command::ChatScope::Room => ("room", None),
                pes_world::command::ChatScope::Group { group } => ("group", Some(group.get())),
                pes_world::command::ChatScope::Private { to } => ("private", Some(to.get())),
            };
            tx.execute(
                "INSERT INTO chat_log (at, title, scope, lobby_id, from_profile, from_name, to_profile, text)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![at, title, scope_name, lobby.0, from.get(), from_name, to_profile, text],
            )?;
        }

        Event::MatchEdited { match_id, record } => match record {
            Some(record) => {
                let (h, a) = (record.home.total() as i64, record.away.total() as i64);
                tx.execute(
                    "UPDATE matches SET score_home = ?2, score_away = ?3, detail = ?4 WHERE match_id = ?1",
                    params![match_id.get() as i64, h, a, serde_json::to_string(record).map_err(json_err)?],
                )?;
            }
            None => {
                tx.execute(
                    "DELETE FROM matches WHERE match_id = ?1",
                    params![match_id.get() as i64],
                )?;
            }
        },
        Event::StatsRecounted { profile, stats } => write_stats(tx, profile.get(), stats)?,
        Event::ProfileRenamed { profile, name } => {
            tx.execute(
                "UPDATE profiles SET name = ?2 WHERE profile = ?1",
                params![profile.get(), name],
            )?;
        }
        Event::LobbiesSaved { title, lobbies } => {
            let value = serde_json::to_string(lobbies).map_err(json_err)?;
            tx.execute(
                "INSERT INTO server_settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![format!("lobbies:{title}"), value],
            )?;
        }
        Event::SettingSaved { key, value } => {
            tx.execute(
                "INSERT INTO server_settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )?;
        }
        Event::RosterHashSeen { account, roster } => {
            tx.execute(
                "INSERT INTO account_rosters (account, roster) VALUES (?1, ?2)
                 ON CONFLICT(account) DO UPDATE SET roster = excluded.roster",
                params![account.get(), roster],
            )?;
        }
        Event::LoginRecorded {
            account,
            address,
            title,
            at,
        } => {
            tx.execute(
                "INSERT INTO login_log (account, address, title, at) VALUES (?1, ?2, ?3, ?4)",
                params![account.get(), address, title, at],
            )?;
        }
        Event::LogoutRecorded {
            account,
            address,
            title,
            at,
        } => {
            tx.execute(
                "INSERT INTO login_log (account, address, title, at, kind) VALUES (?1, ?2, ?3, ?4, 'logout')",
                params![account.get(), address, title, at],
            )?;
        }

        // A mute an admin issued, so it survives a restart. Replaces any
        // earlier mute on the same account, matching the World's own map.
        Event::AccountMuted { account, until } => {
            tx.execute(
                "INSERT INTO muted_accounts (account_id, until) VALUES (?1, ?2)
                 ON CONFLICT(account_id) DO UPDATE SET until = excluded.until",
                params![account.get(), until],
            )?;
        }
        Event::AccountUnmuted { account } => {
            tx.execute(
                "DELETE FROM muted_accounts WHERE account_id = ?1",
                params![account.get()],
            )?;
        }

        // Presence, room and chat events are not persisted. They describe live
        // state rather than durable facts, and keeping them would grow the
        // database without anything reading them back.
        _ => {}
    }
    Ok(())
}

impl Storage for SqliteStorage {
    fn apply(&mut self, seq: u64, batch: &[Event]) -> Result<(), StorageError> {
        // The write lock is taken before anything is read. Totals are read,
        // changed and written back inside this transaction, so a deferred one
        // would read a snapshot another writer can then outdate, and either
        // fail on the upgrade or count from stale totals.
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(to_err)?;

        // Anything at or below the checkpoint is already stored. Replay after a
        // crash re-offers it, so this is the normal path rather than an edge case.
        let current: i64 = tx
            .query_row("SELECT seq FROM checkpoint WHERE id = 1", [], |r| r.get(0))
            .optional()
            .map_err(to_err)?
            .unwrap_or(0);
        if (seq as i64) <= current {
            return Ok(());
        }

        for event in batch {
            apply_event(&tx, event).map_err(to_err)?;
        }

        // Written inside the same transaction as the data, so a crash cannot
        // record progress for work that was not stored, or vice versa.
        tx.execute(
            "INSERT INTO checkpoint (id, seq) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET seq = ?1",
            params![seq as i64],
        )
        .map_err(to_err)?;

        tx.commit().map_err(to_err)
    }

    fn checkpoint(&mut self) -> Result<u64, StorageError> {
        let seq: i64 = self
            .conn
            .query_row("SELECT seq FROM checkpoint WHERE id = 1", [], |r| r.get(0))
            .optional()
            .map_err(to_err)?
            .unwrap_or(0);
        Ok(seq as u64)
    }

    /// `synchronous = NORMAL` leaves the latest commits in SQLite's own WAL
    /// file unsynced. A full checkpoint syncs that file, copies it into the
    /// database and syncs the database, and reports whether it got through
    /// every frame. A reader holding an older snapshot can stop it short, and
    /// that is reported as a failure so the caller tries again later.
    fn sync(&mut self) -> Result<(), StorageError> {
        let (busy, frames, copied): (i64, i64, i64) = self
            .conn
            .query_row("PRAGMA wal_checkpoint(FULL)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(to_err)?;
        if busy != 0 || frames != copied {
            return Err(StorageError::Unavailable(format!(
                "checkpoint incomplete: {copied} of {frames} frames, busy {busy}"
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod unranked_tests {
    use super::*;

    #[test]
    fn a_banned_or_deleted_account_has_no_ranked_profile() {
        let mut db = SqliteStorage::in_memory().unwrap();
        assert_eq!(db.unranked_profiles().unwrap(), Vec::<i32>::new());
        db.conn
            .execute_batch(
                "CREATE TABLE accounts (id INTEGER PRIMARY KEY, status TEXT NOT NULL);
                 INSERT INTO accounts VALUES (10, 'active'), (20, 'banned'), (30, 'deleted');",
            )
            .unwrap();
        for (profile, user) in [(1, 10), (2, 20), (3, 30)] {
            db.apply(
                profile as u64,
                &[pes_world::command::Event::ProfileCreated {
                    profile: pes_world::ids::ProfileId(profile),
                    user: pes_world::ids::UserId(user),
                    name: format!("p{profile}"),
                    slot: 0,
                }],
            )
            .unwrap();
        }
        let mut out = db.unranked_profiles().unwrap();
        out.sort();
        assert_eq!(out, vec![2, 3]);
        db.conn
            .execute_batch(
                "INSERT INTO login_log (account, address, title, at) VALUES (10, 'a', 'pes6', 100), (20, 'a', 'pes6', 900);",
            )
            .unwrap();
        assert_eq!(db.inactive_profiles(500).unwrap(), vec![1]);
    }
}

#[cfg(test)]
mod purge_tests {
    use super::*;

    #[test]
    fn old_login_disconnect_and_audit_rows_are_purged() {
        let db = SqliteStorage::in_memory().unwrap();
        db.conn
            .execute_batch(
                "INSERT INTO login_log (account, address, title, at) VALUES (1, 'a', 'pes6', 10), (1, 'a', 'pes6', 500);
                 INSERT INTO disconnect_log VALUES (1, 10), (1, 500);
                 INSERT INTO admin_audit_log (at, admin, action, target) VALUES (10, 'x', 'y', 'z');",
            )
            .unwrap();
        assert_eq!(db.purge_other_logs(600, 200).unwrap(), 3);
        let left: i64 = db
            .conn
            .query_row("SELECT count(*) FROM login_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 1);
    }
}
