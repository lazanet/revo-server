//! Where the World's events go, and what a new process reads back.
//!
//! The arrangement is `pes_storage`'s, and this module is the wiring it had
//! been missing: the World emits events, the runtime hands them over, the
//! write-ahead log makes them durable, and a projector feeds a backend
//! afterwards. Nothing here is on the hot path - the runtime's side of the
//! channel is a `try_send`.
//!
//! # Why the log and the database are two things
//!
//! The log is the durability boundary and the database is a projection of it.
//! That split is what lets the backend be slow, lag, or be missing entirely
//! without the World ever waiting: SQLite on an SD card takes tens of
//! milliseconds for a random write, and a lobby cannot pay that per goal.
//!
//! It is also what makes recovery simple. On start-up the log is replayed from
//! its beginning and every record is offered to the projector, which drops
//! whatever is at or below the checkpoint the database already holds.
//! Re-offering work is the normal path, not an edge case, which is why
//! `Storage::apply` is required to be idempotent.
//!
//! # Keeping the log short
//!
//! The database is the snapshot. Once the log passes [`COMPACT_AT`] bytes and
//! the database has confirmed every record in it, the database is synced to
//! disk and the log is rewritten without what it holds (`Wal::compact`), so a
//! start-up replays only what came after. Losing the database therefore costs
//! everything before the last compaction, where before it cost only
//! statistics; the log was never a backup of the database, and keeping it
//! whole to act as one would grow it without bound.
//!
//! Events the database ignores (presence, rooms, chat; see
//! `pes_storage_sqlite::projects`) are not logged at all. Nothing reads them
//! back, and on a busy lobby chat alone would be most of the log.
//!
//! # Order at start-up
//!
//! [`start`] replays the log into the database before it returns, and only
//! then is [`Stored`] read and the World seeded from it. In the other order a
//! database the log is ahead of is read, the World hands out profile ids the
//! log already holds, and two accounts end up claiming one player.

use std::path::Path;

use pes_storage::{Projector, ProjectorConfig, SyncPolicy, Wal};
use pes_storage_sqlite::{
    SqliteStorage, StoredGroup, StoredMail, StoredProfile, StoredProfileData,
};
use pes_world::command::Event;
use pes_world::ids::{GroupId, ProfileId, UserId};
use tokio::sync::mpsc;

/// How many turns' worth of events may be in flight before the runtime starts
/// dropping them.
///
/// Generous, because the cost of a full channel is lost history and the cost of
/// a large one is some memory. The runtime says so in the log when it drops.
const CHANNEL_DEPTH: usize = 1024;

/// fsync every this many appends. See [`SyncPolicy::EveryN`].
const SYNC_EVERY: u32 = 32;

/// Log size past which it is compacted.
///
/// Chosen. Small enough that a start-up on an SD card replays it in well under
/// a second, and large enough that compaction, which rewrites the file and
/// syncs the database, happens rarely: records average a few hundred bytes,
/// so this is on the order of ten thousand stored events.
pub const COMPACT_AT: u64 = 4 << 20;

/// Reads profiles back out of the projection.
///
/// Its own connection, because the writing one is moved into the blocking
/// drain task. SQLite in WAL mode serves a reader alongside that writer, which
/// is the mode `SqliteStorage::open` sets.
struct ProfileLookup {
    db: std::sync::Mutex<SqliteStorage>,
}

impl std::fmt::Debug for ProfileLookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProfileLookup")
    }
}

impl pes_era_keyvalue::bridge::ProfileStore for ProfileLookup {
    fn profiles_of(&self, user: UserId) -> Vec<pes_world::model::Profile> {
        let db = self.db.lock().unwrap_or_else(|e| e.into_inner());
        match db.profiles_of(user.0 as i64) {
            Ok(rows) => rows
                .into_iter()
                .map(|(id, name, slot)| {
                    let mut p = pes_world::model::Profile::new(
                        ProfileId(id),
                        user,
                        pes_world::model::Name::new(&name),
                    );
                    p.slot = slot;
                    p
                })
                .collect(),
            // An unreadable projection must not stop anyone logging in. They
            // get the same empty list a new account gets, and create a player.
            Err(e) => {
                tracing::warn!(user = user.0, error = %e, "cannot read profiles; reporting none");
                Vec::new()
            }
        }
    }
}

/// Everything a new process seeds itself from, read out of the database.
///
/// Each part that cannot be read is reported and left empty, so one unreadable
/// table costs that part and not the rest. Empty everywhere is also what a
/// first start reads, and seeding from it changes nothing.
#[derive(Debug, Default)]
pub struct Stored {
    pub profiles: Vec<StoredProfile>,
    /// Each friendship once, as storage orders the pair.
    pub friends: Vec<(u32, u32)>,
    pub blocks: Vec<(u32, u32)>,
    pub groups: Vec<StoredGroup>,
    /// (group, account, role code).
    pub group_members: Vec<(i32, u32, u8)>,
    pub max_group_id: i32,
    pub max_match_id: u64,
    pub profile_data: Vec<StoredProfileData>,
    /// (profile, title), from `Event::ProfileTitled`.
    pub profile_titles: Vec<(i32, String)>,
    /// (account, profile), from `Event::ProfileChosen`.
    pub last_profiles: Vec<(u32, i32)>,
    /// (follower, followed, locked).
    pub follows: Vec<(u32, u32, bool)>,
    /// (by, target, which list).
    pub match_rejects: Vec<(u32, u32, pes_world::model::RejectList)>,
    /// (profile, favourite team, favourite player, intro).
    pub public_profiles: Vec<(i32, String, String, String)>,
    /// Every mail either end still holds.
    pub mail: Vec<StoredMail>,
    /// Applications to groups and invitations into them still waiting on an
    /// answer.
    pub group_requests: Vec<pes_storage_sqlite::StoredGroupRequest>,
    /// Every player's match statistics, by profile.
    pub profile_stats: Vec<(i32, pes_storage_sqlite::ProfileStats)>,
    /// The matches each player's history lists, oldest first.
    pub recent_matches: Vec<pes_world::records::MatchRecord>,
    /// Competitions still being entered or played.
    pub competitions: Vec<pes_world::competition::CompetitionRecord>,
    /// Competitions that have ended, oldest first.
    pub finished_competitions: Vec<pes_world::competition::CompetitionRecord>,
    /// Every cup, finished ones included: they carry the medals.
    pub cups: Vec<pes_world::cup::Cup>,
    /// The highest closed fixed-binary season.
    pub max_season: u32,
    /// Every mute on record, whether or not it has since expired. Filtered
    /// against "now" only at [`Stored::seed_mutes`], not here, since reading
    /// [`Stored`] does not otherwise need a clock.
    pub muted_accounts: Vec<(u32, i64)>,
}

