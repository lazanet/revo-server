//! The account context: authenticate, then pick a player.
//!
//! Where a client goes after the gate, and the second of the three stages in
//! [`crate::context`]. The documented sequence:
//!
//! ```text
//! CMD_AUTH_GAMEID
//!   -> CMD_DISCONNECT -> CMD_LOGIN
//!        no account -> CMD_CREATE_PLAYER -> CMD_SET_LANGUAGE -> CMD_LOGIN again
//!   -> CMD_GET_PLAYERLIST
//!   -> CMD_SET_LANGUAGE
//!   -> CMD_GET_PRIVATEINFO -> CMD_GET_DIVISIONUPDATE
//! ```
//!
//! # How finished each answer is
//!
//! Three of these are **complete**, not stubs. The reverse engineering recorded
//! which response fields the client reads at each call site, and for
//! `CMD_CREATE_PLAYER` and `CMD_CHECK_STRING` it reads only `result`. A bare
//! success is the entire answer, and there is nothing further to find out.
//!
//! `CMD_SET_PLAYERPROFILE` was in that group and is **not**: that reading came
//! from the PES 2010 decompile, and this generation's own binary lists three
//! reply fields for it, one error slot per profile field the client just sent.
//! See [`crate::pes2013_menu::PROFILE_ERRORS`].
//!
//! One is **full** on the strength of the decompile alone: `CMD_LOGIN`'s
//! response has exactly one field the client reads, `account_first_login`,
//! confirmed by name.
//!
//! Two more are **full** as of a second source. `CMD_GET_PLAYERLIST` and
//! `CMD_GET_PLAYERINFO` used to sit in the partial group below, because the
//! decompile hands both responses to a parser it could not follow. A session
//! recorded from a session that real PES 2013 clients
//! drove (`corpus/seam/captured-kv-session.json`) records every field both
//! replies carry, for a brand-new player right after `CMD_CREATE_PLAYER`. That
//! is a stronger source than "the decompile could not resolve this", so both
//! commands moved once [`crate::playerinfo`] implemented the observed fields.
//!
//! The rest are **partial**. `CMD_AUTH_GAMEID` and `CMD_GET_PRIVATEINFO` each
//! hand their response to a parser that was not decompiled, so a success is
//! well-formed and incomplete. They are answered anyway: the flow moves to the
//! next command on success, and silence is the one failure this protocol family
//! cannot diagnose.
//!
//! # What this does not do
//!
//! Authenticate. Every login succeeds. The credential fields are known by name
//! and there is nothing here to check them against, because this era's identity
//! story has not been built. [`AccountHandler::first_login`] is the seam.

use std::sync::{Arc, Mutex};

use pes_proto::KvMessage;
use pes_world::model::Profile;

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::playerinfo::{self, PlayerInfo, PlayerSummary};
use crate::service::{ContextHandler, ContextService, Fidelity};

/// Commands the account context serves, in the order the client sends them.
pub const ACCOUNT_COMMANDS: &[&str] = &[
    // Both asked of this context by a retail PES 2013 right after login
    // (observed on the wire), and both read by consumers that want fields a
    // bare acknowledgement lacks (run under emulation, tools/pes13/emu). Left
    // to the catalog they were answered with `result` alone.
    "CMD_GET_PRETOPINFOLIST",
    "CMD_GET_LASTLOGINMATCHESRESULT",
    // The first thing a PES 2021 client asks this context, before it will send
    // anything else (observed: a real client stops at the error dialog when
    // this is refused).
    "CMD_GET_CHALLENGECODE",
    // Asked right after the login sequence, and again after every attempt to
    // create a player. Answering it without saying a player is there makes a
    // client create one and ask again, forever (observed).
    "CMD_GET_PLAYER_DATA",
    // Sent right after CMD_LOGIN, carrying psid_high, psid_low and
    // xb1_device_id: the client naming its platform identity. A recorded session
    // acknowledges it and stores nothing this project can see (observed).
    "CMD_SEND_PSID",
    "CMD_AUTH_GAMEID",
    "CMD_LOGIN",
    "CMD_CREATE_PLAYER",
    "CMD_CHECK_STRING",
    "CMD_SET_LANGUAGE",
    "CMD_GET_PLAYERLIST",
    "CMD_GET_PRIVATEINFO",
    "CMD_GET_DIVISIONUPDATE",
    // PES 2012 sends it right after the one above, with `pid`. Its reply
    // handler (0x660273 in a PES 2012 dump) raises the client's error dialog for
    // any `result` other than `NOERR` (READ), so a refusal ends the login with
    // "An error has occurred". The reply fields are not read there; a bare
    // acknowledgement is the answer (CHOSEN, nothing reads more).
    "CMD_GET_ML_DIVISIONUPDATE",
    // Not part of the documented sequence above, which comes from the PES 2010
    // decompile. Present in the captured session right after
    // `CMD_GET_DIVISIONUPDATE`, so it is listed here rather than left to fall
    // through to the catalog's bare acknowledgement.
    "CMD_GET_PLAYERINFO",
    "CMD_SET_PLAYERPROFILE",
    // Read from the PES 2013 binary's own command table, which gives it one
    // reply field and no request fields. See `handshake_era`.
    "CMD_GET_KONAMIID",
    // Answered by a recorded session in the captured session, and refused
    // here until now. See `EMPTY_ON_ACCOUNT`.
    "CMD_GET_PLAYERNUMBERS",
    "CMD_SEARCH_PLAYER",
];

/// Replies the recorded PES 2013 session carried that this one answered with nothing.
///
/// **Observed**, from `corpus/seam/captured-kv-session.json`: four commands whose
/// whole reply is a count of something this deployment has none of. Recorded
/// with their values, because a count that is missing is not the same answer as
/// a count that is zero - the client loops on one and not the other.
///
/// Two names the recorded session sent are deliberately **not** here. It answers
/// `CMD_SEARCH_PLAYER` with `count` and `list=[]`, and `CMD_GET_PLAYERNUMBERS`
/// with a fourth `legends_player_num`; neither `list` nor `legends_player_num`
/// appears anywhere in the PES 2013 client's image, so the client cannot read
/// either. That is the difference between what a recorded session carries and what a
/// client reads, and it is why this table is filtered through
/// `corpus/pes2013/reference/field-names.txt` rather than copied.
const EMPTY_ON_ACCOUNT: &[(&str, &[&str])] = &[
    ("CMD_GET_PRIVATEINFO", &["count"]),
    ("CMD_SEARCH_PLAYER", &["count"]),
    (
        "CMD_GET_PLAYERNUMBERS",
        &["network_player_num", "compe_player_num", "commu_player_num"],
    ),
    // Asked by the consumer at 0x66a5e0, run under emulation (tools/pes13/emu).
    // The triple n is the client's own spelling, and the gate's
    // CMD_GET_TOPINFOLIST reply, which a retail client accepts, carries it too.
    ("CMD_GET_PRETOPINFOLIST", &["annnounce_info_list_num"]),
];

/// Whether anything about this player's division changed while they were away.
///
/// **Observed**: the recorded session carries `"NO"`, as text, and PES 2013's
/// parser (`0x554320`) reads it through its `NO`/`YES` table. That parser has
/// no caller and the client never sends this command (READ; see
/// [`crate::pes2013_division`]), so the promotion notice it would feed cannot
/// be raised, and `"NO"` is the whole answer until a client that sends it is
/// read.
const DIVISION_UNCHANGED: (&str, &str) = ("updated", "NO");

/// The field carrying the login challenge.
///
/// A recorded session answers `CMD_GET_CHALLENGECODE` with 32 uppercase hex
/// characters, which is 16 bytes written out (observed). What the client does
/// with them is not established - presumably it salts a credential it then
/// sends back, and nothing here checks that, so this is one half of a handshake
/// whose other half is unbuilt. See [`AccountHandler::first_login`].
pub const ACCOUNT_CHALLENGE_CODE: &str = "challenge_code";

/// The one field the client reads from a login response.
///
/// Confirmed by name in the decompile. What it controls is not recorded; the
/// name suggests a first-run branch, which is why this defaults to "no".
pub const ACCOUNT_FIRST_LOGIN: &str = "account_first_login";

/// Fields a client sends when it logs in.
///
/// Listed because they are the whole credential surface of this era and nothing
/// yet reads them. Naming them is what makes the gap visible.
pub const LOGIN_REQUEST_FIELDS: &[&str] = &[
    "svrtype",
    "platform",
    "style",
    "loginid",
    "loginid_password",
    "use_regcode",
    "regcode",
    "patchver",
    "dlcver",
    "parahash",
    "entryhash",
];

/// The account context.
pub type AccountProfile = ContextService<
    crate::service::Chain<
        crate::bridge::WorldBridge,
        crate::service::Chain<AccountHandler, crate::catalog::CatalogHandler>,
    >,
>;

/// Fields of the reply to `CMD_GET_PLAYER_DATA`.
///
/// **Observed**, from a recorded session answering a real client, captured by
/// pointing this project's DNS hook and recording proxy at it. Six shapes were
/// guessed from the binary's string table before that capture existed and every
/// one was wrong, in ways documented in `docs/pes2021-gate-sequence.md`. The
/// table names the fields; it does not say their types, and the two that matter
/// most are not what they look like: `has_data` is the text "YES", and `pname`
/// is a record rather than the name itself.
pub const PLAYER_HAS_DATA: &str = "has_data";
pub const PLAYER_ID: &str = "pid";
pub const PLAYER_PROFILE_NAME: &str = "pname";
pub const PLAYER_NAME: &str = "name";

pub const PLAYER_XUID: &str = "xuid_one";

/// Players created while the server runs, shared by every connection.
///
/// A handler answers through `&self`, and a profile is built fresh for each
/// connection, so a client that creates a player on one connection and asks
/// for it on the next needs somewhere outside both to look. A client does
/// exactly that: it disconnects with `logoutstat="MOV"` between contexts and
/// reconnects, several times per session.
///
/// Backed by a file when a deployment names one, so a player who created an
/// account still has it after a restart. The format is one record per line,
/// `platform-id<TAB>name`, and a later line for a platform id replaces an
/// earlier one. A change is appended as one line; the file is rewritten whole
/// and renamed into place only when it has grown to hold twice the records
/// it needs, so creating a player costs one short write, not the whole file.
///
/// Deliberately not `pes-storage`: that crate persists World events through a
/// write-ahead log, and this generation has no World model to emit them. When
/// it does, accounts move there and this goes away. Until then a text file is
/// the smallest thing that stops a restart costing a player their account, and
/// it needs no serialization dependency in a crate that has none.
#[derive(Debug, Default)]
struct Accounts {
    /// Player name per platform id. Keyed rather than a bare list because the
    /// file outlives the process and will hold more than one player as soon as
    /// two clients are served; reading it back into a list would throw that
    /// away.
    by_platform: std::collections::BTreeMap<String, String>,
    /// Where to write. `None` keeps everything in memory, which is what a test
    /// and a deployment that has not asked for persistence both want.
    path: Option<std::path::PathBuf>,
    /// The platform id the HTTP side saw this client authenticate with.
    ///
    /// It arrives over HTTP and is wanted over TCP, which is the only reason
    /// this is here rather than in the handler: a recorded session answers
    /// `CMD_GET_PLAYER_DATA` with the player's Steam id in `pid` and in every
    /// identity field, and nothing on the TCP connection carries it.
    steam_id: Option<String>,
    /// Every platform id the HTTP side accepted recently, for binding a TCP
    /// login to it. Never written to the file. See [`crate::steam_login`].
    accepted: crate::steam_login::RecentLogins,
    /// Lines the file holds, superseded ones included, which decides when it
    /// is compacted. See [`Accounts::append`].
    lines_in_file: usize,
    /// How many times each platform id has created or renamed its player in
    /// this process. See [`MAX_PLAYER_CREATIONS`].
    creations: std::collections::HashMap<String, u32>,
}