/// Read [`Stored`] from `database`.
pub fn stored(database: &str) -> Stored {
    let db = match SqliteStorage::open(database) {
        Ok(db) => db,
        Err(e) => {
            tracing::error!(%database, error = %e, "cannot read stored state; starting empty");
            return Stored::default();
        }
    };
    fn part<T: Default>(what: &str, read: Result<T, pes_storage::storage::StorageError>) -> T {
        read.unwrap_or_else(|e| {
            tracing::error!(error = %e, "cannot read stored {what}; starting without them");
            T::default()
        })
    }
    Stored {
        profiles: part("profiles", db.all_profile_owners()),
        friends: part("friends", db.all_friends()),
        blocks: part("blocks", db.all_blocks()),
        groups: part("groups", db.all_groups()),
        group_members: part("group members", db.all_group_members()),
        max_group_id: part("group ids", db.max_group_id()),
        max_match_id: part("match ids", db.max_match_id()),
        profile_data: part("player records", db.all_profile_data()),
        profile_titles: part("profile titles", db.profile_titles()),
        last_profiles: part("last selected profiles", db.last_profiles()),
        follows: part("follows", db.all_follows()),
        match_rejects: part("match rejects", db.all_match_rejects()),
        public_profiles: part("public profiles", db.all_public_profiles()),
        mail: part("mail", db.all_mail()),
        group_requests: part("group requests", db.group_requests()),
        profile_stats: part("match statistics", db.all_profile_stats()),
        recent_matches: part(
            "match history",
            db.recent_matches(pes_world::records::HISTORY_LEN),
        ),
        competitions: part("competitions", db.all_competitions()),
        finished_competitions: part("finished competitions", db.all_finished_competitions()),
        cups: part("cups", db.all_cups()),
        max_season: part("seasons", db.max_season()),
        muted_accounts: part("mutes", db.muted_accounts()),
    }
}

impl Stored {
    /// Put the World back as storage has it, before any connection.
    ///
    /// Profile names and ids, the directory of who plays as whom, friends and
    /// blocks, groups and their members, the id allocators for groups and
    /// matches, every player's match statistics and recent matches, and the
    /// competitions still being played.
    pub fn seed_world(&self, world: &mut pes_world::World) {
        world.restore_profiles(
            self.profiles
                .iter()
                .map(|p| (ProfileId(p.profile), p.name.clone())),
        );
        // Each account's title, from its profiles' tags. A PES 2017/2021
        // account is its own player id, so a tag on an id no profile row
        // names is that account's.
        let owner: std::collections::HashMap<i32, u32> =
            self.profiles.iter().map(|p| (p.profile, p.user)).collect();
        world.restore_account_titles(self.profile_titles.iter().map(|(profile, title)| {
            let user = owner.get(profile).copied().unwrap_or(*profile as u32);
            (UserId(user), title.clone())
        }));
        world.records_mut().restore_titles(
            self.profile_titles
                .iter()
                .map(|(p, t)| (ProfileId(*p), t.clone())),
        );
        world.restore_account_profiles(
            self.profiles
                .iter()
                .map(|p| (UserId(p.user), ProfileId(p.profile), p.name.clone(), p.slot)),
        );
        // Fixed-binary settings blobs, saved one per slot as hex.
        for r in &self.profile_data {
            let Some(slot) = r
                .key
                .strip_prefix(pes_world::world::SETTINGS_DATA_KEY)
                .and_then(|s| s.parse::<u8>().ok())
            else {
                continue;
            };
            let Some((_, hex)) = r.fields.iter().find(|(k, _)| k == "blob") else {
                continue;
            };
            let blob: Option<Vec<u8>> = (0..hex.len())
                .step_by(2)
                .map(|i| {
                    hex.get(i..i + 2)
                        .and_then(|h| u8::from_str_radix(h, 16).ok())
                })
                .collect();
            if let Some(blob) = blob {
                world.restore_settings(None, ProfileId(r.profile), slot, blob);
            }
        }
        // Fixed-binary comments and favourites.
        for r in self
            .profile_data
            .iter()
            .filter(|r| r.key == pes_world::world::PROFILE_EXTRAS_KEY)
        {
            let field = |k: &str| {
                r.fields
                    .iter()
                    .find(|(f, _)| f == k)
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default()
            };
            world.restore_profile_extras(
                None,
                ProfileId(r.profile),
                field("comment"),
                field("favourite_player").parse().unwrap_or(0),
                field("favourite_team").parse().unwrap_or(0),
            );
            let card = field("card");
            let card: Option<Vec<u8>> = (0..card.len())
                .step_by(2)
                .map(|i| {
                    card.get(i..i + 2)
                        .and_then(|h| u8::from_str_radix(h, 16).ok())
                })
                .collect();
            if let Some(card) = card.filter(|c| !c.is_empty()) {
                world.restore_profile_card(None, ProfileId(r.profile), card);
            }
        }
        // An account renders as the profile it last selected, or as its
        // first profile when it never selected one here; the rows come
        // ordered by account and slot, so the first seen is that.
        let chosen: std::collections::HashMap<u32, i32> =
            self.last_profiles.iter().copied().collect();
        let mut seen = std::collections::HashSet::new();
        let first = self.profiles.iter().filter(|p| seen.insert(p.user));
        world.restore_directory(first.map(|p| {
            let listed = chosen
                .get(&p.user)
                .and_then(|c| {
                    self.profiles
                        .iter()
                        .find(|q| q.user == p.user && q.profile == *c)
                })
                .unwrap_or(p);
            (
                UserId(p.user),
                ProfileId(listed.profile),
                listed.name.clone(),
            )
        }));
        // The World keeps a friendship as an edge each way and storage keeps it
        // once, so both edges come from each row.
        world.social_mut().restore(
            self.friends
                .iter()
                .flat_map(|&(a, b)| [(UserId(a), UserId(b)), (UserId(b), UserId(a))]),
            self.blocks
                .iter()
                .map(|&(by, target)| (UserId(by), UserId(target))),
        );
        world.groups_mut().restore(
            self.groups.iter().map(|g| {
                let mut group = pes_world::groups::Group::restored(
                    GroupId(g.group),
                    g.name.clone(),
                    UserId(g.owner),
                );
                group.comment = g.comment.clone();
                group.recruiting = g.recruiting;
                group.recruit_comment = g.recruit_comment.clone();
                group.matches = g.matches;
                group
            }),
            self.group_members.iter().map(|&(group, user, role)| {
                (
                    UserId(user),
                    GroupId(group),
                    pes_world::groups::GroupRole::from_code(role),
                )
            }),
        );
        world
            .groups_mut()
            .reserve_through(GroupId(self.max_group_id));
        // After the groups and memberships, which an application or an
        // invitation names.
        world.groups_mut().restore_requests(
            self.group_requests
                .iter()
                .filter(|r| r.kind == pes_storage_sqlite::GROUP_REQUEST_INVITATION)
                .filter_map(|r| {
                    Some(pes_world::groups::StandingInvite {
                        group: GroupId(r.group),
                        by: UserId(r.invited_by?),
                        to: UserId(r.user),
                        at: r.at,
                    })
                }),
            self.group_requests
                .iter()
                .filter(|r| r.kind == pes_storage_sqlite::GROUP_REQUEST_APPLICATION)
                .map(|r| (UserId(r.user), GroupId(r.group), r.at)),
        );
        world.restore_match_ids(self.max_match_id);
        world.restore_competitions(self.competitions.iter().cloned());
        world.restore_finished_competitions(self.finished_competitions.iter().cloned());
        world.restore_cups(self.cups.iter().cloned());
        world.records_mut().set_season(self.max_season + 1);
        world
            .records_mut()
            .restore_stats(self.profile_stats.iter().map(|(p, s)| (ProfileId(*p), *s)));
        world.records_mut().refresh_quintiles();
        world
            .records_mut()
            .restore_matches(self.recent_matches.iter().cloned());
        world.social_mut().restore_follows(
            self.follows
                .iter()
                .map(|&(by, target, locked)| (UserId(by), UserId(target), locked)),
        );
        world.social_mut().restore_rejects(
            self.match_rejects
                .iter()
                .map(|&(by, target, list)| (UserId(by), UserId(target), list)),
        );
        world.restore_public_profiles(self.public_profiles.iter().map(
            |(profile, team, player, intro)| {
                (
                    ProfileId(*profile),
                    pes_world::model::PublicProfile {
                        favourite_team: team.clone(),
                        favourite_player: player.clone(),
                        intro: intro.clone(),
                    },
                )
            },
        ));
        // Also what seeds the mail id allocator, so a new mail after a restart
        // does not reuse an id storage already holds.
        world.restore_mail(self.mail.iter().map(|m| {
            (
                pes_world::model::Mail {
                    id: pes_world::ids::MailId(m.id),
                    from: ProfileId(m.from),
                    from_name: pes_world::model::Name::new(&m.from_name),
                    to: ProfileId(m.to),
                    to_name: pes_world::model::Name::new(&m.to_name),
                    subject: m.subject.clone(),
                    body: m.body.clone(),
                    sent_at: m.sent_at,
                    read: m.read,
                },
                m.in_inbox,
                m.in_sent,
            )
        }));
    }

    /// Put back what key-value clients saved and read back outside the World:
    /// quick-match filters and the PES 2013 player profile.
    ///
    /// Each is keyed by the id its reader asks with. PES 2013 names a player by
    /// profile id. PES 2021 names one by `pid`, the low 32 bits of its Steam id,
    /// and its World profile is that number cast to `i32`, so it is cast back
    /// through `u32` here or an id past `i32::MAX` would come back negative.
    pub fn seed_key_value(
        &self,
        queue: &pes_era_keyvalue::matchmaking::MatchQueue,
        profiles: &pes_era_keyvalue::player_profile::PlayerProfiles,
    ) {
        use pes_era_keyvalue::matchmaking::{
            QuickMatchOption, PES2013_QUICKMATCH_KEY, PES2021_QUICKMATCH_KEY,
        };
        use pes_era_keyvalue::player_profile::PES2013_PLAYER_PROFILE_KEY;

        let record = |key: &'static str| self.profile_data.iter().filter(move |r| r.key == key);
        queue.restore_quickmatch_options(
            record(PES2013_QUICKMATCH_KEY)
                .map(|r| {
                    (
                        i64::from(r.profile),
                        QuickMatchOption::new(r.fields.clone()),
                    )
                })
                .chain(record(PES2021_QUICKMATCH_KEY).map(|r| {
                    (
                        i64::from(r.profile as u32),
                        QuickMatchOption::new(r.fields.clone()),
                    )
                })),
        );
        profiles.restore(
            record(PES2013_PLAYER_PROFILE_KEY).map(|r| (i64::from(r.profile), r.fields.clone())),
        );
    }

    /// Put back every record a player set about itself, for
    /// `pes_era_keyvalue::player_settings` to answer reads from. Each goes back
    /// under the id its reader asks with; see
    /// `pes_era_keyvalue::player_settings::stored_pid`.
    pub fn seed_player_settings(&self, store: &pes_era_keyvalue::player_settings::PlayerSettings) {
        store.restore_titles(self.profile_titles.iter().cloned());
        store.restore(
            self.profile_data
                .iter()
                .map(|r| (r.profile, r.key.clone(), r.fields.clone())),
        );
    }

    /// Put back mutes still in effect, dropping any whose `until` is at or
    /// before `now` (Unix seconds). Kept apart from [`Self::seed_world`],
    /// whose other restores need no clock, rather than threading `now`
    /// through every one of them for this alone.
    pub fn seed_mutes(&self, world: &mut pes_world::World, now: i64) {
        world.restore_mutes(
            now,
            self.muted_accounts.iter().map(|&(u, t)| (UserId(u), t)),
        );
    }
}

/// A read handle on the profile projection, for the login path.
///
/// `None` when the database cannot be opened, which is the same condition that
/// makes `start` report it is not persisting.
pub fn profile_store(
    database: &str,
) -> Option<std::sync::Arc<dyn pes_era_keyvalue::bridge::ProfileStore>> {
    match SqliteStorage::open(database) {
        Ok(db) => Some(std::sync::Arc::new(ProfileLookup {
            db: std::sync::Mutex::new(db),
        })),
        Err(e) => {
            tracing::error!(%database, error = %e, "cannot open the database to read profiles");
            None
        }
    }
}

/// A running drain.
pub struct Persistence {
    /// What to hand to [`pes_runtime::Runtime::with_event_sink`].
    pub events: mpsc::Sender<Vec<Event>>,
    /// The drain itself. It finishes once every sender is dropped and what
    /// they sent is in the log and the database, which is what a caller that
    /// needs everything written waits on.
    pub drained: tokio::task::JoinHandle<()>,
}

/// Start persisting this runtime's events.
///
/// Replays the log into the database before returning, so that by the time
/// this returns the database holds everything the log does. That is what makes
/// it safe to seed the World from [`stored`] afterwards; see the module doc.
///
/// `None` when either file cannot be opened, which is reported and not fatal. A
/// server that will not start because its database is unwritable is a worse
/// server than one that plays matches and says it is not recording them.
pub fn start(database: &str, log: &Path) -> Option<Persistence> {
    start_compacting_at(database, log, COMPACT_AT)
}