/// How many times one account may create or rename its player per process.
///
/// **Chosen.** A client creates its player once; this bounds what a client
/// that keeps sending `CMD_CREATE_PLAYER` with a new name each time can cost.
/// Sending the name it already has is not a creation and is not counted.
pub const MAX_PLAYER_CREATIONS: u32 = 8;

/// Superseded lines the accounts file may hold beyond its records before it
/// is compacted. **Chosen.**
const COMPACT_SLACK: usize = 64;

#[derive(Debug, Clone, Default)]
pub struct AccountStore(Arc<Mutex<Accounts>>);

impl AccountStore {
    /// A store backed by `path`, loading whatever is already there.
    ///
    /// A file that cannot be read is reported and then ignored: a deployment
    /// whose accounts file is unreadable should still serve, and starting with
    /// an empty store sends a player to the create-account screen rather than
    /// refusing them a lobby.
    pub fn with_file(path: impl Into<std::path::PathBuf>) -> Self {
        let path = path.into();
        let mut accounts = Accounts {
            path: Some(path.clone()),
            ..Accounts::default()
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                accounts.by_platform = parse_accounts(&text);
                // A last line with no terminator was cut short by a crash;
                // appending after it would join the next record onto it, so
                // the next write rewrites the file instead.
                accounts.lines_in_file = if text.is_empty() || text.ends_with('\n') {
                    text.lines().count()
                } else {
                    usize::MAX
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!(path = %path.display(), error = %e, "accounts not read"),
        }
        Self(Arc::new(Mutex::new(accounts)))
    }

    /// Record a player under this name, against the platform id this client
    /// authenticated with. `false` when the account has used up
    /// [`MAX_PLAYER_CREATIONS`].
    pub fn create(&self, name: &str) -> bool {
        let mut accounts = self.0.lock().expect("no panic holds this lock");
        let key = accounts
            .steam_id
            .clone()
            .unwrap_or_else(|| UNKNOWN_PLATFORM_ID.to_string());
        accounts.record(key, name)
    }

    /// The player a client should be shown, for a caller that does not know
    /// which client is asking.
    ///
    /// By the platform id the HTTP side last saw when there is one, and by
    /// nothing else then: that id is whoever authenticated last, and falling
    /// back from it to some other stored player is how one client was shown
    /// another player's name. With no id ever seen, which is every pre-Steam
    /// title, it is the player stored without one, or the only player the
    /// store holds. Several players and no id is `None`, because nothing says
    /// which of them is this client.
    ///
    /// A caller that knows the connection's own id uses [`Self::name_of`] or
    /// [`Self::name_for`] instead.
    pub fn current(&self) -> Option<String> {
        let accounts = self.0.lock().expect("no panic holds this lock");
        if let Some(id) = &accounts.steam_id {
            return accounts.by_platform.get(id).cloned();
        }
        if let Some(name) = accounts.by_platform.get(UNKNOWN_PLATFORM_ID) {
            return Some(name.clone());
        }
        match accounts.by_platform.len() {
            1 => accounts.by_platform.values().next().cloned(),
            _ => None,
        }
    }

    /// The player behind `own`, the id a connection said it is, or
    /// [`Self::current`] when it said nothing.
    ///
    /// No fallback from a known id: a connection whose own id has no player
    /// has no player, whatever else the store holds.
    pub fn name_for(&self, own: Option<&str>) -> Option<String> {
        match own {
            Some(id) => self.name_of(id),
            None => self.current(),
        }
    }

    /// Note the platform id a client authenticated with.
    ///
    /// Called by the HTTP side only once its own check passed the request, so
    /// it is also what a TCP login is bound to. See [`crate::steam_login`].
    pub fn remember_steam_id(&self, id: &str) {
        let mut accounts = self.0.lock().expect("no panic holds this lock");
        accounts.steam_id = Some(id.to_string());
        accounts.accepted.record(id);
    }

    /// Whether the HTTP side accepted `id` recently. See
    /// [`crate::steam_login`].
    pub fn accepted_recently(&self, id: &str) -> bool {
        self.0
            .lock()
            .expect("no panic holds this lock")
            .accepted
            .contains(id)
    }

    /// That id, if this client has authenticated.
    pub fn steam_id(&self) -> Option<String> {
        self.0
            .lock()
            .expect("no panic holds this lock")
            .steam_id
            .clone()
    }

    /// Record a player under a platform id named explicitly, for a connection
    /// that said who it is. See [`login_platform_id`]. `false` when the
    /// account has used up [`MAX_PLAYER_CREATIONS`].
    pub fn create_for(&self, id: &str, name: &str) -> bool {
        self.0
            .lock()
            .expect("no panic holds this lock")
            .record(id.to_string(), name)
    }

    /// The player stored under a platform id, with no fallback to anyone else.
    pub fn name_of(&self, id: &str) -> Option<String> {
        self.0
            .lock()
            .expect("no panic holds this lock")
            .by_platform
            .get(id)
            .cloned()
    }

    /// Every stored player, as (platform id, name). The placeholder a player
    /// is kept under before any platform id was seen is left out: it names
    /// nobody the World can log in.
    pub fn platform_players(&self) -> Vec<(String, String)> {
        let accounts = self.0.lock().expect("no panic holds this lock");
        accounts
            .by_platform
            .iter()
            .filter(|(id, _)| id.as_str() != UNKNOWN_PLATFORM_ID)
            .map(|(id, name)| (id.clone(), name.clone()))
            .collect()
    }

    /// How many players are stored, for tests and for a start-up line.
    pub fn len(&self) -> usize {
        self.0
            .lock()
            .expect("no panic holds this lock")
            .by_platform
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Accounts {
    fn record(&mut self, key: String, name: &str) -> bool {
        if self.by_platform.get(&key).map(String::as_str) == Some(name) {
            return true;
        }
        let made = self.creations.entry(key.clone()).or_default();
        if *made >= MAX_PLAYER_CREATIONS {
            tracing::warn!(platform_id = %key, "player creations used up; not created");
            return false;
        }
        *made += 1;
        self.by_platform.insert(key.clone(), name.to_string());
        self.append(&key, name);
        true
    }

    /// Add one record to the end of the file, or compact the whole file once
    /// superseded lines outnumber the records it needs.
    fn append(&mut self, id: &str, name: &str) {
        let Some(path) = &self.path else { return };
        if id.contains(['\t', '\n', '\r']) || name.contains(['\t', '\n', '\r']) {
            tracing::warn!(%id, "account name has a tab or newline; not stored");
            return;
        }
        if self.lines_in_file >= (2 * self.by_platform.len()).saturating_add(COMPACT_SLACK) {
            self.save();
            return;
        }
        use std::io::Write as _;
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut file| file.write_all(format!("{id}\t{name}\n").as_bytes()));
        match written {
            Ok(()) => self.lines_in_file += 1,
            Err(e) => tracing::warn!(path = %path.display(), error = %e, "account not written"),
        }
    }

    /// Write the whole file and rename it into place.
    ///
    /// Written to a temporary file and renamed, so a crash leaves either the
    /// old file or the new one and never half of each.
    fn save(&mut self) {
        let Some(path) = &self.path else { return };
        let mut text = String::new();
        for (id, name) in &self.by_platform {
            // A tab or a newline in either field would make the next read see a
            // different record, so such a record is dropped rather than written
            // in a form that does not read back.
            if id.contains(['\t', '\n', '\r']) || name.contains(['\t', '\n', '\r']) {
                tracing::warn!(%id, "account name has a tab or newline; not stored");
                continue;
            }
            text.push_str(id);
            text.push('\t');
            text.push_str(name);
            text.push('\n');
        }
        let lines = text.lines().count();
        let temp = path.with_extension("tmp");
        match std::fs::write(&temp, text).and_then(|()| std::fs::rename(&temp, path)) {
            Ok(()) => self.lines_in_file = lines,
            Err(e) => tracing::warn!(path = %path.display(), error = %e, "accounts not written"),
        }
    }
}

/// Read the account file. Malformed lines are skipped rather than failing the
/// load, so one bad line cannot cost every other player their account, and so
/// is a last line with no terminator, which a crash cut short. A later line
/// for a platform id replaces an earlier one.
fn parse_accounts(text: &str) -> std::collections::BTreeMap<String, String> {
    let complete = match text.rfind('\n') {
        Some(end) => &text[..=end],
        None => "",
    };
    complete
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(id, name)| !id.is_empty() && !name.is_empty())
        .map(|(id, name)| (id.to_string(), name.to_string()))
        .collect()
}

/// Two stores are equal when they are the same store, which is what callers
/// comparing whole profiles mean by it.
impl PartialEq for AccountStore {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// The platform id to answer with when no client has authenticated.
///
/// A recorded session answers with the player's real Steam id, which this server
/// only learns from the HTTP authentication endpoint. Until it does, the reply
/// still has to carry *something* in every identity field: absent and empty
/// both crash the client.
const UNKNOWN_PLATFORM_ID: &str = "1";

/// Every name a recorded session answers the same platform id under.
const PLATFORM_ID_ALIASES: &[&str] = &[
    "platform_id",
    "platform_user_id",
    "steam_id",
    "steam_id64",
    "steamid",
];

/// The account id field inside the identity record.
const PLAYER_ACCOUNT_ID: &str = "account_id";

impl Eq for AccountStore {}

/// The platform id a connection's own `CMD_LOGIN` named.
///
/// Every PES 2021 connection opens with `CMD_LOGIN`, whose `username` is the
/// player's 64-bit Steam id in hex (observed: `1100001086e7d6f`, which is
/// `76561198101724527`, the `steamid` the same client posts over HTTP). That is
/// what lets two clients on one server be two players: the store-wide id is
/// whoever authenticated over HTTP last.
///
/// Per connection because the handler is built per connection. Compared as
/// always equal, because it is state, not configuration.
#[derive(Debug, Clone)]
pub struct ConnectionIdentity(
    Arc<Mutex<Option<String>>>,
    pes_proto::Title,
    Option<crate::player_settings::PlayerSettings>,
);

impl Default for ConnectionIdentity {
    fn default() -> Self {
        Self::for_title(pes_proto::Title::Pes2021)
    }
}

impl PartialEq for ConnectionIdentity {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for ConnectionIdentity {}

/// The player id a platform id logs in as under `title`: the `pid` the
/// client is told and then names itself by.
///
/// PES 2021 keeps the low 32 bits of the Steam id (observed: `76561198101724527`
/// is `141458799`), which is also what every record written before titles were
/// separated is stored under. The other titles of this generation (PES 2017 to
/// PES 2020) cannot play PES 2021 or each other, so each gets its own id for
/// the same Steam account: the low bits XORed with a constant per title, a
/// bijection, so two titles never share an id for one account.
///
/// Records played on PES 2017 to 2020 before this separation were written under
/// the PES 2021 id and stay there; nothing records which title wrote them.
///
/// Chosen: the constants, and handing the client an id that is not its Steam
/// id's low bits. Inferred, not yet checked against a retail client: that it
/// takes its own `pid` from the `pid` of `CMD_GET_PLAYER_DATA` (the request
/// carries none, the reply is read as a number) and not from its Steam id.
pub fn title_pid(title: pes_proto::Title, platform: &str) -> Option<i64> {
    use pes_proto::Title::*;
    let low = (platform.parse::<u64>().ok()? & 0xffff_ffff) as u32;
    let salt: u32 = match title {
        Pes2014 => 0x3e14_a7c5,
        Pes2017 => 0x5a17_c3e1,
        Pes2018 => 0x6b28_d4f2,
        Pes2019 => 0x7c39_e503,
        Pes2020 => 0x8d4a_f614,
        // PES 2015 and PES 2016 run PES 2017's handlers but are their own
        // titles on the wire, with their own boards, so each gets its own id
        // for one Steam account (CHOSEN). Keyed on the chain title they shared
        // PES 2017's id and a player was on one title's board only.
        Pes2015 => 0x9e5b_0725,
        Pes2016 => 0xaf6c_1836,
        _ => 0,
    };
    Some(i64::from(low ^ salt))
}

/// Every title that shares the PES 2017 to 2021 handlers, by wire title.
pub const KEY_VALUE_2017_TITLES: [pes_proto::Title; 8] = [
    pes_proto::Title::Pes2014,
    pes_proto::Title::Pes2015,
    pes_proto::Title::Pes2016,
    pes_proto::Title::Pes2017,
    pes_proto::Title::Pes2018,
    pes_proto::Title::Pes2019,
    pes_proto::Title::Pes2020,
    pes_proto::Title::Pes2021,
];

impl ConnectionIdentity {
    /// An identity for a connection of `title`. `default()` is PES 2021's.
    pub fn for_title(title: pes_proto::Title) -> Self {
        Self(Arc::default(), title, None)
    }

    /// Tag every player id this connection names with its title in `store`,
    /// so a table listing many players can keep to the asking title's.
    pub fn with_titles(mut self, store: crate::player_settings::PlayerSettings) -> Self {
        self.2 = Some(store);
        self
    }

    /// The title this connection plays.
    pub fn title(&self) -> pes_proto::Title {
        self.1
    }

    /// The platform id this connection's `CMD_LOGIN` was admitted under, if
    /// one was.
    pub fn get(&self) -> Option<String> {
        self.0.lock().expect("no panic holds this lock").clone()
    }

    fn set(&self, id: String) {
        *self.0.lock().expect("no panic holds this lock") = Some(id);
    }

    /// The player id the 2017/2021 generation names itself by: the low 32
    /// bits of the admitted platform id (observed: `76561198101724527` is
    /// `pid=141458799`). What a handler uses in place of a request's own
    /// `pid`, which the client could set to anyone.
    pub fn pid(&self) -> Option<i64> {
        let pid = title_pid(self.1, &self.get()?)?;
        if let Some(store) = &self.2 {
            store.tag_title(pid, self.1.as_str());
        }
        Some(pid)
    }

    /// A refused login leaves the connection with no identity, even if an
    /// earlier one on it was admitted.
    fn clear(&self) {
        *self.0.lock().expect("no panic holds this lock") = None;
    }
}

/// The decimal platform id a `CMD_LOGIN`'s hex `username` names.
pub fn login_platform_id(request: &KvMessage) -> Option<String> {
    let username = request.text("username")?;
    let id = u64::from_str_radix(username, 16).ok().filter(|id| *id != 0);
    // A PC client's `username` is its typed Login ID (OBSERVED, PES 2014:
    // empty with a saved ID, `bobby` after typing one), never a platform id.
    // OBSERVED, PES 2018 to 2021: their Steam clients also send `PC`, with
    // the hex of the 64-bit Steam id (`1100001...`), so a value in the Steam
    // id range (top 32 bits 0x01100001) is the platform id.
    // A panel-issued non-Steam id is the platform id too; see
    // `pes_identity::nonsteam`.
    let steam =
        id.filter(|id| id >> 32 == 0x0110_0001 || pes_identity::nonsteam::is_nonsteam_id(*id));
    if username.is_empty() || (request.text("platform") == Some("PC") && steam.is_none()) {
        return login_hash_id(request);
    }
    id.map(|id| id.to_string())
}

/// The id a PC client's `CMD_LOGIN` is known by when its `username` is empty.
///
/// OBSERVED (PES 2014, retail client, 2026-10-23): `platform` is `PC`,
/// `username` is the typed Login ID (or empty) and `hash` is the base64 of 16
/// bytes, the same for the same Login ID across logins and different between
/// two Login IDs. There is no Steam id to read. CHOSEN: the first eight
/// bytes of that digest, so one account keeps one id for as long as the client
/// derives `hash` from the same inputs; what those inputs are is not read.
fn login_hash_id(request: &KvMessage) -> Option<String> {
    use base64::Engine as _;
    let digest = base64::engine::general_purpose::STANDARD
        .decode(request.text("hash")?)
        .ok()?;
    let head: [u8; 8] = digest.get(..8)?.try_into().ok()?;
    Some(u64::from_be_bytes(head).max(1).to_string())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountHandler {
    /// Whether `player_data` goes out as one record rather than a list.
    ///
    /// PES 2017 reads that field as a single map and faults on the array every
    /// other title in this family is sent. Set from the title, never
    /// configured. See [`playerinfo::write_player_record`].
    player_data_as_record: bool,
    /// Whether the player's name is read from a `pname` record: PES 2019.
    /// See [`name_by_record`].
    names_by_record: bool,
    /// Whether this is one of PES 2010 to 2013.
    ///
    /// Two of this context's replies were read out of the PES 2013 binary and
    /// have not been checked against the later titles that share this handler,
    /// so they are sent only to the generation they were read from - the same
    /// line `crate::pes2013_menu` draws on the menu context.
    handshake_era: bool,
    first_login: bool,
    players: Vec<Profile>,
    created: AccountStore,
    /// Who this connection said it is. See [`ConnectionIdentity`].
    identity: ConnectionIdentity,
    /// Where `CMD_LOGIN`'s platform id is checked against the account table.
    ///
    /// `None` preserves this era's behaviour before an identity layer existed:
    /// every login succeeds. See `pes_identity::LoginGate`.
    login: Option<pes_identity::LoginGate>,
    /// The Konami ID checks before this connection, for PES 2014's identity.
    /// See [`AccountHandler::login_id`].
    konami: Option<crate::konami_login::KonamiLogins>,
    /// The challenge codes this connection was issued, newest last.
    challenges: IssuedChallenges,
}

/// The `CMD_GET_CHALLENGECODE` answers of one connection. State, not
/// configuration, so always equal.
#[derive(Debug, Clone, Default)]
struct IssuedChallenges(Arc<Mutex<Vec<String>>>);

impl PartialEq for IssuedChallenges {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for IssuedChallenges {}

/// The platform id PES 2014 files a Konami ID's account under: the first eight
/// bytes of the MD5 of the lowercased ID with a title tag. CHOSEN; stable for
/// as long as the Login ID is.
pub fn konami_account_id(konami_id: &str) -> String {
    use md5::{Digest as _, Md5};
    let digest = Md5::digest(format!("pes2014 konami id:{}", konami_id.to_lowercase()));
    let head: [u8; 8] = digest[..8].try_into().expect("an MD5 digest is 16 bytes");
    u64::from_be_bytes(head).max(1).to_string()
}

/// Record, at the Konami ID check, which World users `account` plays as
/// after typing `konami_id`: PES 2010 to PES 2013 key a player by
/// `bridge::stable_id` of the ID exactly as typed (READ, `CMD_LOGIN`), and
/// PES 2014 by the `pid` of [`konami_account_id`] (see
/// `AccountHandler::konami_tied_id`). The check does not know which title is
/// asking, so both are stored; the one the title never uses matches no profile.
pub fn link_konami_login(
    gate: &pes_identity::LoginGate,
    konami_id: &str,
    account: pes_world::ids::UserId,
) {
    gate.link_user(
        KONAMI_LINK_SCHEME,
        i64::from(crate::bridge::stable_id_for(konami_id)),
        account,
    );
    if let Some(pid) = title_pid(pes_proto::Title::Pes2014, &konami_account_id(konami_id)) {
        gate.link_user(pes_proto::Title::Pes2014.as_str(), pid, account);
    }
}

/// The link scheme of PES 2010 to PES 2013's name-hash user ids.
pub const KONAMI_LINK_SCHEME: &str = "konami";

impl AccountHandler {
    /// Tie PES 2014 logins to the Konami ID the client posted over HTTP.
    pub fn with_konami_logins(mut self, logins: crate::konami_login::KonamiLogins) -> Self {
        self.konami = Some(logins);
        self
    }

    /// The id this `CMD_LOGIN` plays as.
    ///
    /// PES 2014's `hash` is not stable: two relaunches of one client sent
    /// different values for the same Login ID (OBSERVED 2026-10-24) and each
    /// was a new account. So the account is the Konami ID the client posted
    /// in the `gameid_auth` just before: the typed `username` when it is one,
    /// else the post the login's `hash` is tied to (see
    /// [`crate::konami_login::KonamiLogins::session_konami_id`]). With no post
    /// known the id comes from `hash` alone, as before.
    fn login_id(&self, request: &KvMessage) -> Option<String> {
        self.konami_tied_id(request)
            .or_else(|| login_platform_id(request))
    }

    /// The account id a PES 2014 `CMD_LOGIN` is tied to through the Konami ID
    /// `gameid_auth` checked just before it. `None` for any other title, with
    /// no [`Self::with_konami_logins`], or when no post is known.
    fn konami_tied_id(&self, request: &KvMessage) -> Option<String> {
        if self.identity.title() != pes_proto::Title::Pes2014 {
            return None;
        }
        let logins = self.konami.as_ref()?;
        let username = request.text("username").unwrap_or("");
        if let Some(id) = logins.issued_id(username) {
            return Some(konami_account_id(&id));
        }
        let challenges = self
            .challenges
            .0
            .lock()
            .map(|c| c.clone())
            .unwrap_or_default();
        let hash = request.text("hash").unwrap_or("");
        let (id, basis) = logins.session_konami_id(username, hash, &challenges)?;
        tracing::info!(konami_id = %id, ?basis, "PES 2014 login tied to its Konami ID");
        Some(konami_account_id(&id))
    }

    /// Answer from this store rather than from one of this handler's own.
    pub fn with_store(mut self, store: AccountStore) -> Self {
        self.created = store;
        self
    }

    /// Check `CMD_LOGIN`'s platform id against this gate before authenticating
    /// the connection.
    pub fn with_login_gate(mut self, gate: pes_identity::LoginGate) -> Self {
        self.login = Some(gate);
        self
    }

    /// Share this connection's admitted identity with the handler that tells
    /// the World who logged in, so a login refused here is not authenticated
    /// there. See `crate::pes2021_world::Pes2021World::with_identity`.
    pub fn with_identity(mut self, identity: ConnectionIdentity) -> Self {
        self.identity = identity;
        self
    }

    /// The player behind this connection's own platform id.
    ///
    /// The Steam-era titles never fall back to the store-wide "last
    /// authenticated" player: a connection that was not admitted under an id
    /// of its own has no player, so it cannot inherit the one another
    /// connection just logged in as. The pre-Steam titles have no platform id
    /// at all and keep the store's single player.
    fn own_name(&self, own: Option<&str>) -> Option<String> {
        if self.handshake_era {
            self.created.name_for(own)
        } else {
            own.and_then(|id| self.created.name_of(id))
        }
    }

    /// Whether this connection's `CMD_LOGIN` may proceed, and under which
    /// platform id.
    fn admit_login(&self, request: &KvMessage) -> bool {
        // PES 2014 has no Steam id: the login is the Konami ID, and the
        // `gameid_auth` that recorded it already ran the gate (a panel account
        // in registered mode, a banned one refused in both). Checking the
        // derived id against the account table again would look up a
        // credential no panel account can link, and in open mode would create
        // an anonymous account for it.
        if let Some(id) = self.konami_tied_id(request) {
            self.identity.set(id);
            return true;
        }
        // A PES 2014 login no Konami ID check stands behind is not one of the
        // accounts registered mode allows.
        if self.identity.title() == pes_proto::Title::Pes2014
            && self.konami.as_ref().is_some_and(|k| k.refuses_unbound())
        {
            tracing::warn!("PES 2014 login refused: no Konami ID check precedes it");
            return false;
        }
        let Some(id) = self.login_id(request) else {
            // Registered mode admits only a platform id linked to an account,
            // and a login that names none cannot be one. Open mode answers it
            // as it always did.
            return !self
                .login
                .as_ref()
                .is_some_and(|gate| gate.mode() == pes_identity::AuthMode::Registered);
        };
        // A non-Steam id never plays on its claim: the HTTP step must have
        // verified its ticket recently, in open mode as well, and the account
        // must exist (a lookup, which creates nothing). With no gate wired the
        // id cannot be checked at all.
        if pes_identity::nonsteam::is_nonsteam_decimal(&id) {
            let admitted = self.created.accepted_recently(&id)
                && self.login.as_ref().is_some_and(|gate| {
                    match gate.lookup(&pes_identity::Credential::NonSteam(id.clone())) {
                        pes_identity::Resolution::Ok(account) => {
                            if let Some(pid) = title_pid(self.identity.title(), &id) {
                                gate.link_user(self.identity.title().as_str(), pid, account.id);
                            }
                            true
                        }
                        _ => false,
                    }
                });
            if admitted {
                self.identity.set(id);
            } else {
                tracing::warn!(platform_id = %id, "non-Steam login refused");
            }
            return admitted;
        }
        // Before the gate, so a login refused here is not looked up at all.
        // Registered mode only: open mode admits whatever the gate admits, as
        // it did before this existed. See `crate::steam_login`.
        let bound = !self
            .login
            .as_ref()
            .is_some_and(|gate| gate.mode() == pes_identity::AuthMode::Registered)
            || self.created.accepted_recently(&id);
        // No gate wired preserves this era's behaviour before an identity
        // layer existed: whichever platform id the client names, it plays as.
        // See `AccountHandler::with_login_gate`.
        let admitted = bound
            && self.login.as_ref().is_none_or(|gate| {
                let credential = pes_identity::Credential::Serial(id.clone());
                match gate.check(&credential, &id) {
                    pes_identity::Resolution::Ok(account) => {
                        // The pid this login plays as, which is what every
                        // record of the player is stored under.
                        if let Some(pid) = title_pid(self.identity.title(), &id) {
                            gate.link_user(self.identity.title().as_str(), pid, account.id);
                        }
                        true
                    }
                    _ => false,
                }
            });
        if admitted {
            self.identity.set(id);
        } else {
            tracing::warn!(platform_id = %id, bound, "login refused");
        }
        admitted
    }
}

impl AccountProfile {
    /// The account context, with the catalog behind it. See [`crate::catalog`].
    pub fn new(title: pes_proto::Title) -> Self {
        Self::build(title, None, false)
    }

    /// The account context with a World behind it.
    ///
    /// `CMD_CREATE_PLAYER` arrives here, and answering it locally is what left
    /// the created player existing nowhere: this service derived its pid from
    /// the player name, the menu's login derived one from the login name, and
    /// the client was refused its own record on the id it had been handed.
    /// Routed instead, creation emits `Event::ProfileCreated`, the projection
    /// keeps it, and the login that follows the client's reconnect reports it.
    pub fn with_profiles(
        title: pes_proto::Title,
        profiles: Option<std::sync::Arc<dyn crate::bridge::ProfileStore>>,
    ) -> Self {
        Self::build(title, profiles, true)
    }

    /// `world` is what decides whether anything here is routed. A deployment
    /// with nothing behind it must answer from configuration, or the login it
    /// routes goes unanswered and the client waits for a reply that is not
    /// coming - the failure this protocol family cannot report.
    fn build(
        title: pes_proto::Title,
        profiles: Option<std::sync::Arc<dyn crate::bridge::ProfileStore>>,
        world: bool,
    ) -> Self {
        let bridge = if world {
            crate::bridge::WorldBridge::default()
        } else {
            crate::bridge::WorldBridge::disabled()
        };
        // This generation logs in with the handshake, never `CMD_LOGIN`.
        let bridge = if crate::menu::handshake_login(title) {
            bridge.with_handshake_login()
        } else {
            bridge
        };
        // PES 2013 asks for its last-login numbers here as well as on the
        // menu, and the answer is the World's either way.
        let bridge = if crate::menu::watch_list_dialect(title) {
            bridge.with_match_records()
        } else {
            bridge
        };
        let bridge = match profiles.clone() {
            Some(store) => bridge.with_profiles(store),
            None => bridge,
        };
        // The handshake is this era's login and the catalog owns it, so it has
        // to reach the World here too. Without that the World never learns the
        // connection has an account and refuses the creation as unauthenticated.
        let catalog = crate::catalog::CatalogHandler::for_context(Context::Account);
        let catalog = if world { catalog.with_world() } else { catalog };
        let catalog = match profiles {
            Some(store) => catalog.with_profiles(store),
            None => catalog,
        };
        Self::bind(
            title,
            crate::service::Chain::new(
                bridge,
                crate::service::Chain::new(
                    // From the title, not the default: a title whose replies differ
                    // has to get those differences on every role that serves it,
                    // and the one that reaches this path through the multiplexed
                    // 2021 profile got them while this one did not.
                    AccountHandler::for_title(title),
                    catalog,
                ),
            ),
        )
    }
}

impl AccountProfile {
    /// Check `CMD_LOGIN`'s platform id against `gate` before authenticating the
    /// connection. See [`AccountHandler::with_login_gate`].
    ///
    /// A service holds no interior mutability on its read path by design (see
    /// [`crate::service::ContextService::into_handler`]), so reaching the
    /// nested [`AccountHandler`] means taking it out, rebuilding it, and
    /// putting it back - `std::mem::take` rather than `clone` because there is
    /// nothing else here that needs the old one.
    pub fn with_login_gate(mut self, gate: pes_identity::LoginGate) -> Self {
        let handler = std::mem::take(&mut self.handler_mut().second.first);
        self.handler_mut().second.first = handler.with_login_gate(gate);
        self
    }

    /// Check the handshake titles' logins against the Konami ID check before
    /// them, on this service's bridge and catalog alike. See
    /// [`crate::konami_login`].
    pub fn with_konami_logins(mut self, logins: crate::konami_login::KonamiLogins) -> Self {
        let bridge = std::mem::take(&mut self.handler_mut().first);
        self.handler_mut().first = bridge.with_konami_logins(logins.clone());
        let account = std::mem::take(&mut self.handler_mut().second.first);
        self.handler_mut().second.first = account.with_konami_logins(logins.clone());
        let catalog = std::mem::take(&mut self.handler_mut().second.second);
        self.handler_mut().second.second = catalog.with_konami_logins(logins);
        self
    }
}

impl AccountHandler {
    /// What to report in `account_first_login`.
    ///
    /// The seam for the identity story this era does not have yet. A real
    /// deployment answers it per account; with nothing to look the account up
    /// in, this is one value for everyone and the honest default is "not the
    /// first time", because claiming a first login for a returning player is the
    /// error that would send a client somewhere unexpected.
    pub fn first_login(mut self, yes: bool) -> Self {
        self.first_login = yes;
        self
    }

    /// Player profiles this account reports for `CMD_GET_PLAYERLIST` and
    /// `CMD_GET_PLAYERINFO`.
    ///
    /// Another seam this era does not have identity for: this handler has no
    /// way to look up which profiles belong to the connection that just asked,
    /// so a deployment hands them over directly. The default is an empty list,
    /// which is a real answer and not a placeholder - it is what
    /// `CMD_GET_PLAYERLIST` sends for an account with no profiles yet, and
    /// `CMD_GET_PLAYERINFO` falls back to [`PlayerInfo::default`] for the same
    /// reason: there is nobody to build one from.
    ///
    /// `CMD_GET_PLAYERINFO` answers about the first profile in the list. This
    /// era's session does not carry "which profile is active" any more than it
    /// carries which account is asking, so a single-profile deployment is the
    /// only case this can answer correctly; see [`crate::playerinfo`] for what
    /// it does and does not know about a real profile.
    pub fn players(mut self, players: Vec<Profile>) -> Self {
        self.players = players;
        self
    }
}

impl AccountHandler {
    /// Whether another handler in the chain owns `command` for this title.
    ///
    /// PES 2014 keeps the Konami ID with the player's other settings
    /// (`crate::pes2021_settings`), where it can be stored and handed back;
    /// this handler would answer it with the account's name or nothing.
    fn defers(&self, command: &str) -> bool {
        command == "CMD_GET_KONAMIID" && self.identity.title() == pes_proto::Title::Pes2014
    }

    /// The player this session created, as a list entry.
    ///
    /// Its id is the platform id the HTTP side saw, which is the only
    /// identifier this generation's TCP connection can be tied back to, and it
    /// is what a recorded session answers `CMD_GET_PLAYER_DATA` with (observed).
    /// The defaults a title needs, the same idea as `GateHandler::for_title`.
    pub fn for_title(title: pes_proto::Title) -> Self {
        use pes_proto::Title::*;
        Self {
            player_data_as_record: title.is_2017_dialect(),
            names_by_record: title == Pes2019,
            handshake_era: matches!(title, Pes2010 | Pes2011 | Pes2012 | Pes2013),
            ..Self::default()
        }
    }

    /// The player this account just created, as the player list reports it.
    ///
    /// **The id is the one the World uses for the same name**, and that is the
    /// point of it. This context used to derive a pid from the Steam id, or 1
    /// when there was none, while the World keys a profile by
    /// `crate::bridge::stable_id` of the name - so a client was told `pid=1`
    /// here, asked the menu about `pid=1`, and the World had never heard of it.
    /// One player, two ids, depending on which context answered.
    ///
    /// The symptom was a long way from the cause: `CMD_GET_PLAYERINFO` came back
    /// refused with `NoSuchRoom`, which is what the World says when a profile
    /// lookup finds nothing, and a retail PES 2013 stops at "Unable to connect."
    /// (observed).
    ///
    /// The 2017 and 2021 generation key their World profiles differently: by
    /// the low 32 bits of the connection's platform id, the `pid` a PES 2021
    /// client names itself by (observed; see `crate::pes2021_world`). PES 2017
    /// reads its player list from here and then asks the menu for that `pid`,
    /// so a name-derived id sent it to a player the World did not have, and
    /// `CMD_GET_PLAYERINFO` was refused (`CODE:TTET145`, observed).
    fn created_summary(&self) -> Option<PlayerSummary> {
        let identity = self.identity.get();
        let name = self.own_name(identity.as_deref())?;
        let platform_pid = self.identity.pid();
        let pid = match platform_pid {
            Some(pid) if !self.handshake_era => pid,
            _ => i64::from(crate::bridge::stable_id(&name)),
        };
        Some(PlayerSummary {
            pid,
            name,
            ..PlayerSummary::default()
        })
    }
}

impl ContextHandler for AccountHandler {
    fn context(&self) -> Context {
        Context::Account
    }

    fn commands(&self) -> &'static [&'static str] {
        ACCOUNT_COMMANDS
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        if self.defers(command) {
            return None;
        }
        match command {
            // The client reads only `result`. A bare success is the whole
            // answer.
            "CMD_CREATE_PLAYER" | "CMD_CHECK_STRING" => Some(Fidelity::Complete),
            // Three error slots, all three sent, once the title is one they were
            // read from. See the module doc comment and `handshake_era`.
            "CMD_SET_PLAYERPROFILE" if self.handshake_era => Some(Fidelity::Full),
            // One field, its name read from the client, and this handler can
            // only answer it with the account it has rather than the Konami
            // account the HTTP side authenticated. Partial for that reason, not
            // for a missing field.
            "CMD_GET_KONAMIID" if self.handshake_era => Some(Fidelity::Partial),
            // One field, known by name, and this handler sends it.
            "CMD_LOGIN" => Some(Fidelity::Full),
            // The reply's only field is observed and this handler sends it. The
            // code itself is never verified, which is a gap in identity rather
            // than in this envelope.
            "CMD_GET_CHALLENGECODE" => Some(Fidelity::Partial),
            // The recorded session's reply carries nothing but the result, and the
            // identity the client sent is not kept. Partial until something
            // does keep it.
            "CMD_SEND_PSID" => Some(Fidelity::Partial),
            // The field names are observed, in the binary rather than on the
            // wire, and what each carries is inferred from what the client does
            // with the answer.
            "CMD_GET_PLAYER_DATA" => Some(Fidelity::Partial),
            // Every field both replies carry is now observed, from the
            // captured session, and this handler sends them. See the module
            // doc comment for why these moved out of the partial group below.
            "CMD_GET_PLAYERLIST" | "CMD_GET_PLAYERINFO" => Some(Fidelity::Full),
            // Their whole reply is observed from a recorded session of this
            // generation, and every name in it that the client can read is
            // sent. See `EMPTY_ON_ACCOUNT` and `DIVISION_UNCHANGED`.
            "CMD_GET_PRIVATEINFO"
            | "CMD_SEARCH_PLAYER"
            | "CMD_GET_PLAYERNUMBERS"
            | "CMD_GET_DIVISIONUPDATE"
                if self.handshake_era =>
            {
                Some(Fidelity::Full)
            }
            // `CMD_SET_LANGUAGE` appears in the flow but not in the per-command
            // table, so nothing establishes what its response carries. Partial
            // rather than complete: an absence of evidence is not evidence that
            // a bare reply is enough.
            other if ACCOUNT_COMMANDS.contains(&other) => Some(Fidelity::Partial),
            _ => None,
        }
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        if !ACCOUNT_COMMANDS.contains(&command) || self.defers(command) {
            return None;
        }
        let mut reply = envelope::reply_to(request, ResultCode::NoErr);
        if command == "CMD_LOGIN" {
            self.identity.clear();
            if !self.admit_login(request) {
                // Chosen: no capture shows this era's CMD_LOGIN refusing a
                // player, because a recorded session never had a reason to.
                // `ERR_REFUSED` is this era's general-purpose refusal
                // elsewhere; nothing establishes whether this specific
                // client build reads it as more than "try again".
                reply = envelope::reply_to(request, ResultCode::Refused);
            }
        }
        // READ: PES 2014's login decoder reads `first_login` as text (a number
        // there would fail its type test and be ignored). INFERRED: `YES` or
        // `NO` like every flag of this family, and what the client does with
        // `YES`. CHOSEN: `NO`, the account is not shown a first-login flow.
        if command == "CMD_LOGIN"
            && self.identity.title() == pes_proto::Title::Pes2014
            && reply.text(envelope::RESULT) == Some("NOERR")
        {
            reply.set_text("first_login", "NO");
        }
        if command == "CMD_GET_CHALLENGECODE" {
            let code = challenge_code();
            if let Ok(mut seen) = self.challenges.0.lock() {
                seen.push(code.clone());
                if seen.len() > 4 {
                    seen.remove(0);
                }
            }
            reply.set_text(ACCOUNT_CHALLENGE_CODE, &code);
        }
        // Three error slots, one per field of the profile the client just sent,
        // and `"0"` in each means accepted. Nothing here validates a profile, so
        // nothing here can reject one.
        if command == "CMD_SET_PLAYERPROFILE" && self.handshake_era {
            for field in crate::pes2013_menu::PROFILE_ERRORS {
                reply.set_text(field, "0");
            }
        }
        // Counts of things this deployment has none of, and the division
        // notice. Both read off a recorded session. See `EMPTY_ON_ACCOUNT`.
        if self.handshake_era {
            if let Some((_, fields)) = EMPTY_ON_ACCOUNT.iter().find(|(name, _)| *name == command) {
                for field in *fields {
                    reply.set_num(field, 0);
                }
            }
            // The client asks this on the account server, not only on the
            // menu one, and its consumer reads all ten; run under emulation it
            // found none in a bare reply and took its default of 123 for each.
            // Zero, a player with no recorded history, for a service with no
            // World behind it. With one, PES 2013's bridge answers this from
            // the player's record first; see `crate::match_records`.
            if command == "CMD_GET_LASTLOGINMATCHESRESULT" {
                for field in crate::menu::LAST_LOGIN_MATCHES_FIELDS {
                    reply.set_num(field, 0);
                }
            }
            if command == "CMD_GET_DIVISIONUPDATE" {
                reply.set_text(DIVISION_UNCHANGED.0, DIVISION_UNCHANGED.1);
            }
        }
        // The Konami account behind this player. The name it was created under
        // is what this context has; the Konami id itself is checked on the HTTP
        // side, which this handler cannot see. Empty rather than invented when
        // there is no player yet.
        if command == "CMD_GET_KONAMIID" && self.handshake_era {
            reply.set_text("konamiid", &self.created.current().unwrap_or_default());
        }
        if command == "CMD_CREATE_PLAYER" {
            if let Some(name) = request.text(PLAYER_NAME) {
                let created = match self.identity.get() {
                    Some(id) => self.created.create_for(&id, name),
                    // A Steam-era connection that has not logged in has no
                    // id of its own, and the store-wide one is whoever
                    // authenticated last.
                    None if !self.handshake_era => false,
                    None => self.created.create(name),
                };
                // Chosen: `ERR_REFUSED`, this era's general refusal, for an
                // account past `MAX_PLAYER_CREATIONS`. A client that created
                // its player once never sees it.
                if !created {
                    reply = envelope::reply_to(request, ResultCode::Refused);
                }
            }
        }
        if command == "CMD_GET_PLAYER_DATA" {
            // A connection that logged in is answered about its own player and
            // nobody else's; one that did not falls back to the store's.
            let own = self.identity.get();
            let name = self.own_name(own.as_deref());
            // "YES" or "NO", as text. Sent as a number the client does not
            // read it as the answer to "does this account have a player", and
            // what it does instead is create one it already has, or walk a
            // structure it never filled in and crash (observed, repeatedly).
            reply.set_text(PLAYER_HAS_DATA, if name.is_some() { "YES" } else { "NO" });
            if let Some(name) = name {
                let id = own
                    .or_else(|| {
                        self.handshake_era
                            .then(|| self.created.steam_id())
                            .flatten()
                    })
                    .unwrap_or_else(|| UNKNOWN_PLATFORM_ID.into());
                // The player's own platform id, as a number. A recorded session
                // answers with the Steam id here (observed).
                // Every title but PES 2021 is told its own per-title id, so
                // the `pid` it names itself by is the one the World keys it by.
                let pid = match self.identity.title() {
                    pes_proto::Title::Pes2021 => id.parse().unwrap_or(1),
                    title => title_pid(title, &id).unwrap_or(1),
                };
                reply.set_num(PLAYER_ID, pid);
                reply.set_record(PLAYER_PROFILE_NAME, player_record(&name, &id));
            }
        }
        // `CMD_LOGIN` is answered with `result` and nothing else. The field
        // this used to add, `account_first_login`, is named in a PES 2010
        // decompile and a recorded session does not send it (observed).
        // Whether an older generation's client wants it is untested, which is
        // why `first_login` stays: see [`AccountHandler::first_login`].
        let _ = self.first_login;
        if command == "CMD_GET_PLAYERLIST" {
            let mut summaries: Vec<PlayerSummary> = self
                .players
                .iter()
                .map(PlayerSummary::from_profile)
                .collect();
            // A player created this session belongs in the list, and leaving it
            // out is not a missing feature but a loop: the client creates one,
            // asks for the list, does not find it and creates it again. A
            // retail PES 2017 does that forever, several times a second, with
            // every reply `NOERR` and nothing in any log to say what is wrong.
            if let Some(created) = self.created_summary() {
                summaries.push(created);
            }
            if self.handshake_era {
                summaries = summaries
                    .into_iter()
                    .map(PlayerSummary::with_pes2013_division)
                    .collect();
            }
            if self.player_data_as_record {
                playerinfo::write_player_record(&mut reply, &summaries);
            } else {
                playerinfo::write_player_list(&mut reply, &summaries);
            }
        }
        if command == "CMD_GET_PLAYERINFO" {
            // No notion of "the active profile" exists yet, so this answers
            // about the first configured one, or about the one this session
            // created when a deployment configured none.
            let info = match self.players.first() {
                Some(profile) => PlayerInfo::from_profile(profile),
                None => match self.own_name(self.identity.get().as_deref()) {
                    Some(name) => PlayerInfo {
                        name,
                        ..PlayerInfo::default()
                    },
                    None => PlayerInfo::default(),
                },
            };
            if self.player_data_as_record {
                playerinfo::write_player_info_2017(&mut reply, &info);
            } else {
                info.write_into(&mut reply);
            }
        }
        if self.names_by_record {
            name_by_record(&mut reply);
        }
        Some(reply)
    }
}

/// PES 2019 reads a player's name out of a `pname` record, at the top of a
/// `CMD_GET_PLAYERINFO` reply and inside `player_data` of a
/// `CMD_GET_PLAYERLIST` reply (READ, the decoders at `0x150123780` and the
/// command schema: `pname` then `name`, `xuid_one`, `psn_user_id`,
/// `is_deleted`, the last four one level deeper). The flat `name` PES 2017 and
/// PES 2018 read is not looked at, so it was left unnamed on screens that take
/// the name from here (OBSERVED: the default clan name read "NotImplement's
/// Clan"). The flat key stays, because a reply is only ever added to.
fn name_by_record(reply: &mut KvMessage) {
    if let Some(name) = reply.text("name").map(str::to_string) {
        reply.set_record("pname", crate::pairing::player_name(&name));
    }
    if let Some(mut data) = reply.record("player_data").cloned() {
        if let Some(name) = data.text("name").map(str::to_string) {
            data.set_record("pname", crate::pairing::player_name(&name));
            reply.set_record("player_data", data);
        }
    }
}

/// The record a client reads its own player out of.
///
/// Observed from the recorded session's reply, which answers every identity field with
/// the same platform id under every name it might be asked for. The aliases are
/// reproduced because absent and empty are the two things that crash this
/// client, and there is no way to tell from outside which of them it reads.
fn player_record(name: &str, platform_id: &str) -> KvMessage {
    let mut platform = KvMessage::new();
    platform
        .set_num(PLAYER_ACCOUNT_ID, platform_id.parse().unwrap_or(1))
        .set_text("is_valid_cache", "1")
        .set_text("online_id", name);
    for alias in PLATFORM_ID_ALIASES {
        platform.set_text(alias, platform_id);
    }

    let mut record = KvMessage::new();
    record
        .set_text(PLAYER_NAME, name)
        .set_text("is_deleted", "0");
    for alias in ["steam_id", "steam_id64", "steamid", PLAYER_XUID] {
        record.set_text(alias, platform_id);
    }
    record.set_record("psn_user_id", platform);
    record
}

/// Sixteen random bytes as uppercase hex.
///
/// The recorded session carries a constant here, which would be simpler to copy and
/// wrong to: a challenge that never changes is not a challenge. Nothing in this
/// project verifies the response yet, so this costs nothing today and is the
/// shape the field will need when something does.
fn challenge_code() -> String {
    let mut bytes = [0u8; 16];
    // A failure to read the system's randomness is not something a reply can
    // recover from, and a predictable fallback would be worse than loud.
    getrandom::fill(&mut bytes).expect("the operating system has a random source");
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

#[cfg(test)]
mod tests {
    /// A connection's player id is tagged with its title in the store it was
    /// given, which is what keeps a title's tables to its own players.
    #[test]
    fn a_connections_pid_is_tagged_with_its_title() {
        let store = crate::player_settings::PlayerSettings::default();
        let identity =
            ConnectionIdentity::for_title(pes_proto::Title::Pes2016).with_titles(store.clone());
        identity.set("76561198101724527".to_string());
        let pid = identity.pid().expect("a pid");
        assert_eq!(store.title_of(pid).as_deref(), Some("pes2016"));
    }

    /// The 2014 client's login, as observed: empty `username`, base64 `hash`.
    #[test]
    fn an_empty_username_is_identified_by_its_hash() {
        let mut login = request("CMD_LOGIN");
        login.set_text("username", "");
        login.set_text("hash", "xMmCY4xu8MNDIcUxlSj+WQ==");
        let id = login_platform_id(&login).expect("the digest names the account");
        assert_eq!(id, 0xc4c982638c6ef0c3_u64.to_string());
        // A typed Login ID that happens to be hex is still not a platform id.
        login.set_text("username", "dead");
        login.set_text("platform", "PC");
        assert_eq!(login_platform_id(&login).as_deref(), Some(id.as_str()));
        login.set_text("hash", "");
        assert_eq!(login_platform_id(&login), None);
    }

    /// OBSERVED, PES 2018: a Steam client's login carries `platform` `PC` and the
    /// hex of its Steam id, which is the platform id and not a typed Login ID.
    #[test]
    fn a_steam_id_username_on_a_pc_login_is_the_platform_id() {
        let mut login = request("CMD_LOGIN");
        login.set_text("username", "1100001086e7d6f");
        login.set_text("platform", "PC");
        login.set_text("hash", "4p0xTaYIRqe5QNllVK4vJw==");
        assert_eq!(
            login_platform_id(&login).as_deref(),
            Some("76561198101724527")
        );
    }

    #[test]
    fn a_created_player_comes_back_in_the_player_list() {
        // The loop this prevents: the client creates a player, asks for the
        // list, does not find it, and creates it again, forever.
        let handler = AccountHandler::default();
        handler.created.remember_steam_id("76561198101724527");
        handler.identity.set("76561198101724527".to_string());

        let mut create = request("CMD_CREATE_PLAYER");
        create.set_text("name", "tester");
        handler.answer(&create).expect("answered");

        let listed = handler
            .answer(&request("CMD_GET_PLAYERLIST"))
            .expect("answered");
        assert_eq!(listed.num("player_count"), Some(1));
        let entries = listed
            .list("player_data")
            .expect("the created player is listed");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].text("name"), Some("tester"));
    }

    /// The player list's `pid` is the id the World keys this player by, so the
    /// client's next request for it is answered.
    #[test]
    fn pes2017_lists_the_player_by_the_worlds_id() {
        let handler = AccountHandler::for_title(pes_proto::Title::Pes2017);
        let mut login = request("CMD_LOGIN");
        login.set_text("username", &format!("{:x}", 76561198101724527u64));
        handler.answer(&login).expect("answered");
        let mut create = request("CMD_CREATE_PLAYER");
        create.set_text("name", "tester");
        handler.answer(&create).expect("answered");
        let reply = handler
            .answer(&request("CMD_GET_PLAYERLIST"))
            .expect("answered");
        let pid = reply.record("player_data").and_then(|r| r.num("pid"));
        assert_eq!(pid, Some((76561198101724527u64 & 0xffff_ffff) as i64));
    }

    #[test]
    fn pes2017_gets_one_record_where_the_others_get_a_list() {
        // PES 2017 reads player_data as a single map and faults on the array,
        // at the first instruction of the loop that walks it. See
        // `playerinfo::write_player_record`.
        let handler = AccountHandler::for_title(pes_proto::Title::Pes2017);
        handler.identity.set("76561198101724527".to_string());
        let mut create = request("CMD_CREATE_PLAYER");
        create.set_text("name", "tester");
        handler.answer(&create).expect("answered");

        let reply = handler
            .answer(&request("CMD_GET_PLAYERLIST"))
            .expect("answered");
        assert_eq!(reply.num("player_count"), Some(1));
        assert!(
            reply.list("player_data").is_none(),
            "not a list for this title"
        );
        assert_eq!(
            reply.record("player_data").and_then(|r| r.text("name")),
            Some("tester"),
        );

        let others = AccountHandler::for_title(pes_proto::Title::Pes2021);
        others.answer(&create).expect("answered");
        let reply = others
            .answer(&request("CMD_GET_PLAYERLIST"))
            .expect("answered");
        assert!(
            reply.list("player_data").is_some(),
            "a list everywhere else"
        );
    }

    #[test]
    fn pes2019_names_a_player_in_a_pname_record_and_pes2018_does_not() {
        for (title, record) in [
            (pes_proto::Title::Pes2019, true),
            (pes_proto::Title::Pes2018, false),
        ] {
            let handler = AccountHandler::for_title(title);
            handler.identity.set("76561198101724527".to_string());
            let mut create = request("CMD_CREATE_PLAYER");
            create.set_text("name", "tester");
            handler.answer(&create).expect("answered");

            let info = handler
                .answer(&request("CMD_GET_PLAYERINFO"))
                .expect("answered");
            let list = handler
                .answer(&request("CMD_GET_PLAYERLIST"))
                .expect("answered");
            let data = list.record("player_data").expect("player_data");
            assert_eq!(
                info.record("pname").and_then(|p| p.text("name")),
                record.then_some("tester"),
                "{title:?}"
            );
            assert_eq!(
                data.record("pname").and_then(|p| p.text("name")),
                record.then_some("tester"),
                "{title:?}"
            );
        }
    }

    #[test]
    fn pes2017_playerinfo_is_the_nested_shape_and_not_the_flat_one() {
        // Sent the 2010-2013 shape this client faults inside msgpack. Its own
        // vocabulary is nested records; see `playerinfo::write_player_info_2017`.
        let handler = AccountHandler::for_title(pes_proto::Title::Pes2017);
        handler.identity.set("76561198101724527".to_string());
        let mut create = request("CMD_CREATE_PLAYER");
        create.set_text("name", "tester");
        handler.answer(&create).expect("answered");

        let reply = handler
            .answer(&request("CMD_GET_PLAYERINFO"))
            .expect("answered");
        assert_eq!(reply.text("name"), Some("tester"));
        for record in ["rankmatch_stats", "myclub_stats", "myclub_coach_stats"] {
            let stats = reply
                .record(record)
                .unwrap_or_else(|| panic!("{record} is a record"));
            assert_eq!(stats.text("division"), Some("D3C"));
            assert_eq!(stats.num("lostGoal"), Some(0));
        }
        assert!(reply.record("regist_team_info").is_some());

        // None of the older generation's spelling, which this client faults on.
        assert_eq!(reply.text("div"), None);
        assert_eq!(reply.text("desired_position[0]"), None);
        assert_eq!(reply.num("teamLog[0]"), None);
    }
    use super::*;

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, 4);
        m.set_text(envelope::MSG, command);
        m.set_text(envelope::SVRTYPE, Context::Account.svrtype());
        m
    }