/// [`start`], compacting the log once it passes `compact_at` bytes.
pub fn start_compacting_at(database: &str, log: &Path, compact_at: u64) -> Option<Persistence> {
    let storage = match SqliteStorage::open(database) {
        Ok(s) => s,
        Err(e) => {
            tracing::error!(%database, error = %e, "cannot open the database; not persisting");
            return None;
        }
    };
    let (mut wal, replay) = match Wal::open(log, SyncPolicy::EveryN(SYNC_EVERY)) {
        Ok(pair) => pair,
        Err(e) => {
            tracing::error!(log = %log.display(), error = %e, "cannot open the event log; not persisting");
            return None;
        }
    };
    if replay.truncated {
        // Expected after a hard stop, and worth saying: it is the one case where
        // a record that reached the log did not survive.
        tracing::warn!(
            log = %log.display(),
            valid_len = replay.valid_len,
            "the event log had a partial tail; it was truncated",
        );
    }

    let mut projector = Projector::new(storage, ProjectorConfig::default());
    let checkpoint = projector.confirmed();
    // A database ahead of the log means the log was deleted or replaced. New
    // records numbered at or below the checkpoint would be taken for stored
    // ones and dropped, so the numbering starts past it.
    if checkpoint >= wal.next_seq() {
        tracing::warn!(
            log = %log.display(),
            checkpoint,
            next = wal.next_seq(),
            "the database is ahead of the event log; numbering new events past it",
        );
        wal.advance_past(checkpoint);
    }
    let mut replayed = 0usize;
    for record in &replay.records {
        if record.seq <= checkpoint {
            continue;
        }
        match serde_json::from_slice::<Event>(&record.payload) {
            Ok(event) => {
                projector.push(record.seq, event);
                replayed += 1;
            }
            // One unreadable record must not stop the rest. It means the event
            // enum changed shape under a log written by an older build, which is
            // a migration this project does not have yet.
            Err(e) => tracing::warn!(seq = record.seq, error = %e, "skipping an unreadable record"),
        }
    }
    if replayed > 0 {
        match projector.flush_all() {
            Ok(n) => tracing::info!(replayed = n, checkpoint, "replayed the event log"),
            Err((n, e)) => {
                tracing::warn!(applied = n, error = %e, "the replay did not finish")
            }
        }
    }
    tracing::info!(
        %database,
        log = %log.display(),
        checkpoint = projector.confirmed(),
        logged = replay.records.len(),
        "persistence up",
    );
    compact_if_due(&mut wal, &mut projector, compact_at);

    let (tx, rx) = mpsc::channel(CHANNEL_DEPTH);
    // A blocking task, not a normal one: every call below is blocking file I/O,
    // and `Storage` is deliberately not async for exactly that reason.
    let drained = tokio::task::spawn_blocking(move || drain(rx, wal, projector, compact_at));
    Some(Persistence {
        events: tx,
        drained,
    })
}

/// Whether an event has to reach the disk before the drain waits for more.
///
/// A player who creates a profile or saves a setting, sees it accepted, and
/// finds it gone after a crash has lost something they did by hand, where a
/// lost statistic is a number nobody typed. Both are rare, so the fsync each
/// costs is not a throughput question.
fn must_sync(event: &Event) -> bool {
    matches!(
        event,
        Event::ProfileCreated { .. } | Event::ProfileDataSaved { .. }
    )
}

/// Rewrite the log without what the database holds, once it is big enough
/// to be worth it and the database holds all of it.
///
/// Waits for an empty projector queue so the database's checkpoint is the
/// log's last record, which keeps the rewritten file down to its floor marker.
/// A database that will not sync is not trusted with the records, and the log
/// keeps them until a later attempt.
fn compact_if_due(wal: &mut Wal, projector: &mut Projector<SqliteStorage>, compact_at: u64) {
    if wal.len() < compact_at || projector.queued() > 0 {
        return;
    }
    if let Err(e) = projector.sync_storage() {
        tracing::warn!(error = %e, "the database did not sync; not compacting the event log yet");
        return;
    }
    let before = wal.len();
    match wal.compact(projector.confirmed()) {
        Ok(kept) => tracing::info!(
            before,
            after = wal.len(),
            kept,
            through = projector.confirmed(),
            "compacted the event log",
        ),
        Err(e) => tracing::warn!(error = %e, "the event log did not compact"),
    }
}