    /// The field set is exact in both directions: a client sent less than this
    /// offers to create a player it already has, and one sent more exits.
    #[test]
    fn the_player_data_reply_carries_these_fields_and_no_others() {
        let handler = AccountHandler::default();
        handler.identity.set("76561198101724527".to_string());
        handler.answer(&{
            let mut m = request("CMD_CREATE_PLAYER");
            m.set_text(PLAYER_NAME, "someone");
            m
        });
        let reply = handler
            .answer(&request("CMD_GET_PLAYER_DATA"))
            .expect("answered");

        // "YES" as text. A number here is not read as the answer at all.
        assert_eq!(reply.text(PLAYER_HAS_DATA), Some("YES"));

        // A record, carrying the name and every platform-id alias a live
        // server answers with. Absent and empty both crash the client, so the
        // test is that each one is there and non-empty.
        let player = reply
            .record(PLAYER_PROFILE_NAME)
            .expect("pname is a record");
        assert_eq!(player.text(PLAYER_NAME), Some("someone"));
        assert_eq!(player.text("is_deleted"), Some("0"));
        for alias in ["steam_id", "steam_id64", "steamid", PLAYER_XUID] {
            assert!(
                player.text(alias).is_some_and(|v| !v.is_empty()),
                "{alias} is empty"
            );
        }

        let platform = player.record("psn_user_id").expect("the nested identity");
        assert_eq!(platform.text("online_id"), Some("someone"));
        assert!(platform.num(PLAYER_ACCOUNT_ID).is_some());
        for alias in PLATFORM_ID_ALIASES {
            assert!(
                platform.text(alias).is_some_and(|v| !v.is_empty()),
                "{alias} is empty"
            );
        }
    }