/// Append, project, repeat, until the runtime is gone.
fn drain(
    mut rx: mpsc::Receiver<Vec<Event>>,
    mut wal: Wal,
    mut projector: Projector<SqliteStorage>,
    compact_at: u64,
) {
    while let Some(batch) = rx.blocking_recv() {
        let mut sync_now = false;
        for event in batch {
            if !pes_storage_sqlite::projects(&event) {
                continue;
            }
            let payload = match serde_json::to_vec(&event) {
                Ok(p) => p,
                Err(e) => {
                    tracing::error!(error = %e, "an event will not serialise; dropping it");
                    continue;
                }
            };
            match wal.append(&payload) {
                // The sequence number is the log's, so the projector and the
                // database agree on what "already stored" means across restarts.
                Ok(seq) => {
                    sync_now |= must_sync(&event);
                    projector.push(seq, event);
                }
                Err(e) => {
                    tracing::error!(error = %e, "cannot append to the event log; dropping");
                    continue;
                }
            }
        }
        let synced = if sync_now {
            wal.sync()
        } else {
            wal.maybe_sync()
        };
        if let Err(e) = synced {
            tracing::warn!(error = %e, "the event log did not sync");
        }
        // Everything queued, every turn. The batching that `ProjectorConfig`
        // exists for still applies inside `flush_all`, which goes a batch at a
        // time; what this avoids is holding events back waiting for a batch to
        // fill on a server nobody is playing on.
        match projector.flush_all() {
            Ok(_) => compact_if_due(&mut wal, &mut projector, compact_at),
            Err((applied, e)) => tracing::warn!(
                applied,
                queued = projector.queued(),
                failures = projector.failures(),
                error = %e,
                "the database is behind; the event log still has these",
            ),
        }
    }
    // The runtime is gone. Get what is queued to disk before the process does.
    if let Err(e) = wal.sync() {
        tracing::warn!(error = %e, "the event log did not sync on shutdown");
    }
    match projector.flush_all() {
        Ok(n) if n > 0 => tracing::info!(applied = n, "flushed the last events on shutdown"),
        Ok(_) => {}
        Err((applied, e)) => tracing::warn!(applied, error = %e, "shutdown flush incomplete"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_storage::storage::Storage;
    use pes_world::command::Command;
    use pes_world::model::{Account, Name, RelayPolicy};
    use pes_world::{ConnId, World};

    fn files() -> (tempfile::TempDir, String, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("a temp dir");
        let database = dir.path().join("pes.db").to_string_lossy().into_owned();
        let log = dir.path().join("pes.db.events");
        (dir, database, log)
    }

    fn created(profile: i32, user: u32, name: &str) -> Event {
        Event::ProfileCreated {
            profile: ProfileId(profile),
            user: UserId(user),
            name: name.into(),
            slot: 0,
        }
    }

    /// Everything the drain was handed is in the database once it finishes,
    /// and a second process opening the same files finds it.
    #[tokio::test]
    async fn events_survive_a_restart() {
        let (_dir, database, log) = files();
        let first = start(&database, &log).expect("persisting");
        first
            .events
            .send(vec![
                created(1, 10, "alice"),
                Event::ProfileDataSaved {
                    profile: ProfileId(1),
                    key: "pes2013.quickmatch".into(),
                    fields: vec![("is_rating".into(), "1".into())],
                },
                Event::FriendAdded {
                    a: UserId(10),
                    b: UserId(20),
                },
                Event::GroupCreated {
                    group: GroupId(3),
                    by: UserId(10),
                    name: "House".into(),
                },
            ])
            .await
            .expect("sent");
        drop(first.events);
        first.drained.await.expect("the drain finished");

        let second = start(&database, &log).expect("persisting again");
        let state = stored(&database);
        assert_eq!(state.profiles.len(), 1);
        assert_eq!(state.profiles[0].name, "alice");
        assert_eq!(state.friends, vec![(10, 20)]);
        assert_eq!(state.groups.len(), 1);
        assert_eq!(state.profile_data.len(), 1);
        drop(second.events);
        second.drained.await.expect("the drain finished");
    }

    /// A mute survives a restart, and dropping it past its own `until` (what
    /// [`Stored::seed_mutes`] does with the wall clock at start-up) is what
    /// actually clears it rather than reinstating an expired mute forever.
    #[tokio::test]
    async fn a_mute_survives_a_restart_and_is_dropped_once_expired() {
        let (_dir, database, log) = files();
        let first = start(&database, &log).expect("persisting");
        first
            .events
            .send(vec![Event::AccountMuted {
                account: UserId(1),
                until: 1_000,
            }])
            .await
            .expect("sent");
        drop(first.events);
        first.drained.await.expect("the drain finished");

        let state = stored(&database);
        assert_eq!(state.muted_accounts, vec![(1, 1_000)]);

        // Whether a seeded mute actually applies is checked the same way
        // `pes-world`'s own admin tests do: through a real chat command, not
        // a peek at private state.
        let muted_rejects_chat = |world: &mut World| -> bool {
            use pes_world::model::{Account, Name, Profile, RelayPolicy};
            let conn = pes_world::ConnId(1);
            world.apply(Command::Connected {
                conn,
                title: pes_proto::Title::Pes2021,
            });
            world.apply(Command::Authenticated {
                conn,
                account: Account {
                    id: UserId(1),
                    display_name: Name::new("one"),
                    external_id: None,
                    relay: RelayPolicy::Direct,
                },
                profiles: vec![Profile::new(ProfileId(1), UserId(1), Name::new("one"))],
            });
            world.apply(Command::SelectProfile {
                conn,
                profile: ProfileId(1),
            });
            world.apply(Command::EnterLobby {
                conn,
                lobby: pes_world::ids::LobbyId(1),
            });
            world.set_now(500);
            let out = world.apply(Command::Chat {
                conn,
                text: "hi".into(),
            });
            out.effects.iter().any(|e| {
                matches!(
                    e,
                    pes_world::Effect::Send {
                        message: pes_world::Message::Rejected {
                            reason: pes_world::command::Reject::Muted,
                            ..
                        },
                        ..
                    }
                )
            })
        };

        let lobbies = [pes_world::LobbyConfig {
            id: pes_world::ids::LobbyId(1),
            name: "Lobby 1".into(),
            capacity: 100,
            max_rooms: 8,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: pes_proto::Title::Pes2021,
        }];

        let mut still_muted = World::new(lobbies.clone());
        state.seed_mutes(&mut still_muted, 500);
        assert!(
            muted_rejects_chat(&mut still_muted),
            "a mute seeded before its expiry still applies"
        );

        let mut past_expiry = World::new(lobbies);
        state.seed_mutes(&mut past_expiry, 1_500);
        assert!(
            !muted_rejects_chat(&mut past_expiry),
            "an expired mute is not restored"
        );
    }

    /// An unmute deletes the stored row, so a restart after it does not bring
    /// the mute back.
    #[tokio::test]
    async fn unmuting_removes_the_stored_row() {
        let (_dir, database, log) = files();
        let first = start(&database, &log).expect("persisting");
        first
            .events
            .send(vec![
                Event::AccountMuted {
                    account: UserId(1),
                    until: 1_000_000,
                },
                Event::AccountUnmuted { account: UserId(1) },
            ])
            .await
            .expect("sent");
        drop(first.events);
        first.drained.await.expect("the drain finished");

        assert!(stored(&database).muted_accounts.is_empty());
    }

    /// A spread of what a lobby stores, with the live-state events a lobby
    /// also emits mixed in.
    fn a_session() -> Vec<Vec<Event>> {
        use pes_world::ids::{LobbyId, MailId};
        vec![
            vec![created(1, 10, "alice"), created(2, 20, "bob")],
            vec![
                Event::PlayerOnline {
                    profile: ProfileId(1),
                },
                Event::ChatPosted {
                    lobby: LobbyId(1),
                    from: ProfileId(1),
                    text: "hello".into(),
                },
                Event::FriendAdded {
                    a: UserId(10),
                    b: UserId(20),
                },
                Event::GroupCreated {
                    group: GroupId(3),
                    by: UserId(10),
                    name: "House".into(),
                },
            ],
            vec![
                Event::ProfileDataSaved {
                    profile: ProfileId(1),
                    key: "pes2013.quickmatch".into(),
                    fields: vec![("is_rating".into(), "1".into())],
                },
                Event::MailSent {
                    mail: MailId(5),
                    from: ProfileId(1),
                    to: ProfileId(2),
                    subject: "s".into(),
                    body: "b".into(),
                    sent_at: 9,
                },
                Event::PlayerOffline {
                    profile: ProfileId(1),
                },
            ],
        ]
    }

    async fn run(database: &str, log: &Path, compact_at: u64, batches: Vec<Vec<Event>>) {
        let p = start_compacting_at(database, log, compact_at).expect("persisting");
        for batch in batches {
            p.events.send(batch).await.expect("sent");
        }
        drop(p.events);
        p.drained.await.expect("the drain finished");
    }

    /// A log compacted down to nothing restores the same state as one that
    /// kept every record, and keeps numbering past what it compacted, so an
    /// event logged after compaction is stored and not taken for one the
    /// database already has.
    #[tokio::test]
    async fn compaction_and_a_restart_restore_the_same_state() {
        let (_kept_dir, kept_db, kept_log) = files();
        let (_compact_dir, compact_db, compact_log) = files();

        run(&kept_db, &kept_log, u64::MAX, a_session()).await;
        run(&compact_db, &compact_log, 1, a_session()).await;
        assert_eq!(
            std::fs::metadata(&compact_log).expect("a log").len(),
            pes_storage::wal::RECORD_HEADER_LEN as u64,
            "only the floor marker is left",
        );
        assert_eq!(
            format!("{:?}", stored(&compact_db)),
            format!("{:?}", stored(&kept_db))
        );

        let after = || vec![vec![created(3, 30, "carol")]];
        run(&kept_db, &kept_log, u64::MAX, after()).await;
        run(&compact_db, &compact_log, 1, after()).await;
        // A restart that neither logs nor compacts anything, so what is read
        // is what the previous process left.
        run(&compact_db, &compact_log, u64::MAX, Vec::new()).await;

        let state = stored(&compact_db);
        assert_eq!(format!("{state:?}"), format!("{:?}", stored(&kept_db)));
        assert_eq!(
            state.profiles.len(),
            3,
            "the event after compaction was stored"
        );
    }

    /// The database is the snapshot a compacted log leans on, so losing the log
    /// must not make the next process number its events from 1.
    #[tokio::test]
    async fn a_lost_log_does_not_restart_the_numbering() {
        let (_dir, database, log) = files();
        run(&database, &log, u64::MAX, a_session()).await;
        std::fs::remove_file(&log).expect("removed");
        run(
            &database,
            &log,
            u64::MAX,
            vec![vec![created(3, 30, "carol")]],
        )
        .await;
        assert_eq!(stored(&database).profiles.len(), 3);
    }

    /// Presence and chat change nothing a restart reads, so they cost no log.
    #[tokio::test]
    async fn live_state_is_not_logged() {
        use pes_world::ids::LobbyId;
        let (_dir, database, log) = files();
        run(
            &database,
            &log,
            u64::MAX,
            vec![vec![
                Event::PlayerOnline {
                    profile: ProfileId(1),
                },
                Event::ChatPosted {
                    lobby: LobbyId(1),
                    from: ProfileId(1),
                    text: "hi".into(),
                },
                Event::PlayerOffline {
                    profile: ProfileId(1),
                },
            ]],
        )
        .await;
        assert!(Wal::replay(&log).expect("readable").records.is_empty());
    }

    /// A match finished before a restart is counted and listed after it: the
    /// log, the projection and the seeding agree.
    #[tokio::test]
    async fn match_records_survive_a_restart() {
        use pes_world::command::MatchEndReason;
        use pes_world::model::{Period, Side};
        use pes_world::records::{MatchRecord, MatchSide};

        let (_dir, database, log) = files();
        let side = |p: i32, goals| MatchSide {
            profile: ProfileId(p),
            name: format!("p{p}"),
            team: Some(3),
            goals,
            progress: None,
        };
        let record = MatchRecord {
            match_id: pes_world::ids::MatchId(9),
            date: 1_790_000_000,
            home: side(1, [0, 2, 0, 0, 0]),
            away: side(2, [1, 0, 0, 0, 0]),
            winner: Some(Side::Home),
            reason: MatchEndReason::Normal,
            abandoned_by: None,
            last_period: Period::SecondHalf,
            duration: 0,
            started_at: 0,
            extras: Vec::new(),
            ranked: true,
            coop: None,
            season: 0,
            extra: None,
        };
        let first = start(&database, &log).expect("persisting");
        first
            .events
            .send(vec![Event::MatchCompleted {
                match_id: record.match_id,
                home: ProfileId(1),
                away: ProfileId(2),
                score: (2, 1),
                record: Some(Box::new(record.clone())),
            }])
            .await
            .expect("sent");
        drop(first.events);
        first.drained.await.expect("the drain finished");

        let second = start(&database, &log).expect("persisting again");
        let state = stored(&database);
        let mut world = World::new([]);
        state.seed_world(&mut world);
        let conn = ConnId(1);
        world.apply(Command::Connected {
            conn,
            title: pes_proto::Title::Pes2013,
        });
        let out = world.apply(Command::GetPlayerRecord {
            conn,
            profile: ProfileId(2),
            view: pes_world::records::RecordView::MatchResults,
        });
        let read = out
            .effects
            .into_iter()
            .find_map(|e| match e {
                pes_world::Effect::Send {
                    message: pes_world::Message::PlayerRecord(r),
                    ..
                } => Some(*r),
                _ => None,
            })
            .expect("answered");
        assert_eq!(
            (read.stats.played, read.stats.lost, read.stats.goals_for),
            (1, 1, 1)
        );
        assert_eq!(read.matches, vec![record]);
        assert_eq!(read.name, "p2", "named from the match it played");
        drop(second.events);
        second.drained.await.expect("the drain finished");
    }

    /// An account is listed as the profile it last selected after a restart,
    /// not as its first: a friend made while it played its second profile
    /// stays listed (and removable) as that profile.
    #[tokio::test]
    async fn an_account_is_listed_as_the_profile_it_last_selected() {
        let (_dir, database, log) = files();
        let first = start(&database, &log).expect("persisting");
        let second_slot = Event::ProfileCreated {
            profile: ProfileId(2),
            user: UserId(10),
            name: "fivec".into(),
            slot: 1,
        };
        first
            .events
            .send(vec![
                created(1, 10, "fiveb"),
                second_slot,
                created(3, 20, "other"),
                Event::ProfileChosen {
                    user: UserId(10),
                    profile: ProfileId(2),
                },
            ])
            .await
            .expect("sent");
        drop(first.events);
        first.drained.await.expect("the drain finished");

        let state = stored(&database);
        let mut world = World::new([]);
        state.seed_world(&mut world);
        assert_eq!(
            world.listed_as(UserId(10)),
            Some(ProfileId(2)),
            "the last selected"
        );
        assert_eq!(
            world.listed_as(UserId(20)),
            Some(ProfileId(3)),
            "never selected: the first"
        );
    }

    /// A log ahead of the database - a crash after the append and before the
    /// projection - is replayed before anything is read, so the World is
    /// seeded past the ids the log holds and does not hand one out again.
    #[tokio::test]
    async fn a_log_ahead_of_the_database_seeds_ids_after_replay() {
        let (_dir, database, log) = files();
        {
            let (mut wal, _) = Wal::open(&log, SyncPolicy::Always).expect("a log");
            for event in [created(1, 10, "alice"), created(2, 20, "bob")] {
                wal.append(&serde_json::to_vec(&event).expect("serialises"))
                    .expect("appended");
            }
        }
        // The database has the first record only.
        {
            let mut db = SqliteStorage::open(&database).expect("a database");
            db.apply(1, &[created(1, 10, "alice")]).expect("applied");
        }

        let persistence = start(&database, &log).expect("persisting");
        let state = stored(&database);
        let mut world = World::new([]);
        state.seed_world(&mut world);

        let conn = ConnId(1);
        world.apply(Command::Connected {
            conn,
            title: pes_proto::Title::Pes2013,
        });
        world.apply(Command::Authenticated {
            conn,
            account: Account {
                id: UserId(30),
                display_name: Name::new("carol"),
                external_id: None,
                relay: RelayPolicy::Direct,
            },
            profiles: Vec::new(),
        });
        let out = world.apply(Command::CreateProfile {
            conn,
            slot: 0,
            name: "carol".into(),
        });
        let id = out
            .events
            .iter()
            .find_map(|e| match e {
                Event::ProfileCreated { profile, .. } => Some(*profile),
                _ => None,
            })
            .expect("created");
        assert!(
            id.get() > 2,
            "profile id {} is one the log already held",
            id.get()
        );
        assert!(
            world.name_taken("BOB"),
            "the replayed player's name is taken"
        );

        drop(persistence.events);
        persistence.drained.await.expect("the drain finished");
    }

    /// Friendship comes back both ways and a stored group keeps its id.
    #[test]
    fn the_world_is_seeded_with_the_social_graph_and_groups() {
        let state = Stored {
            profiles: vec![
                StoredProfile {
                    profile: 5,
                    user: 1,
                    name: "one".into(),
                    slot: 0,
                },
                StoredProfile {
                    profile: 6,
                    user: 2,
                    name: "two".into(),
                    slot: 0,
                },
            ],
            friends: vec![(1, 2)],
            groups: vec![StoredGroup {
                group: 4,
                name: "House".into(),
                owner: 1,
                comment: "hi".into(),
                recruiting: 0,
                recruit_comment: String::new(),
                matches: 7,
            }],
            group_members: vec![(4, 1, 3)],
            max_group_id: 9,
            max_match_id: 3,
            group_requests: vec![pes_storage_sqlite::StoredGroupRequest {
                group: 4,
                user: 3,
                kind: pes_storage_sqlite::GROUP_REQUEST_APPLICATION,
                invited_by: None,
                at: 100,
            }],
            ..Stored::default()
        };
        let mut world = World::new([]);
        state.seed_world(&mut world);
        assert_eq!(
            world.groups_mut().applicants(GroupId(4)),
            vec![UserId(3)],
            "a waiting application comes back"
        );
        assert!(world.social_mut().are_friends(UserId(1), UserId(2)));
        assert!(world.social_mut().are_friends(UserId(2), UserId(1)));
        let groups = world.groups_mut();
        assert_eq!(
            groups.get(GroupId(4)).map(|g| g.comment.as_str()),
            Some("hi")
        );
        assert_eq!(groups.get(GroupId(4)).map(|g| g.matches), Some(7));
        assert_eq!(groups.group_of(UserId(1)), Some(GroupId(4)));
        assert_eq!(groups.create(UserId(2), "Fresh".into()), Ok(GroupId(10)));
    }

    /// Follows, refusals, profile text and mail come back, and a new mail
    /// takes an id past every stored one.
    #[test]
    fn the_world_is_seeded_with_follows_refusals_profiles_and_mail() {
        use pes_world::model::{MailFolder, RejectList};
        let state = Stored {
            profiles: vec![
                StoredProfile {
                    profile: 1,
                    user: 1,
                    name: "one".into(),
                    slot: 0,
                },
                StoredProfile {
                    profile: 2,
                    user: 2,
                    name: "two".into(),
                    slot: 0,
                },
            ],
            follows: vec![(1, 2, true)],
            match_rejects: vec![(1, 2, RejectList::Coop)],
            public_profiles: vec![(2, "t".into(), "p".into(), "hello".into())],
            mail: vec![StoredMail {
                id: 7,
                from: 2,
                from_name: "two".into(),
                to: 1,
                to_name: "one".into(),
                subject: "s".into(),
                body: "b".into(),
                sent_at: 5,
                in_inbox: true,
                in_sent: false,
                read: false,
            }],
            ..Stored::default()
        };
        let mut world = World::new([]);
        state.seed_world(&mut world);
        assert_eq!(
            world.social_mut().following(UserId(1)).collect::<Vec<_>>(),
            vec![(UserId(2), true)]
        );
        assert!(world
            .social_mut()
            .has_rejected(UserId(1), UserId(2), RejectList::Coop));
        assert_eq!(
            world.public_profile(ProfileId(2)).map(|p| p.intro.as_str()),
            Some("hello")
        );

        let conn = pes_world::ConnId(1);
        world.apply(Command::Connected {
            conn,
            title: pes_proto::Title::Pes2013,
        });
        world.apply(Command::Authenticated {
            conn,
            account: Account {
                id: UserId(1),
                display_name: Name::new("one"),
                external_id: None,
                relay: RelayPolicy::Direct,
            },
            profiles: vec![pes_world::model::Profile::new(
                ProfileId(1),
                UserId(1),
                Name::new("one"),
            )],
        });
        world.apply(Command::SelectProfile {
            conn,
            profile: ProfileId(1),
        });
        let inbox = world.apply(Command::ListMail {
            conn,
            folder: MailFolder::Inbox,
        });
        assert!(inbox.effects.iter().any(|e| matches!(e,
            pes_world::Effect::Send { message: pes_world::Message::MailList { mails, .. }, .. } if mails.len() == 1)));
        let sent = world.apply(Command::SendMail {
            conn,
            to: ProfileId(2),
            subject: "again".into(),
            body: String::new(),
            sent_at: 9,
        });
        assert!(sent
            .events
            .iter()
            .any(|e| matches!(e, Event::MailSent { mail, .. } if mail.get() > 7)));
    }

    /// The two titles' quick-match records go back under the id each one's
    /// reader asks with.
    #[test]
    fn key_value_records_are_seeded_under_the_ids_their_readers_use() {
        use pes_era_keyvalue::matchmaking::{
            MatchQueue, PES2013_QUICKMATCH_KEY, PES2021_QUICKMATCH_KEY,
        };
        use pes_era_keyvalue::player_profile::{PlayerProfiles, PES2013_PLAYER_PROFILE_KEY};

        let pair = |k: &str, v: &str| vec![(k.to_string(), v.to_string())];
        // A Steam account id past i32::MAX, as the World stores it.
        let pid_2021: u32 = 3_000_000_000;
        let state = Stored {
            profile_data: vec![
                StoredProfileData {
                    profile: 7,
                    key: PES2013_QUICKMATCH_KEY.into(),
                    fields: pair("is_rating", "1"),
                },
                StoredProfileData {
                    profile: 7,
                    key: PES2013_PLAYER_PROFILE_KEY.into(),
                    fields: pair("intro", "hi"),
                },
                StoredProfileData {
                    profile: pid_2021 as i32,
                    key: PES2021_QUICKMATCH_KEY.into(),
                    fields: pair("ping_level", "3"),
                },
            ],
            ..Stored::default()
        };
        let (queue, profiles) = (MatchQueue::default(), PlayerProfiles::default());
        state.seed_key_value(&queue, &profiles);
        assert_eq!(
            queue
                .quickmatch_option(7)
                .and_then(|o| o.get("is_rating").map(str::to_string)),
            Some("1".into())
        );
        assert_eq!(
            queue
                .quickmatch_option(i64::from(pid_2021))
                .and_then(|o| o.get("ping_level").map(str::to_string)),
            Some("3".into()),
        );
        assert_eq!(profiles.get(7), Some(pair("intro", "hi")));
    }

    /// A player's own records go through the event log and the database of
    /// one process and are read back by the next, under the id each
    /// generation's reader asks with.
    #[tokio::test]
    async fn player_settings_survive_a_restart() {
        use pes_era_keyvalue::player_settings::PlayerSettings;

        let (_dir, database, log) = files();
        let pid_2021: u32 = 3_000_000_000;
        let first = start(&database, &log).expect("persisting");
        first
            .events
            .send(vec![
                Event::ProfileDataSaved {
                    profile: ProfileId(7),
                    key: "pes2013.nicknames".into(),
                    fields: vec![("nickname_id_list".into(), "3,7".into())],
                },
                Event::ProfileDataSaved {
                    profile: ProfileId(pid_2021 as i32),
                    key: "pes2021.gp_achievement".into(),
                    fields: vec![("all_achievement_bit_array".into(), "1,4".into())],
                },
            ])
            .await
            .expect("sent");
        drop(first.events);
        first.drained.await.expect("the drain finished");

        let settings = PlayerSettings::default();
        stored(&database).seed_player_settings(&settings);
        assert_eq!(
            settings
                .field(7, "pes2013.nicknames", "nickname_id_list")
                .as_deref(),
            Some("3,7")
        );
        assert_eq!(
            settings
                .field(
                    i64::from(pid_2021),
                    "pes2021.gp_achievement",
                    "all_achievement_bit_array"
                )
                .as_deref(),
            Some("1,4"),
        );
    }

    /// Log a PES 2021 client in on `world` through its own chain, as the
    /// runtime does: each request answered, then the World link's side effect.
    fn login_2021(
        world: &mut World,
        config: &pes_era_keyvalue::pes2021::Pes2021Config,
        conn: ConnId,
        pid: i64,
        name: &str,
    ) -> Vec<Event> {
        use pes_era_keyvalue::service::ContextHandler;
        let steam_id = 0x0110_0001_0000_0000u64 | pid as u64;
        config.accounts.create_for(&steam_id.to_string(), name);
        config.accounts.remember_steam_id(&steam_id.to_string());
        let mut events = world
            .apply(Command::Connected {
                conn,
                title: pes_proto::Title::Pes2021,
            })
            .events;
        let chain = pes_era_keyvalue::pes2021::profile(pes_proto::Title::Pes2021, config);
        let mut login = pes_proto::KvMessage::new();
        login
            .set_text("msg", "CMD_LOGIN")
            .set_num("rqid", 1)
            .set_text("username", &format!("{steam_id:x}"));
        let mut select = pes_proto::KvMessage::new();
        select
            .set_text("msg", "CMD_SET_CURRENTPLAYER")
            .set_num("rqid", 2)
            .set_num("player_id", 1);
        for step in [login, select] {
            chain.handler().answer(&step);
            let effect = chain
                .handler()
                .world_side_effect(conn, &step)
                .expect("reaches the World");
            events.extend(world.apply(effect).events);
        }
        events
    }

    /// One PES 2021 request routed to `world`, and the replies it draws for
    /// the connection that sent it.
    fn send_2021(
        world: &mut World,
        config: &pes_era_keyvalue::pes2021::Pes2021Config,
        conn: ConnId,
        request: pes_proto::KvMessage,
    ) -> (Vec<pes_proto::KvMessage>, Vec<Event>) {
        use pes_era_keyvalue::service::ContextHandler;
        let chain = pes_era_keyvalue::pes2021::profile(pes_proto::Title::Pes2021, config);
        let command = chain
            .handler()
            .world_command(conn, &request)
            .expect("reaches the World");
        let out = world.apply(command);
        let replies = out
            .effects
            .iter()
            .filter_map(|e| match e {
                pes_world::Effect::Send { conn: to, message } if *to == conn => {
                    Some(chain.handler().render_world_for(conn, message))
                }
                _ => None,
            })
            .flatten()
            .collect();
        (replies, out.events)
    }

    /// A PES 2021 clan application and invitation left waiting are there
    /// after a restart: the owner is still asked about the application and
    /// the invited player about the invitation, read through the PES 2021
    /// chain from a World seeded by [`Stored::seed_world`].
    #[test]
    fn waiting_clan_requests_come_back_for_pes2021_after_a_restart() {
        let (_dir, database, _log) = files();
        let mut db = SqliteStorage::open(&database).expect("a database");
        let config = pes_era_keyvalue::pes2021::Pes2021Config::default();
        let (owner, applicant, invited) = (
            (ConnId(0x2021_c1a1), 511),
            (ConnId(0x2021_c1a2), 522),
            (ConnId(0x2021_c1a3), 533),
        );
        let msg = |command: &str| {
            let mut m = pes_proto::KvMessage::new();
            m.set_text("msg", command).set_num("rqid", 7);
            m
        };

        let mut world = World::new([]);
        let mut seq = 0;
        let mut keep = |db: &mut SqliteStorage, events: Vec<Event>| {
            seq += 1;
            db.apply(seq, &events).expect("stored");
        };
        for ((conn, pid), name) in [
            (owner, "owner"),
            (applicant, "applicant"),
            (invited, "invited"),
        ] {
            let events = login_2021(&mut world, &config, conn, pid, name);
            keep(&mut db, events);
        }
        let mut create = msg("CMD_CREATE_CLAN");
        create.set_text("clan_name", "Tigers");
        let mut entry = msg("CMD_ENTRY_CLAN");
        entry.set_num("target_pid", owner.1);
        let mut target = pes_proto::KvMessage::new();
        target.set_num("pid", invited.1);
        let mut invite = msg("CMD_INVITE_CLAN");
        invite.set_record("target_id", target);
        for (conn, request) in [(owner.0, create), (applicant.0, entry), (owner.0, invite)] {
            let (replies, events) = send_2021(&mut world, &config, conn, request);
            assert_eq!(replies[0].text("result"), Some("NOERR"), "{replies:?}");
            keep(&mut db, events);
        }
        drop(db);

        // A restart, in the order `run` seeds a World: the accounts store's
        // players, which here is the same store a file would have reloaded,
        // then what the database holds.
        let mut restarted = World::new([]);
        restarted.restore_directory(pes_era_keyvalue::pes2021_world::directory(&config.accounts));
        stored(&database).seed_world(&mut restarted);
        let config = pes_era_keyvalue::pes2021::Pes2021Config {
            accounts: config.accounts.clone(),
            ..Default::default()
        };
        let (owner, invited) = (
            (ConnId(0x2021_c1b1), owner.1),
            (ConnId(0x2021_c1b3), invited.1),
        );
        login_2021(&mut restarted, &config, owner.0, owner.1, "owner");
        login_2021(&mut restarted, &config, invited.0, invited.1, "invited");
        let request_list = |world: &mut World, conn: ConnId| {
            let (replies, _) = send_2021(world, &config, conn, msg("CMD_GET_CLAN_PENDING_LIST"));
            replies[0]
                .list("pending_info_list")
                .expect("a pending list")
                .to_vec()
        };
        let asked = request_list(&mut restarted, owner.0);
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert_eq!(asked[0].text("type"), Some("JOIN"));
        assert_eq!(
            asked[0]
                .record("appliciant_user_id")
                .and_then(|u| u.num("pid")),
            Some(applicant.1)
        );
        let asked = request_list(&mut restarted, invited.0);
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert_eq!(asked[0].text("type"), Some("INVITE"));
        assert_eq!(
            asked[0]
                .record("appliciant_user_id")
                .and_then(|u| u.num("pid")),
            Some(owner.1)
        );
    }
}