    /// The id a client authenticated with over HTTP is what the gate answers
    /// with, because nothing on the gate's own connection carries it.
    #[test]
    fn the_platform_id_seen_at_authentication_is_the_one_answered_with() {
        let handler = AccountHandler::default();
        // In the order a client does it: authenticated over HTTP, then
        // created its player over TCP.
        handler.created.remember_steam_id("76561198000000000");
        handler.identity.set("76561198000000000".to_string());
        handler.answer(&{
            let mut m = request("CMD_CREATE_PLAYER");
            m.set_text(PLAYER_NAME, "someone");
            m
        });

        let reply = handler
            .answer(&request("CMD_GET_PLAYER_DATA"))
            .expect("answered");
        assert_eq!(reply.num(PLAYER_ID), Some(76561198000000000));
        let player = reply
            .record(PLAYER_PROFILE_NAME)
            .expect("pname is a record");
        assert_eq!(player.text("steamid"), Some("76561198000000000"));
    }

    /// The shape the recorded session carries: 32 uppercase hex characters, and a
    /// different 32 every time.
    #[test]
    fn the_challenge_code_is_sixteen_fresh_bytes_in_hex() {
        let handler = AccountHandler::default();
        let read = || {
            handler
                .answer(&request("CMD_GET_CHALLENGECODE"))
                .expect("answered")
                .text(ACCOUNT_CHALLENGE_CODE)
                .expect("the reply carries a challenge")
                .to_string()
        };
        let code = read();
        assert_eq!(code.len(), 32, "{code}");
        assert!(
            code.bytes()
                .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b)),
            "uppercase hex only: {code}",
        );
        assert_ne!(code, read(), "a constant challenge is not a challenge");
    }

    /// One PES 2014 connection: the Konami ID check and the identity it ends in.
    fn pes2014_connection(
        logins: &crate::konami_login::KonamiLogins,
    ) -> (AccountHandler, ConnectionIdentity) {
        let identity = ConnectionIdentity::for_title(pes_proto::Title::Pes2014);
        let handler = AccountHandler::default()
            .with_identity(identity.clone())
            .with_konami_logins(logins.clone());
        (handler, identity)
    }

    fn pes2014_login(handler: &AccountHandler, hash: &str) {
        let mut login = request("CMD_LOGIN");
        login.set_text("username", "");
        login.set_text("platform", "PC");
        login.set_text("hash", hash);
        handler.answer(&login).expect("answered");
    }

    #[test]
    fn two_hashes_for_one_konami_id_are_one_account() {
        let logins = crate::konami_login::KonamiLogins::new(crate::konami_login::Unbound::Admit);
        logins.record("pe", "x");
        let (first, id_one) = pes2014_connection(&logins);
        pes2014_login(&first, "mixNs4PUt0oELL1erQoryQ==");
        // A relaunch: a new HTTP post, then a login with another hash.
        logins.record("pe", "x");
        let (second, id_two) = pes2014_connection(&logins);
        pes2014_login(&second, "RXjsJYAkcXk+M2oNCK2eCA==");
        assert_eq!(id_one.get(), Some(konami_account_id("pe")));
        assert_eq!(id_one.get(), id_two.get());
        // The pid the client names itself by is the same too.
        assert_eq!(id_one.pid(), id_two.pid());
    }

    #[test]
    fn different_konami_ids_are_different_accounts() {
        let logins = crate::konami_login::KonamiLogins::new(crate::konami_login::Unbound::Admit);
        logins.record("pe", "x");
        let (a, id_a) = pes2014_connection(&logins);
        pes2014_login(&a, "mixNs4PUt0oELL1erQoryQ==");
        logins.record("bobby", "y");
        let (b, id_b) = pes2014_connection(&logins);
        pes2014_login(&b, "RXjsJYAkcXk+M2oNCK2eCA==");
        assert_eq!(id_a.get(), Some(konami_account_id("pe")));
        assert_eq!(id_b.get(), Some(konami_account_id("bobby")));
        assert_ne!(id_a.get(), id_b.get());
    }

    #[test]
    fn a_login_with_no_post_behind_it_keeps_the_hash_identity() {
        let logins = crate::konami_login::KonamiLogins::new(crate::konami_login::Unbound::Admit);
        let (a, id) = pes2014_connection(&logins);
        pes2014_login(&a, "xMmCY4xu8MNDIcUxlSj+WQ==");
        assert_eq!(id.get(), Some(0xc4c982638c6ef0c3_u64.to_string()));
    }

    #[test]
    fn a_typed_login_id_that_was_posted_names_the_account() {
        let logins = crate::konami_login::KonamiLogins::new(crate::konami_login::Unbound::Admit);
        logins.record("Bobby", "y");
        let (a, id) = pes2014_connection(&logins);
        let mut login = request("CMD_LOGIN");
        login.set_text("username", "bobby");
        login.set_text("platform", "PC");
        login.set_text("hash", "RXjsJYAkcXk+M2oNCK2eCA==");
        a.answer(&login).expect("answered");
        assert_eq!(id.get(), Some(konami_account_id("bobby")));
    }

    #[test]
    fn every_command_in_the_documented_flow_is_answered() {
        let handler = AccountHandler::default();
        for command in ACCOUNT_COMMANDS {
            let reply = handler
                .answer(&request(command))
                .expect("{command} is answered");
            assert_eq!(reply.text(envelope::RESULT), Some("NOERR"), "{command}");
            assert_eq!(
                reply.num(envelope::RQID),
                Some(4),
                "{command} must echo rqid"
            );
        }
    }

    /// A recorded session answers this with `result` and nothing else, and a field
    /// added on top of that is a field the client did not ask for.
    #[test]
    fn login_carries_nothing_but_the_result() {
        let reply = AccountHandler::default()
            .answer(&request("CMD_LOGIN"))
            .unwrap();
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
        assert!(reply.get(ACCOUNT_FIRST_LOGIN).is_none());
        assert_eq!(
            reply.len(),
            3,
            "msgid, rqid, result: {}",
            reply.to_payload()
        );
    }

    /// Only login carries it. Adding it everywhere would be inventing fields for
    /// commands whose responses nobody has read.
    #[test]
    fn no_other_command_carries_the_login_field() {
        let handler = AccountHandler::default();
        for command in ACCOUNT_COMMANDS.iter().filter(|c| **c != "CMD_LOGIN") {
            let reply = handler.answer(&request(command)).unwrap();
            assert_eq!(reply.get(ACCOUNT_FIRST_LOGIN), None, "{command}");
        }
    }

    /// The point of the taxonomy: ten of these are as finished as anyone can
    /// make them, and knowing which ten is what stops the rest being forgotten.
    /// `CMD_GET_PLAYERLIST` and `CMD_GET_PLAYERINFO` joined this list once the
    /// captured session settled their fields; see the module doc comment.
    /// Four more joined when the same capture's counts were read out of it and
    /// filtered through the client's own field names, and one when this
    /// generation's binary contradicted the PES 2010 decompile about
    /// `CMD_SET_PLAYERPROFILE`.
    ///
    /// Built for a title rather than with `default`, because several of these
    /// answers are this generation's alone. See `handshake_era`.
    #[test]
    fn ten_commands_are_settled_and_the_rest_are_not() {
        let handler = AccountHandler::for_title(pes_proto::Title::Pes2013);
        let mut settled = handler.settled();
        settled.sort_unstable();
        assert_eq!(
            settled,
            [
                "CMD_CHECK_STRING",
                "CMD_CREATE_PLAYER",
                "CMD_GET_DIVISIONUPDATE",
                "CMD_GET_PLAYERINFO",
                "CMD_GET_PLAYERLIST",
                "CMD_GET_PLAYERNUMBERS",
                "CMD_GET_PRIVATEINFO",
                "CMD_LOGIN",
                "CMD_SEARCH_PLAYER",
                "CMD_SET_PLAYERPROFILE",
            ],
        );
        // The observed counts are this generation's. A title they were not read
        // from gets the bare acknowledgement and says so.
        assert_eq!(
            handler.fidelity("CMD_GET_PRIVATEINFO"),
            Some(Fidelity::Full)
        );
        let later = AccountHandler::for_title(pes_proto::Title::Pes2021);
        assert_eq!(
            later.fidelity("CMD_GET_PRIVATEINFO"),
            Some(Fidelity::Partial)
        );
        assert!(!later.settled().contains(&"CMD_SEARCH_PLAYER"));
        assert_eq!(handler.fidelity("CMD_NOT_A_COMMAND"), None);
    }

    #[test]
    fn playerlist_defaults_to_an_empty_answer_with_no_players_configured() {
        let reply = AccountHandler::default()
            .answer(&request("CMD_GET_PLAYERLIST"))
            .unwrap();
        assert_eq!(reply.num("player_count"), Some(0));
        assert_eq!(reply.list("player_data"), Some(&[][..]));
    }

    #[test]
    fn playerinfo_defaults_to_playerinfo_default_with_no_players_configured() {
        let reply = AccountHandler::default()
            .answer(&request("CMD_GET_PLAYERINFO"))
            .unwrap();
        // `name` is sent, `div` is not: the consumer, run under emulation,
        // asks for the one and never the other. See `PlayerInfo::write_into`.
        assert!(reply.text("name").is_some());
        assert_eq!(reply.text("div"), None);
        assert_eq!(reply.text("skill_level"), Some("BEGINNER"));
        assert_eq!(reply.num("rating"), Some(500));
    }

    #[test]
    fn configured_players_are_reported_by_both_commands() {
        let profile = Profile::new(
            pes_world::ids::ProfileId(3),
            pes_world::ids::UserId(1),
            pes_world::model::Name::new("P3z3tc"),
        );
        let handler = AccountHandler::default().players(vec![profile]);

        let list_reply = handler.answer(&request("CMD_GET_PLAYERLIST")).unwrap();
        assert_eq!(list_reply.num("player_count"), Some(1));
        let entries = list_reply.list("player_data").unwrap();
        assert_eq!(entries[0].text("name"), Some("P3z3tc"));

        // The player record no longer carries a name: `CMD_GET_PLAYERLIST`
        // above is where the client reads one, and `CMD_GET_PLAYERINFO`'s
        // consumer does not.
        let info_reply = handler.answer(&request("CMD_GET_PLAYERINFO")).unwrap();
        assert_eq!(info_reply.text("result"), Some("NOERR"));
        assert_eq!(info_reply.num("rating"), Some(500));
    }

    /// With no gate wired, every login succeeds, as it always did.
    #[test]
    fn every_login_succeeds_because_nothing_authenticates_yet() {
        let mut wrong = request("CMD_LOGIN");
        wrong.set_text("loginid", "nobody");
        wrong.set_text("loginid_password", "wrong");
        let reply = AccountHandler::default().answer(&wrong).unwrap();
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
    }

    fn login_gate(mode: pes_identity::AuthMode) -> pes_identity::LoginGate {
        struct Memory(pes_identity::provider::MemoryIdentity, u32);
        impl pes_identity::LoginBackend for Memory {
            fn login(
                &mut self,
                credential: &pes_identity::Credential,
                mode: pes_identity::AuthMode,
                default_name: &str,
            ) -> Result<pes_identity::Resolution, pes_identity::IdentityError> {
                use pes_identity::provider::IdentityProvider;
                match self.0.resolve(credential)? {
                    pes_identity::Resolution::Unknown if mode == pes_identity::AuthMode::Open => {
                        let account = pes_identity::provider::Account {
                            id: pes_world::ids::UserId(self.1),
                            display_name: pes_world::model::Name::new(default_name),
                            external_id: None,
                            status: pes_identity::AccountStatus::Active,
                            relay: pes_world::model::RelayPolicy::Direct,
                        };
                        self.1 += 1;
                        self.0.insert(credential.clone(), account.clone());
                        Ok(pes_identity::Resolution::Ok(account))
                    }
                    other => Ok(other),
                }
            }
        }
        pes_identity::LoginGate::new(
            std::sync::Arc::new(std::sync::Mutex::new(Memory(Default::default(), 1))),
            mode,
        )
    }

    /// A CMD_LOGIN whose platform id nobody linked is refused, in registered
    /// mode, rather than answered `NOERR` and let through.
    #[test]
    fn registered_mode_refuses_an_unlinked_platform_id() {
        let handler = AccountHandler::default()
            .with_login_gate(login_gate(pes_identity::AuthMode::Registered));
        let mut login = request("CMD_LOGIN");
        login.set_text("username", &format!("{:x}", 76561198101724527u64));
        let reply = handler.answer(&login).unwrap();
        assert_ne!(
            reply.text(envelope::RESULT),
            Some("NOERR"),
            "{}",
            reply.to_payload()
        );
    }

    /// A link-recording gate: the Memory backend's `link_user` default stores
    /// nothing, so this one keeps what it is told.
    fn recording_gate(
        mode: pes_identity::AuthMode,
        linked: std::sync::Arc<std::sync::Mutex<Vec<(String, i64, u32)>>>,
    ) -> pes_identity::LoginGate {
        struct Recording(
            pes_identity::provider::MemoryIdentity,
            std::sync::Arc<std::sync::Mutex<Vec<(String, i64, u32)>>>,
        );
        impl pes_identity::LoginBackend for Recording {
            fn login(
                &mut self,
                credential: &pes_identity::Credential,
                _: pes_identity::AuthMode,
                _: &str,
            ) -> Result<pes_identity::Resolution, pes_identity::IdentityError> {
                use pes_identity::provider::IdentityProvider;
                self.0.resolve(credential)
            }
            fn link_user(
                &mut self,
                scheme: &str,
                user: i64,
                account: pes_world::ids::UserId,
            ) -> Result<pes_identity::UserLink, pes_identity::IdentityError> {
                self.1
                    .lock()
                    .unwrap()
                    .push((scheme.to_string(), user, account.get()));
                Ok(pes_identity::UserLink::Recorded)
            }
        }
        let mut memory = pes_identity::provider::MemoryIdentity::default();
        memory.insert(
            pes_identity::Credential::Serial("76561198101724527".into()),
            pes_identity::provider::Account {
                id: pes_world::ids::UserId(7),
                display_name: pes_world::model::Name::new("linked"),
                external_id: None,
                status: pes_identity::AccountStatus::Active,
                relay: pes_world::model::RelayPolicy::Direct,
            },
        );
        pes_identity::LoginGate::new(
            std::sync::Arc::new(std::sync::Mutex::new(Recording(memory, linked))),
            mode,
        )
    }

    /// A registered login records the title's pid for the account it
    /// resolved, on each title of the generation; a refused one records none.
    #[test]
    fn an_admitted_login_records_the_pid_it_plays_as() {
        let platform = 76561198101724527u64;
        for title in [
            pes_proto::Title::Pes2015,
            pes_proto::Title::Pes2017,
            pes_proto::Title::Pes2021,
        ] {
            let linked = Arc::default();
            let handler = AccountHandler::for_title(title)
                .with_login_gate(recording_gate(
                    pes_identity::AuthMode::Registered,
                    Arc::clone(&linked),
                ))
                .with_identity(ConnectionIdentity::for_title(title))
                .with_store({
                    let store = AccountStore::default();
                    store.remember_steam_id(&platform.to_string());
                    store
                });
            let mut login = request("CMD_LOGIN");
            login.set_text("username", &format!("{platform:x}"));
            handler.answer(&login).unwrap();
            let pid = title_pid(title, &platform.to_string()).unwrap();
            assert_eq!(
                *linked.lock().unwrap(),
                vec![(title.as_str().to_string(), pid, 7)],
                "{title:?}"
            );
        }
        let linked = Arc::default();
        let handler = AccountHandler::default().with_login_gate(recording_gate(
            pes_identity::AuthMode::Registered,
            Arc::clone(&linked),
        ));
        let mut login = request("CMD_LOGIN");
        login.set_text("username", &format!("{:x}", 76561198000000001u64));
        handler.answer(&login).unwrap();
        assert!(linked.lock().unwrap().is_empty());
    }

    /// The Konami ID check records both ids the typed spelling plays as.
    #[test]
    fn a_konami_id_check_records_the_hash_of_the_spelling_typed() {
        let linked = Arc::default();
        let gate = recording_gate(pes_identity::AuthMode::Registered, Arc::clone(&linked));
        link_konami_login(&gate, "BoBBy", pes_world::ids::UserId(9));
        let got = linked.lock().unwrap().clone();
        assert!(got.contains(&(
            "konami".to_string(),
            i64::from(crate::bridge::stable_id_for("BoBBy")),
            9
        )));
        assert!(got.iter().any(|(s, _, a)| s == "pes2014" && *a == 9));
        assert_ne!(
            crate::bridge::stable_id_for("BoBBy"),
            crate::bridge::stable_id_for("bobby")
        );
    }

    /// The default mode, open, still logs a fresh platform id in even with a
    /// gate wired: it provisions rather than refuses.
    #[test]
    fn open_mode_still_logs_in_with_a_gate_wired() {
        let handler =
            AccountHandler::default().with_login_gate(login_gate(pes_identity::AuthMode::Open));
        let mut login = request("CMD_LOGIN");
        login.set_text("username", &format!("{:x}", 76561198101724527u64));
        let reply = handler.answer(&login).unwrap();
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
    }

    /// A CMD_LOGIN with no platform id (no `username` field, or a malformed
    /// one) names nothing registered mode could have linked, so it is refused
    /// there; open mode answers it as it always did.
    #[test]
    fn a_login_with_no_platform_id_is_refused_only_in_registered_mode() {
        let registered = AccountHandler::default()
            .with_login_gate(login_gate(pes_identity::AuthMode::Registered));
        let reply = registered.answer(&request("CMD_LOGIN")).unwrap();
        assert_eq!(reply.text(envelope::RESULT), Some("ERR_REFUSED"));
        let open =
            AccountHandler::default().with_login_gate(login_gate(pes_identity::AuthMode::Open));
        let reply = open.answer(&request("CMD_LOGIN")).unwrap();
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
    }

    /// `AccountProfile::with_login_gate` reaches the same nested handler
    /// `AccountHandler::with_login_gate` does, through the service's rebuild
    /// path rather than by mutating anything in place.
    #[test]
    fn the_profiles_own_builder_reaches_the_nested_handler() {
        let profile = AccountProfile::new(pes_proto::Title::Pes2013)
            .with_login_gate(login_gate(pes_identity::AuthMode::Registered));
        let mut login = request("CMD_LOGIN");
        login.set_text("username", &format!("{:x}", 76561198101724527u64));
        let reply = profile.handler().second.first.answer(&login).unwrap();
        assert_ne!(
            reply.text(envelope::RESULT),
            Some("NOERR"),
            "{}",
            reply.to_payload()
        );
    }

    /// A gate that knows one issued non-Steam id and never creates anything.
    fn nonsteam_gate(id: &str, mode: pes_identity::AuthMode) -> pes_identity::LoginGate {
        struct Issued(pes_identity::provider::MemoryIdentity);
        impl pes_identity::LoginBackend for Issued {
            fn login(
                &mut self,
                credential: &pes_identity::Credential,
                _: pes_identity::AuthMode,
                _: &str,
            ) -> Result<pes_identity::Resolution, pes_identity::IdentityError> {
                use pes_identity::provider::IdentityProvider;
                self.0.resolve(credential)
            }
        }
        let mut known = pes_identity::provider::MemoryIdentity::new();
        known.insert(
            pes_identity::Credential::NonSteam(id.to_string()),
            pes_identity::provider::Account {
                id: pes_world::ids::UserId(9),
                display_name: pes_world::model::Name::new("issued"),
                external_id: None,
                status: pes_identity::AccountStatus::Active,
                relay: pes_world::model::RelayPolicy::Direct,
            },
        );
        pes_identity::LoginGate::new(
            std::sync::Arc::new(std::sync::Mutex::new(Issued(known))),
            mode,
        )
    }

    fn nonsteam_login(id: u64) -> KvMessage {
        let mut login = request("CMD_LOGIN");
        login.set_text("username", &format!("{id:x}"));
        login.set_text("platform", "PC");
        login
    }

    /// The id alone proves nothing: with no verified ticket behind it a login
    /// is refused, in open mode as well as registered.
    #[test]
    fn a_non_steam_login_without_a_verified_ticket_is_refused_in_both_modes() {
        let id = (pes_identity::nonsteam::PREFIX << 32) | 0xC000_0042;
        for mode in [
            pes_identity::AuthMode::Open,
            pes_identity::AuthMode::Registered,
        ] {
            let handler =
                AccountHandler::default().with_login_gate(nonsteam_gate(&id.to_string(), mode));
            let reply = handler.answer(&nonsteam_login(id)).unwrap();
            assert_ne!(reply.text(envelope::RESULT), Some("NOERR"), "{mode:?}");
        }
    }

    #[test]
    fn a_non_steam_login_after_its_ticket_verified_is_accepted_in_both_modes() {
        let id = (pes_identity::nonsteam::PREFIX << 32) | 0xC000_0042;
        for mode in [
            pes_identity::AuthMode::Open,
            pes_identity::AuthMode::Registered,
        ] {
            let handler =
                AccountHandler::default().with_login_gate(nonsteam_gate(&id.to_string(), mode));
            handler.created.remember_steam_id(&id.to_string());
            let reply = handler.answer(&nonsteam_login(id)).unwrap();
            assert_eq!(reply.text(envelope::RESULT), Some("NOERR"), "{mode:?}");
        }
    }

    /// An id in the issued range that nobody was issued is refused even if the
    /// HTTP step somehow recorded it.
    #[test]
    fn an_unissued_non_steam_id_is_refused_even_when_recorded() {
        let issued = (pes_identity::nonsteam::PREFIX << 32) | 0xC000_0042;
        let other = issued + 1;
        let handler = AccountHandler::default().with_login_gate(nonsteam_gate(
            &issued.to_string(),
            pes_identity::AuthMode::Open,
        ));
        handler.created.remember_steam_id(&other.to_string());
        let reply = handler.answer(&nonsteam_login(other)).unwrap();
        assert_ne!(reply.text(envelope::RESULT), Some("NOERR"));
    }

    #[test]
    fn a_pc_login_in_the_issued_range_names_that_platform_id() {
        let id = (pes_identity::nonsteam::PREFIX << 32) | 0xC000_0042;
        assert_eq!(login_platform_id(&nonsteam_login(id)), Some(id.to_string()));
        // Outside the range a PC login is still derived from its hash.
        let plain = (0x0710_0001u64 << 32) | 5;
        assert_ne!(
            login_platform_id(&nonsteam_login(plain)),
            Some(plain.to_string())
        );
    }

    #[test]
    fn a_command_from_another_context_is_not_this_handler_s() {
        assert!(AccountHandler::default()
            .answer(&request("CMD_GET_SVRLIST"))
            .is_none());
    }
}
