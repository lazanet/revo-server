//! PES 2021's connection to the World, for what needs more than one connection.
//!
//! Everything a PES 2021 client asks is answered by the handlers behind this
//! one, from configuration and per-connection state, and has been since before
//! this existed. Pairing two players cannot be: the second player is on another
//! connection, and only the World can push to it. So this handler answers
//! nothing. It tells the World what the others answered - who logged in, which
//! player they are, where they can be reached, that they are searching - and
//! renders the one World message this generation needs from it, the pairing,
//! as `CMD_WATCH_MATCHING`.
//!
//! The order a client sends these in is observed (the captures under
//! `corpus/pes2021/`): `CMD_LOGIN`, then `CMD_SET_CURRENTPLAYER`, then, on the
//! way into a quick match, `CMD_START_MATCHING`.

use pes_proto::{KvMessage, Title};
use pes_world::command::{Command, Message, NoticeChannel};
use pes_world::ids::wire_pid;
use pes_world::ids::{ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, QuickMatchCriteria, RelayPolicy};
use pes_world::ConnId;

use crate::account::AccountStore;
use crate::context::Context;
use crate::pairing::{watch_matching, MatchMember};
use crate::service::ContextHandler;

/// What every search asks for here, but for its `matching_type`, which keeps
/// Quick Match, myClub and the other modes apart. Chosen: the client's other
/// filters (`class_type`, `ping_level`, ...) are not modelled by the World's
/// criteria.
const CRITERIA: QuickMatchCriteria = QuickMatchCriteria {
    minutes: 10,
    similar_rating: false,
    chat: true,
    mode: 0,
    unranked: false,
};

/// The World mode word for a `matching_type`: its stable hash with the bits
/// the World reads as search flags cleared. Unmasked, a name whose hash
/// carries [`pes_world::model::FOUR_PLAYER_SEARCH`] (`OC_QUICK` does) opened
/// rooms held for four searchers and two players never paired (OBSERVED,
/// PES 2019, 2026-10-21; READ in `QuickMatchCriteria::seats`).
fn search_mode(matching_type: &str) -> u32 {
    crate::bridge::stable_id_for(matching_type)
        & !(pes_world::model::GUEST_SEARCH | pes_world::model::FOUR_PLAYER_SEARCH)
}

#[derive(Debug, Clone)]
pub struct Pes2021World {
    /// PES 2017 and PES 2021 share this handler; the one difference that
    /// reaches it is `CMD_GET_GAMERESULTS`'s shape. See
    /// [`Pes2021World::with_match_records`].
    title: Title,
    /// The title on the wire, when its handlers are another title's
    /// (`Title::chain_title`). Pushes a client waits on are decided by this
    /// one, since the chain title's own client may not wait on them.
    wire: Title,
    /// The player this deployment knows, shared with the account handler.
    pub accounts: AccountStore,
    /// Everyone searching for a quick match, shared with
    /// [`crate::pes2021_menu::Pes2021MenuHandler`]. Held here only so
    /// [`Self::forget`] can release a departing connection's ticket; nothing
    /// else in this handler joins or leaves the queue.
    queue: crate::matchmaking::MatchQueue,
    /// The connection this instance serves, learned from its first request.
    /// A handler is built per connection, and `answer` is not told which.
    conn: std::sync::Arc<std::sync::Mutex<Option<ConnId>>>,
    /// This connection's player id, from its own `CMD_LOGIN`.
    /// `CMD_SET_CURRENTPLAYER` names no player (observed: `player_id=1`, a
    /// slot, and no `pid`; the binary's field table agrees), and the shared
    /// store's Steam id is whoever authenticated last, so the login is the
    /// only source that belongs to this connection.
    player: std::sync::Arc<std::sync::Mutex<Option<i64>>>,
    /// Whether `CMD_GET_GAMERESULTS` is answered from the World. See
    /// [`Pes2021World::with_match_records`].
    match_records: bool,
    /// The identity the account handler admitted this connection under. See
    /// [`Pes2021World::with_identity`].
    identity: Option<crate::account::ConnectionIdentity>,
    /// Where each paired player's myClub form is read from. See
    /// [`Pes2021World::with_form`].
    form: Option<crate::player_settings::PlayerSettings>,
    /// Where a Master League pairing reads each player's team from. See
    /// [`Pes2021World::with_ml_teams`].
    ml_teams: Option<crate::player_settings::PlayerSettings>,
    /// Refuses a search the event this connection is playing has closed. See
    /// [`Pes2021World::with_search_gate`].
    search_gate: Option<crate::pes2021_events::Pes2021Competitions>,
}

/// A default with no title-specific behaviour: [`Title::Pes2021`] is the
/// arbitrary but harmless placeholder, since nothing that reads it (only
/// [`Pes2021World::render_world`]'s `CMD_GET_GAMERESULTS` case) is reached
/// unless [`Pes2021World::with_match_records`] is also called, and every
/// caller that cares about the title uses [`Pes2021World::new`] instead.
impl Default for Pes2021World {
    fn default() -> Self {
        Self {
            title: Title::Pes2021,
            wire: Title::Pes2021,
            accounts: Default::default(),
            queue: Default::default(),
            conn: Default::default(),
            player: Default::default(),
            match_records: false,
            identity: None,
            form: None,
            ml_teams: None,
            search_gate: None,
        }
    }
}

/// The results list, the one read of a player's matches this handler routes.
pub const GET_GAMERESULTS: &str = "CMD_GET_GAMERESULTS";

/// The placement graph's rating list, PES 2014's only. See
/// [`crate::match_records::beginner_rating_2014`].
pub const GET_BEGINNERRATING: &str = "CMD_GET_BEGINNERRATING";

/// The lobby-room task's 10 second poll of the score of the room's match.
pub const GET_GAME_SCORE: &str = "CMD_GET_GAME_SCORE";

/// Each connection's player id, as its `CMD_SET_CURRENTPLAYER` named it.
/// Process-wide because the World's messages are rendered by the dispatcher's
/// copy of this handler, not the connection's own. Released on disconnect by
/// [`ContextHandler::forget`](Pes2021World::forget) below.
fn players() -> &'static std::sync::Mutex<std::collections::HashMap<ConnId, i64>> {
    static PLAYERS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<ConnId, i64>>> =
        std::sync::OnceLock::new();
    PLAYERS.get_or_init(Default::default)
}

/// The name each logged-in player went by, keyed by wire `pid`. The World's
/// `MatchResult` carries profile ids only, and it is rendered by the
/// dispatcher's copy of this handler, so the names the login set are kept here
/// process-wide like [`players`]. Entries stay after a disconnect: a result
/// can arrive for a player who has just left, and a pid maps to one platform
/// account, so the name does not go stale.
fn names() -> &'static std::sync::Mutex<std::collections::HashMap<i64, String>> {
    static NAMES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<i64, String>>> =
        std::sync::OnceLock::new();
    NAMES.get_or_init(Default::default)
}

/// The name `pid` logged in under, or empty when it never did on this process.
pub(crate) fn name_of_pid(pid: i64) -> String {
    names()
        .lock()
        .ok()
        .and_then(|n| n.get(&pid).cloned())
        .unwrap_or_default()
}

/// The World's ids for the player a platform id logs in as under `title`: the
/// account and its one profile are both the `pid` the client names itself by
/// ([`crate::account::title_pid`]; PES 2021's is the low 32 bits of the Steam
/// id, observed: `76561198101724527` is `141458799`), so one Steam account is
/// one profile per title.
fn player_ids(title: Title, platform: &str) -> Option<(UserId, ProfileId, i64)> {
    let pid = crate::account::title_pid(title, platform)?;
    Some((UserId(pid as u32), ProfileId(pid as i32), pid))
}

/// Every PES 2017/2021 player the accounts store holds, as the World's
/// directory keeps them (`World::restore_directory`), under the ids their
/// login gives them in each title of the generation.
///
/// These titles bring their one profile with each login instead of creating
/// it through the World, so nothing in the World's stored events names them,
/// and a player the World's directory does not hold is left out of every list
/// that shows someone offline: a clan's waiting applications and invitations,
/// read back from storage at start-up, stayed invisible until the player who
/// made them logged in again. Seeding from the accounts store is what a
/// start-up needs so those lists show everyone they name.
pub fn directory(accounts: &crate::account::AccountStore) -> Vec<(UserId, ProfileId, String)> {
    accounts
        .platform_players()
        .into_iter()
        .flat_map(|(platform, name)| {
            crate::account::KEY_VALUE_2017_TITLES
                .into_iter()
                .filter_map(move |title| {
                    let (user, profile, _) = player_ids(title, &platform)?;
                    Some((user, profile, name.clone()))
                })
        })
        .collect()
}

/// The player a connection selected, for a handler behind this one that is
/// told the connection and needs the player the World holds it to.
pub fn player_of(conn: ConnId) -> Option<i64> {
    players().lock().ok()?.get(&conn).copied()
}

/// Each paired connection's match: its id, and whether this player uploads
/// (the owner). Written when the pairing is rendered, read by
/// `CMD_GET_MATCHID`, which the client sends next. Released on disconnect by
/// [`ContextHandler::forget`](Pes2021World::forget) below.
/// PES 2014's two members of the quick match each player was paired into, by
/// `pid`, kept so the `FINISH` push that follows the connection check can list
/// the same members (with the addresses the first push carried) without a
/// round trip to the World.
type PairedMembers = (MatchMember, MatchMember);

fn paired_members() -> &'static std::sync::Mutex<std::collections::HashMap<i64, PairedMembers>> {
    static PAIRED: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<i64, PairedMembers>>,
    > = std::sync::OnceLock::new();
    PAIRED.get_or_init(Default::default)
}

/// The `matching_type` of each player's last `CMD_START_MATCHING`, by `pid`,
/// so a pairing can tell a Master League match from an ordinary one: the
/// pairing message carries the members and no search type.
fn search_types() -> &'static std::sync::Mutex<std::collections::HashMap<i64, String>> {
    static TYPES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<i64, String>>> =
        std::sync::OnceLock::new();
    TYPES.get_or_init(Default::default)
}

fn matches() -> &'static std::sync::Mutex<std::collections::HashMap<ConnId, (i64, bool)>> {
    static MATCHES: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<ConnId, (i64, bool)>>,
    > = std::sync::OnceLock::new();
    MATCHES.get_or_init(Default::default)
}

/// The match a player was last paired into, by `pid`: the World's room id
/// for the match, the same for every player of a quick match or of both
/// co-op groups (`coop_pair` opens one room for all of them). For services
/// outside the World that must group a match's players, the game relay first
/// (`CMD_GET_GAMERELAY` carries only `pid`). `None` until the pairing has
/// been rendered to that player's connection, and again once it disconnects.
pub fn match_of_player(pid: i64) -> Option<i64> {
    let conns: Vec<ConnId> = players()
        .lock()
        .ok()?
        .iter()
        .filter(|(_, p)| **p == pid)
        .map(|(c, _)| *c)
        .collect();
    let matches = matches().lock().ok()?;
    conns.iter().find_map(|c| matches.get(c).map(|(id, _)| *id))
}

/// The other player of `pid`'s last quick match, if both are still connected
/// and paired. Used to rate a result against the opponent's rating.
pub fn opponent_of(pid: i64) -> Option<i64> {
    let players = players().lock().ok()?;
    let matches = matches().lock().ok()?;
    let id = players
        .iter()
        .filter(|(_, p)| **p == pid)
        .find_map(|(c, _)| matches.get(c).map(|(id, _)| *id))?;
    players
        .iter()
        .filter(|(c, p)| **p != pid && matches.get(c).is_some_and(|(m, _)| *m == id))
        .map(|(_, p)| *p)
        .next()
}

/// Record a paired connection's match for `CMD_GET_MATCHID`, for a pairing
/// another handler renders (co-op's; see `crate::pes2021_coop`).
pub(crate) fn note_match(conn: ConnId, match_id: i64, upload: bool) {
    if let Ok(mut matches) = matches().lock() {
        matches.insert(conn, (match_id, upload));
    }
}

impl Pes2021World {
    /// The World mode word of a search. PES 2017's cup menu sends
    /// `matching_type="COMPE"` for "To Next Match" (OBSERVED, two clients,
    /// 2026-10-27; READ: PES 2015 to PES 2019 carry `COMPE` in the same
    /// match-mode name table as `OC_QUICK`, at `0x14268a0d4` in PES 2019; OBSERVED
    /// for PES 2014 on two clients, 2026-10-28, where leaving it a plain quick
    /// match put the played match in no cup), which
    /// is a qualifying search: the World narrows it to the searcher's own
    /// competition and counts the result in its table, as for
    /// PES 2013's `type="COMPE"`. Every other name keeps its stable hash.
    fn search_mode_of(&self, request: &KvMessage) -> u32 {
        match request.text("matching_type") {
            Some("COMPE")
                if matches!(
                    self.wire,
                    Title::Pes2014
                        | Title::Pes2015
                        | Title::Pes2016
                        | Title::Pes2017
                        | Title::Pes2018
                        | Title::Pes2019
                ) =>
            {
                pes_world::competition::QUALIFYING_SEARCH
            }
            Some(name) => search_mode(name),
            None => 0,
        }
    }

    /// [`pes_world::model::GUEST_SEARCH`] for a search made with a local guest
    /// beside the player, which keeps a 2 vs 2 search from pairing with a 1 vs
    /// 1 one. READ: the `CMD_START_MATCHING` of PES 2014, 2015 and 2016 sends
    /// `has_guestplayer` (and 2015 and 2016 a `guest_info` record), and their
    /// pairing push lists it per member
    /// (`corpus/pes201{4,5,6}/reference/command-schema.txt`); the client's
    /// match kind enumerations hold `QUICK_RANK2VS2` (PES 2014,
    /// `0x1d4d98c`) and `QUICK_2VS2_RANK` (PES 2015 and 2016). The other
    /// titles of this chain are left as they were.
    fn guest_bit(&self, request: &KvMessage) -> u32 {
        let asked = request.text("has_guestplayer") == Some("YES")
            || request.num("has_guestplayer") == Some(1);
        if asked && matches!(self.wire, Title::Pes2014 | Title::Pes2015 | Title::Pes2016) {
            pes_world::model::GUEST_SEARCH
        } else {
            0
        }
    }
}

impl Pes2021World {
    pub fn new(title: Title, accounts: AccountStore) -> Self {
        Self {
            title,
            wire: title,
            accounts,
            ..Self::default()
        }
    }

    /// The title on the wire, for a title served by another's handlers.
    pub fn for_wire(mut self, wire: Title) -> Self {
        self.wire = wire;
        self
    }

    /// Share a deployment's matchmaking queue, so a departing connection's
    /// ticket is released rather than left waiting for an opponent forever.
    /// See [`Self::forget`].
    pub fn with_queue(mut self, queue: crate::matchmaking::MatchQueue) -> Self {
        self.queue = queue;
        self
    }

    /// Keep a connection out of the queue while the event it is playing has
    /// matchmaking closed. The refusal the client sees is the competitions
    /// handler's answer to the same request; this is the half that stops the
    /// World from seating the search anyway, since a side effect runs whatever
    /// the answer was.
    pub fn with_search_gate(mut self, gate: crate::pes2021_events::Pes2021Competitions) -> Self {
        self.search_gate = Some(gate);
        self
    }

    /// Authenticate a `CMD_LOGIN` with the World only under the platform id
    /// the account handler admitted on this connection, which it has decided
    /// by the time this runs: a request is answered before its side effect
    /// is taken. A login it refused, or one naming no platform id, reaches
    /// the World as nothing, so the connection stays unauthenticated.
    ///
    /// Without it this handler trusts the id the request names, which is what
    /// a bare handler in a test with no account handler in front still gets;
    /// [`crate::pes2021::profile`] always wires it.
    pub fn with_identity(mut self, identity: crate::account::ConnectionIdentity) -> Self {
        self.identity = Some(identity);
        self
    }

    /// Answer `CMD_GET_GAMERESULTS` with the matches the World recorded.
    ///
    /// Both titles: the reply's shape is read from each one's own decoder,
    /// [`crate::match_records::game_results_2017`] and
    /// [`crate::match_records::game_results_2021`], and [`Self::render_world`]
    /// picks the one for `self.title`.
    pub fn with_match_records(mut self) -> Self {
        self.match_records = true;
        self
    }

    /// Introduce each paired player with his myClub results
    /// (`game_result_wdl`, [`crate::pes2021_myclub_economy::form_of`]), read
    /// from the store the economy keeps its wallets in.
    pub fn with_form(mut self, store: crate::player_settings::PlayerSettings) -> Self {
        self.form = Some(store);
        self
    }

    /// Introduce the players of a Master League quick match (`matching_type`
    /// `ML_*`) with their Master League teams, read from the store the Master
    /// League keeps its clubs in. PES 2014 only.
    pub fn with_ml_teams(mut self, store: crate::player_settings::PlayerSettings) -> Self {
        self.ml_teams = Some(store);
        self
    }

    /// Whether `pid`'s last search was for a Master League match.
    fn searched_ml(pid: i64) -> bool {
        search_types()
            .lock()
            .ok()
            .and_then(|t| t.get(&pid).map(|t| t.starts_with("ML_")))
            .unwrap_or(false)
    }

    /// Put each member's Master League team into a pairing push, when the pair
    /// searched for a Master League match.
    fn decorate_ml(&self, message: &mut KvMessage) {
        let (Some(store), Title::Pes2014) = (&self.ml_teams, self.wire) else {
            return;
        };
        let pids: Vec<i64> = message
            .list("member")
            .unwrap_or_default()
            .iter()
            .filter_map(|m| m.num("pid"))
            .collect();
        if pids.is_empty() || !pids.iter().all(|p| Self::searched_ml(*p)) {
            return;
        }
        crate::pairing::with_ml_teams(message, |pid| crate::pes2014_ml::pairing_team(store, pid));
    }
}

impl ContextHandler for Pes2021World {
    /// PES 2014 reports its connection check to the opponent with
    /// `CMD_SEND_MATCHING_CHECK_RES` and then waits ("Checking Connection
    /// Status.", OBSERVED 2026-10-23); the `FINISH` push, which sets the
    /// handler's finished flag (READ, 0xa838d0) and lists the members again,
    /// is what releases it. INFERRED: Konami's server sends it once both
    /// clients have passed; this one sends it to each client as that client's
    /// own check arrives. PES 2015 sends the same check after `FOUND`
    /// (OBSERVED 2026-10-24, `is_passed` YES and `vs_pid`), INFERRED to wait
    /// the same way.
    fn follow_up(&self, request: &KvMessage, _reply: &KvMessage) -> Vec<KvMessage> {
        if !matches!(self.wire, Title::Pes2014 | Title::Pes2015)
            || request.command() != Some("CMD_SEND_MATCHING_CHECK_RES")
            || request.text("is_passed") != Some("YES")
        {
            return Vec::new();
        }
        let Some(pid) = request.num("pid") else {
            return Vec::new();
        };
        let Some((home, away)) = paired_members()
            .lock()
            .ok()
            .and_then(|p| p.get(&pid).cloned())
        else {
            return Vec::new();
        };
        let mut finish = watch_matching(&home, &away);
        crate::pairing::with_text_names(&mut finish);
        self.decorate_ml(&mut finish);
        finish.set_text("matching_state", "FINISH");
        vec![finish]
    }

    fn context(&self) -> Context {
        Context::Menu
    }

    fn serves(&self, _context: Context) -> bool {
        false
    }

    fn commands(&self) -> &'static [&'static str] {
        &[]
    }

    /// What makes a PES 2021 connection a World connection at all: without it
    /// the whole chain counts as stateless, the server runs the connection
    /// without the runtime, and nothing here is ever asked.
    fn routes_to_world(&self) -> bool {
        true
    }

    /// `CMD_GET_MATCHID` for a paired connection: the same `match_id` for both
    /// players and `upload="YES"` for exactly one, the owner, who then sends
    /// the game's sequence data (read from the client's session task). A
    /// lobby room's members share one id
    /// ([`crate::pes2021_rooms::room_match_id`]). Any other request, or a
    /// connection in neither, is left to the handlers behind this one.
    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        // PES 2015 keeps PES 2014's connection check, which PES
        // 2017's handlers (theirs, `Title::chain_title`) do not know; refused,
        // both clients showed "An unexpected problem has occurred while
        // communicating with the PES2015 server." (OBSERVED 2026-10-24). PES
        // 2014's own schema handler acknowledges it with `result` alone (READ).
        //
        // `CMD_SEND_NETWORK_QUALITY` is PES 2015's alone of this chain's
        // titles (READ, `corpus/pes2015/reference/command-names.txt`): a
        // report of the match's network quality after the result, which a
        // refusal turns into the same dialog on both clients (OBSERVED
        // 2026-10-24, after Next on a room match's Results menu). Nothing is
        // kept from it, so the acknowledgement is the whole answer (CHOSEN).
        if matches!(
            request.command()?,
            "CMD_SEND_MATCHING_CHECK_RES" | "CMD_SEND_NETWORK_QUALITY"
        ) && self.wire == Title::Pes2015
        {
            return Some(crate::envelope::reply_to(
                request,
                crate::envelope::ResultCode::NoErr,
            ));
        }
        if request.command()? != "CMD_GET_MATCHID" {
            return None;
        }
        let conn = (*self.conn.lock().ok()?)?;
        let paired = matches().lock().ok()?.get(&conn).copied();
        let mut reply = crate::envelope::reply_to(request, crate::envelope::ResultCode::NoErr);
        match paired {
            Some((match_id, upload)) => {
                reply.set_text("match_id", &match_id.to_string());
                reply.set_text("upload", if upload { "YES" } else { "NO" });
            }
            // A lobby room's match: one id for its members, from the same
            // counter. `upload` is left out, as the menu leaves it for a
            // room match; which member should upload is not read.
            None => {
                let match_id =
                    crate::pes2021_rooms::room_match_id(conn, || self.queue.allocate_match_id())?;
                reply.set_text("match_id", &match_id.to_string());
            }
        }
        Some(reply)
    }

    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if let Ok(mut known) = self.conn.lock() {
            known.get_or_insert(conn);
        }
        match request.command()? {
            // The connection's own id, from its `username`; see
            // [`crate::account::ConnectionIdentity`]. The player is the one
            // stored under it, and its id is the low 32 bits of the Steam id,
            // which is the `pid` the client then names itself by (observed:
            // 76561198101724527 and 141458799).
            "CMD_LOGIN" => {
                let named = crate::account::login_platform_id(request);
                // Which id a login is filed under, and from what: a value in
                // the Steam id range, or the hash fallback that a client
                // naming no Steam id gets (see `login_platform_id`).
                tracing::debug!(
                    username = request.text("username").unwrap_or(""),
                    platform = request.text("platform").unwrap_or(""),
                    ?named,
                    "login names its platform id"
                );
                let platform = match &self.identity {
                    Some(admitted) => {
                        let own_title = admitted.title();
                        let admitted = admitted.get();
                        // PES 2014's account may be filed under the Konami
                        // ID its HTTP post named, which this request alone
                        // cannot show; the account service decided it.
                        let tied = own_title == Title::Pes2014 && admitted.is_some();
                        if !tied && (named.is_none() || named != admitted) {
                            tracing::debug!(?named, "login not admitted; the World is not told");
                            return None;
                        }
                        admitted?
                    }
                    None => named?,
                };
                let (user, profile_id, pid) = player_ids(self.wire, &platform)?;
                let stored = self.accounts.name_of(&platform);
                let name = Name::new(stored.unwrap_or_else(|| pid.to_string()));
                let account = Account {
                    id: user,
                    display_name: name.clone(),
                    external_id: Some(platform),
                    relay: RelayPolicy::Direct,
                };
                let profile = Profile::new(profile_id, account.id, name.clone());
                if let Ok(mut known) = names().lock() {
                    known.insert(pid, name.as_str().to_string());
                }
                if let Ok(mut player) = self.player.lock() {
                    *player = Some(pid);
                }
                let authenticated = Command::Authenticated {
                    conn,
                    account,
                    profiles: vec![profile],
                };
                // The build the client says it is, for pairing only identical
                // ones when the deployment asks (`World::set_version_comparison`).
                let patch_version = request.text("patch_version").unwrap_or_default();
                let dlc_version = request.text("dlc_version").unwrap_or_default();
                if patch_version.is_empty() && dlc_version.is_empty() {
                    return Some(authenticated);
                }
                tracing::info!(
                    patch_version,
                    dlc_version,
                    livedata_version = request.text("livedata_version").unwrap_or_default(),
                    "client build reported at login"
                );
                Some(Command::Batch(vec![
                    authenticated,
                    Command::ReportClientBuild {
                        conn,
                        patch_version: patch_version.to_string(),
                        dlc_version: dlc_version.to_string(),
                    },
                ]))
            }
            "CMD_SET_CURRENTPLAYER" => {
                let pid = (*self.player.lock().ok()?)?;
                if let Ok(mut players) = players().lock() {
                    players.insert(conn, pid);
                }
                Some(Command::SelectProfile {
                    conn,
                    profile: ProfileId(pid as i32),
                })
            }
            // The barrier before the peer connection: each player names its
            // opponents in `pid_list` and waits for a notice from each
            // (`CMD_WATCH_SYNC_NOTICE`), whose `data` it never compares. The
            // system notice has the same shape and its own watch.
            // PES 2017's lobby room also shares each member's team this way
            // (`ROOM_SHARE_INFO`: inferred, read from the client at 0x34a55ee),
            // and the room reads it into its record (0x34a5aac). PES 2021's
            // `CMD_SEND_NOTICE` is its co-op barrier, relayed by
            // `crate::pes2021_coop`. OBSERVED 2026-10-22 on PES 2019: its
            // co-op barrier sends the same command, and as a room notice the
            // World refused it (`NotInRoom`); a player in a co-op group
            // therefore leaves it to the co-op handler on every title.
            command @ ("CMD_SEND_SYNC_NOTICE" | "CMD_SEND_SYSTEM_NOTICE" | "CMD_SEND_NOTICE")
                if command != "CMD_SEND_NOTICE"
                    || (self.title.is_2017_dialect()
                        && !player_of(conn).is_some_and(crate::pes2021_coop::in_coop)) =>
            {
                let to = match request.get("pid_list") {
                    Some(pes_proto::kv::KvValue::Array(pids)) => pids
                        .iter()
                        .filter_map(|p| p.as_i64())
                        .map(|p| ProfileId(p as i32))
                        .collect(),
                    _ => Vec::new(),
                };
                let data = request.text("data").unwrap_or("").to_string();
                let channel = match command {
                    "CMD_SEND_SYSTEM_NOTICE" => NoticeChannel::System,
                    "CMD_SEND_NOTICE" => NoticeChannel::Room,
                    _ => NoticeChannel::Sync,
                };
                Some(Command::SendNotice {
                    conn,
                    to,
                    data,
                    channel,
                })
            }
            // Each player's own verdict on whether it reached the other. Only
            // the server sees both, so it decides for the pair.
            // The relayed address the sender's TURN allocation gave it, a base64
            // blob of at most 20 bytes (READ from the client, `0x141218720`).
            // The peer's watch has no field for who sent it, so the World
            // hands it to the sender's whole room.
            "CMD_SEND_TURN_ADDRESS_DATA" => Some(Command::SendTurnAddress {
                conn,
                address: request.text("address")?.to_string(),
                size: request.num("address_data_size").unwrap_or(0),
            }),
            "CMD_SET_GAMERELAY_CHECK_RES" => {
                crate::client_error::note_request(conn.0, request);
                Some(Command::ReportMatchCheck {
                    conn,
                    ok: request.text("error_code") == Some("NOERR"),
                })
            }
            "CMD_SEND_IPANDPORT_NTL" => Some(Command::ReportAddresses {
                conn,
                addresses: crate::bridge::ntl_report(request)?,
            }),
            "CMD_START_MATCHING"
                if self
                    .search_gate
                    .as_ref()
                    .is_some_and(|g| g.search_refusal(request).is_some()) =>
            {
                None
            }
            "CMD_START_MATCHING" => {
                // Logged because which menu entry sends which type decides
                // whether the match is stored as ranked.
                tracing::info!(
                    wire = ?self.wire,
                    matching_type = request.text("matching_type").unwrap_or(""),
                    "matching started",
                );
                if let (Some(pid), Some(kind), Ok(mut types)) = (
                    request.num("pid"),
                    request.text("matching_type"),
                    search_types().lock(),
                ) {
                    types.insert(pid, kind.to_string());
                }
                Some(Command::QuickMatch {
                    conn,
                    criteria: QuickMatchCriteria {
                        mode: self.search_mode_of(request) | self.guest_bit(request),
                        // Both titles' Quick Match is "an online match that won't
                        // affect your overall records" (observed: PES 2017's home
                        // screen, PES 2021's language archive `dt20_use_x64`).
                        unranked: request.text("matching_type") == Some("OC_QUICK"),
                        ..CRITERIA
                    },
                })
            }
            // Asked when the result push has not come 30 s after full time.
            "CMD_REQ_GAMEADDPOINT" => Some(Command::ResendMatchResult { conn }),
            // The option screen's filters. The menu handler keeps them for the
            // reply; this makes them outlive the process, and a new one reads
            // them back into the queue (`MatchQueue::restore_quickmatch_options`).
            "CMD_SET_QUICKMATCHOPTION" => Some(Command::SaveProfileData {
                conn,
                key: crate::matchmaking::PES2021_QUICKMATCH_KEY.into(),
                fields: crate::matchmaking::QuickMatchOption::from_request(
                    request,
                    &crate::matchmaking::PES2021_QUICKMATCH_FIELDS,
                )
                .to_fields(),
            }),
            // The client's own account of the pairing, sent after the relay
            // verdict, and where a player stops holding a reservation and
            // takes its seat, which is what lets the World follow the match.
            // Seated whatever its `error_code` says: the client goes on to the
            // match on a NOERR verdict alone (inferred, read from the client:
            // state 0x10 reads only the verdict; observed, a run that went on
            // with `MXNV_0013`), and one that retries instead leaves the room
            // next (observed), which lets the seat go.
            "CMD_SEND_MATCHING_RESULT" => Some(Command::AcceptQuickMatch { conn }),
            // PES 2015 never sends `CMD_SEND_MATCHING_RESULT`: its pairing
            // ends with the connection check (OBSERVED 2026-10-24, two retail
            // clients). Unseated, its reports at full time found no room and
            // the World refused them silently, so a Quick Match closed out
            // with no `CMD_WATCH_GAMEADDPOINT` and both clients abandoned it
            // (INFERRED from the refusal path; the room match, whose members
            // are seated by joining, got the push). The check is where this
            // client has accepted the pairing, so it takes the seat there.
            // PES 2014 ends its pairing the same way and sends no
            // `CMD_SEND_MATCHING_RESULT` (OBSERVED 2026-10-23), so its Ranking
            // Match reports went uncounted for the same reason (INFERRED).
            "CMD_SEND_MATCHING_CHECK_RES"
                if matches!(self.wire, Title::Pes2014 | Title::Pes2015) =>
            {
                Some(Command::AcceptQuickMatch { conn })
            }
            // The same reports PES 2013 sends, with the same fields (the
            // binary's field table), so the World keeps the same score.
            command if crate::pes2013_match::reports(command) => {
                crate::client_error::note_request(conn.0, request);
                Some(Command::ReportMatch {
                    conn,
                    report: crate::pes2013_match::report(request)?,
                    at: crate::pes2013_match::now(),
                })
            }
            // Each player's own account of the match, sent after it (observed:
            // both clients, after `END`). Of what it carries only the team ids
            // are something a read lists; the score is the one the World kept
            // from the reports above, and the rest is network measurement.
            // Kept for the match already recorded: see `MatchReport::Teams`.
            "CMD_SEND_GAME_RESULT" => Some(Command::ReportMatch {
                conn,
                report: crate::pes2013_match::teams(request)?,
                at: crate::pes2013_match::now(),
            }),
            // Leaving the room a pairing made is how a failed attempt ends, and
            // the client searches again straight after (observed). A player
            // who only holds a reservation gives it up; one who sat down leaves
            // the seat, or its next search would be refused.
            "CMD_LEAVE_ROOM" => Some(Command::LeaveRoom { conn }),
            "CMD_CANCEL_MATCHING" | "CMD_LEAVE_QUICKMATCH" | "CMD_CANCEL_STARTQUICKMATCH" => {
                Some(Command::CancelQuickMatch { conn })
            }
            _ => None,
        }
    }

    /// `CMD_GET_GAMERESULTS`, for results the World has. The request names a
    /// player in `pid`, or nobody, meaning the requester.
    fn world_command(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if self.match_records && request.command()? == GET_GAME_SCORE {
            return Some(Command::GetRoomScore { conn });
        }
        // READ (0x164dcb0): the request's `rating_type` is plain text. The
        // Ranking Match results flow sends `NONE` (OBSERVED, 2026-10-24); the
        // Master League's own types (`ML_MATCH`, `ML_DIVISION_n`, strings at
        // 0x1d507..) stay with the Master League handler.
        if self.match_records
            && self.title == Title::Pes2014
            && request.command()? == GET_BEGINNERRATING
            && matches!(request.text("rating_type"), None | Some("") | Some("NONE"))
        {
            let pid = request.num("pid").unwrap_or(0);
            return Some(Command::GetPlayerRecord {
                conn,
                profile: ProfileId(pid as i32),
                view: pes_world::records::RecordView::BeginnerRating,
            });
        }
        if !self.match_records || request.command()? != GET_GAMERESULTS {
            return None;
        }
        if !crate::match_records::lists_quick_matches(request) {
            return None;
        }
        let pid = request.num("pid").unwrap_or(0);
        Some(Command::GetPlayerRecord {
            conn,
            profile: ProfileId(pid as i32),
            view: pes_world::records::RecordView::MatchResults,
        })
    }

    /// The recipient's own `CMD_GET_GAMERESULTS`, for its results. See
    /// `pes_runtime::parked`.
    fn correlation(
        &self,
        parked: &pes_runtime::parked::Parked,
        message: &Message,
    ) -> pes_runtime::parked::Correlation {
        match message {
            Message::RoomScore(_) => parked
                .get(GET_GAME_SCORE)
                .unwrap_or(pes_runtime::parked::UNCORRELATED),
            Message::PlayerRecord(r) if r.view == pes_world::records::RecordView::MatchResults => {
                parked
                    .get(GET_GAMERESULTS)
                    .unwrap_or(pes_runtime::parked::UNCORRELATED)
            }
            Message::PlayerRecord(r)
                if r.view == pes_world::records::RecordView::BeginnerRating =>
            {
                parked
                    .get(GET_BEGINNERRATING)
                    .unwrap_or(pes_runtime::parked::UNCORRELATED)
            }
            _ => pes_runtime::parked::UNCORRELATED,
        }
    }

    fn render_world(&self, message: &Message) -> Vec<KvMessage> {
        match message {
            Message::RoomScore(score) if self.match_records => {
                vec![crate::match_records::game_score_2021(score.as_deref())]
            }
            Message::PlayerRecord(r)
                if self.match_records && r.view == pes_world::records::RecordView::MatchResults =>
            {
                // READ: PES 2014's decoder reads the 2010-2013 list (`rating`
                // beside each player's `name` and `side`, `match_category`),
                // so the PES 2013 writer answers it.
                let reply = if self.title == Title::Pes2014 {
                    crate::match_records::game_results_2013(r)
                } else if self.title == Title::Pes2019 {
                    crate::match_records::game_results_2019(r)
                } else if self.title.is_2017_dialect() {
                    crate::match_records::game_results_2017(r)
                } else {
                    crate::match_records::game_results_2021(r)
                };
                vec![reply]
            }
            Message::PlayerRecord(r)
                if self.match_records
                    && r.view == pes_world::records::RecordView::BeginnerRating =>
            {
                vec![crate::match_records::beginner_rating_2014(r)]
            }
            Message::NoticeReceived { data, channel, .. } => {
                let mut m = crate::watches::push(match channel {
                    NoticeChannel::Sync => "CMD_WATCH_SYNC_NOTICE",
                    NoticeChannel::System => "CMD_WATCH_SYSTEM_NOTICE",
                    NoticeChannel::Room | NoticeChannel::Decided => "CMD_WATCH_NOTICE",
                });
                m.set_text("data", data);
                vec![m]
            }
            // `NOERR` takes both clients on to the match; any other value but
            // `ER_SERVER_GONE` makes them retry (read from the client's
            // handler, `0x14109fe50`).
            // The search was answered NOERR before the World saw it, so a
            // refusal ends it on the watch it is waiting on.
            Message::Rejected {
                operation: pes_world::command::Operation::QuickMatch,
                ..
            } => {
                vec![crate::pairing::watch_matching_failed()]
            }
            // PES 2014 has the same guard (READ, 0xa3bcf0: the cancel task is
            // created only when the matching object's status, +0x10, is 1);
            // that `SEARCHING` sets it is INFERRED from PES 2018, which shares
            // the generator, and settled by whether a retail Cancel > Yes sends
            // `CMD_CANCEL_MATCHING` once this push is sent.
            // PES 2017 is READ: its watch handler maps `SEARCHING` to status
            // 1 (0x354c8cc) and its only `CmdCancelMatching` is created in
            // the give-up state when that status is 1 (0x355a741).
            // PES 2018's cancel request acts only on a status of 1, which its
            // `CMD_WATCH_MATCHING` handler sets for `SEARCHING`
            // (`crate::pairing::watch_matching_searching`). The other
            // generations are left as observed: PES 2019 sends its cancel
            // without this push.
            // PES 2015 and PES 2016: OBSERVED 2026-10-24 on a retail PES 2015
            // client, which sent `CMD_CANCEL_MATCHING` and then stayed on
            // "Searching for an Opponent." with no `CANCEL` on the watch; two
            // PES 2016 clients returned to Matchmaking Settings with both.
            Message::QuickMatchSearching
                if matches!(
                    self.wire,
                    Title::Pes2017
                        | Title::Pes2018
                        | Title::Pes2014
                        | Title::Pes2015
                        | Title::Pes2016
                ) =>
            {
                vec![crate::pairing::watch_matching_searching()]
            }
            // PES 2018, 2019 and 2021 wait for a `CANCEL` state on the matching
            // watch after they sent the cancel; the cancel's own reply does
            // not release them (READ in PES 2019 and PES 2021,
            // docs/pes2021-matching-sequence.md section 5; OBSERVED on retail
            // PES 2019 and 2021 clients, which stayed on "Searching for an
            // opponent" without it; PES 2018 returned to Matchmaking Settings
            // on it, OBSERVED 2026-10-23). PES 2017 is READ the same way: its
            // matching watch maps `CANCEL` to status 6 and raises the changed
            // flag (0x354caa5), the search wait (0x3558f62) leaves on that
            // flag, and the give-up state (0x355a695) sends nothing for
            // status 6 and ends the task. Not yet seen on a PES 2017 client.
            Message::QuickMatchCancelled
                if matches!(
                    self.wire,
                    Title::Pes2014
                        | Title::Pes2017
                        | Title::Pes2015
                        | Title::Pes2016
                        | Title::Pes2018
                        | Title::Pes2019
                        | Title::Pes2020
                        | Title::Pes2021
                ) =>
            {
                vec![crate::pairing::watch_matching_cancelled()]
            }
            // READ: `CMD_WATCH_GIVEUP` is in PES 2014's schema (a push with no
            // fields) and the other titles of this chain have no such command;
            // PES 2013 tells the opponent the same way
            // (`docs/pes2013-in-match.md`).
            Message::OpponentGaveUp if self.title == Title::Pes2014 => {
                vec![crate::watches::push("CMD_WATCH_GIVEUP")]
            }
            Message::Competition(update) if self.title == Title::Pes2014 => {
                crate::pes2014_pushes::competition(update)
            }
            Message::TurnAddressReceived { address, size } => {
                let mut m = crate::watches::push("CMD_WATCH_TURN_ADDRESS_DATA");
                m.set_text("address", address);
                m.set_num("address_data_size", *size);
                vec![m]
            }
            Message::MatchCheckVerdict { ok } => {
                let mut m = crate::watches::push("CMD_WATCH_GAMERELAY_CHECK_RES");
                m.set_text(
                    "error_code",
                    if *ok { "NOERR" } else { "ER_MATCHING_RETRY" },
                );
                vec![m]
            }
            Message::MatchResult {
                winner,
                reason,
                home,
                away,
                lines,
                ..
            } => {
                let member = |p: &Option<ProfileId>| {
                    p.map(|p| MatchMember {
                        pid: i64::from(p.0 as u32),
                        name: name_of_pid(i64::from(p.0 as u32)),
                        nat_type: 0,
                        addresses: None,
                    })
                };
                // READ: PES 2014's result push is PES 2013's (its parser reads
                // `player_list` with `addpoint`, `point`, `skill_level`,
                // `nickname_id`; the 2017 form's `pes_pname` and
                // `rating_type` are not among its fields).
                if self.title == Title::Pes2014 {
                    // The notice of how it ended goes ahead of the points, as
                    // PES 2013's follow-ups do (`crate::pes2014_pushes`).
                    let mut out: Vec<KvMessage> = crate::pes2014_pushes::end_notice(*reason)
                        .into_iter()
                        .collect();
                    let mut points = crate::pes2013_match::game_add_point_with_sides(
                        *winner, *reason, lines, *home, *away,
                    );
                    crate::pes2014_pushes::complete_game_add_point(
                        &mut points,
                        home.map(|p| i64::from(p.0 as u32)),
                        name_of_pid,
                    );
                    out.push(points);
                    return out;
                }
                let others: Vec<(MatchMember, pes_world::model::Side)> = lines
                    .iter()
                    .filter(|l| Some(l.profile) != *home && Some(l.profile) != *away)
                    .filter_map(|l| Some((member(&Some(l.profile))?, l.side)))
                    .collect();
                let (home, away) = (member(home), member(away));
                vec![crate::pairing::watch_gameaddpoint(
                    home.as_ref(),
                    away.as_ref(),
                    *winner,
                    *reason,
                    lines,
                    &others,
                )]
            }
            Message::QuickMatchPaired { members, .. } if members.len() >= 2 => {
                let member = |m: &pes_world::command::QuickMatchMember| MatchMember {
                    // Unsigned: the client reads a negative integer as 0, so a player whose
                    // account id is above 2^31 would be listed as pid 0 (OBSERVED, PES 2020).
                    pid: i64::from(m.profile.id.0 as u32),
                    name: m.profile.name.as_str().to_string(),
                    nat_type: m.addresses.ntl.as_ref().map_or(0, |n| n.nat_type),
                    addresses: m.addresses.ntl.clone(),
                };
                let (mut first, mut second) = (member(&members[0]), member(&members[1]));
                // PES 2014 asks each client for its connection check against the
                // other's pid and answers both the same way, so the pair has to
                // be ordered by something both sides can recompute: the lower
                // pid hosts. PES 2015 and PES 2016 send the same check
                // (OBSERVED on PES 2015, 2026-10-24).
                if matches!(self.wire, Title::Pes2014 | Title::Pes2015) {
                    if first.pid > second.pid {
                        std::mem::swap(&mut first, &mut second);
                    }
                    if let Ok(mut paired) = paired_members().lock() {
                        paired.insert(first.pid, (first.clone(), second.clone()));
                        paired.insert(second.pid, (first.clone(), second.clone()));
                    }
                }
                let mut m = watch_matching(&first, &second);
                if members.iter().all(|member| member.guests) {
                    crate::pairing::with_guests(&mut m);
                }
                // PES 2017 and PES 2018 read each member's `pname` as text;
                // PES 2019 reads it as PES 2021's name record (READ: its
                // schema reads `pname` then `name`, `xuid_one`, ...), and
                // both PES 2019 clients exited on the text form the moment
                // they were paired (OBSERVED, 2026-10-21).
                if matches!(self.title, Title::Pes2014 | Title::Pes2017 | Title::Pes2018) {
                    crate::pairing::with_text_names(&mut m);
                }
                // READ (PES 2014, 0xa838d0, the handler of this push): its
                // `matching_state` compare gives SEARCHING status 1 and FOUND
                // status 2 and loads `member[]` for both; FINISH only sets a
                // flag. The quick-match task (0xa9b480) leaves its wait only
                // on status 2, so FOUND is the push that pairs this client
                // (FINISH, as PES 2021 needs, left both clients searching,
                // OBSERVED 2026-10-23). PES 2015 showed the same with FINISH:
                // the first member's name and a loading opponent, searching
                // on (OBSERVED 2026-10-24). PES 2016 is not: its image has PES
                // 2017's `CMD_SEND_MATCHING_RESULT` and no connection check
                // (READ, `corpus/pes2016/reference/command-names.txt`), and
                // with FOUND both its clients stayed searching (OBSERVED
                // 2026-10-24), so it takes PES 2017's FINISH.
                if matches!(self.wire, Title::Pes2014 | Title::Pes2015) {
                    m.set_text("matching_state", "FOUND");
                }
                self.decorate_ml(&mut m);
                if let Some(store) = &self.form {
                    crate::pairing::with_form(&mut m, |pid| {
                        crate::pes2021_myclub_economy::form_of(store, pid)
                    });
                }
                vec![m]
            }
            _ => Vec::new(),
        }
    }

    fn render_world_for(&self, conn: ConnId, message: &Message) -> Vec<KvMessage> {
        if let Message::QuickMatchPaired { room, members } = message {
            let me = players().lock().ok().and_then(|p| p.get(&conn).copied());
            if let Some(pid) = me {
                crate::pes2021_coop::leave_coop(pid);
            }
            let owner = members.first().map(|m| wire_pid(m.profile.id.0));
            if let Ok(mut matches) = matches().lock() {
                matches.insert(conn, (i64::from(room.0), me.is_some() && me == owner));
            }
        }
        self.render_world(message)
    }

    fn renders_per_connection(&self) -> bool {
        true
    }

    /// Release [`players`] and [`matches`]' entries for a departing
    /// connection, and its matchmaking ticket if it was still searching.
    ///
    /// A ticket left behind here is not merely idle: nothing else ever
    /// revisits a pid once its connection is gone, so it would sit in
    /// [`crate::matchmaking::MatchQueue`] offering a match to a player who can
    /// never accept one, for the life of the process.
    fn forget(&self, conn: ConnId) {
        let (pid, still_played) = match players().lock() {
            Ok(mut p) => {
                let pid = p.remove(&conn);
                // A player who reconnected before this teardown arrived has a
                // newer connection on the same `pid`; its ticket and co-op
                // state are that connection's now.
                let still = pid.is_some_and(|pid| p.values().any(|v| *v == pid));
                (pid, still)
            }
            Err(_) => (None, false),
        };
        if let Ok(mut matches) = matches().lock() {
            matches.remove(&conn);
        }
        if let Some(pid) = pid.filter(|_| !still_played) {
            crate::pes2021_coop::leave_coop(pid);
            self.queue.leave(pid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::envelope;

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, command)
            .set_num(envelope::RQID, 1);
        m
    }

    fn world() -> Pes2021World {
        let accounts = AccountStore::default();
        accounts.remember_steam_id("141458799");
        accounts.create("someone");
        Pes2021World::new(Title::Pes2021, accounts)
    }

    #[test]
    fn a_login_that_reports_its_build_tells_the_world_which() {
        let w = world();
        let mut login = request("CMD_LOGIN");
        login.set_text("username", &format!("{:x}", 141458799_u64));
        login.set_text("patch_version", "1.05.02");
        login.set_text("dlc_version", "4.01");
        match w.world_side_effect(ConnId(1), &login) {
            Some(Command::Batch(commands)) => {
                assert!(matches!(commands[0], Command::Authenticated { .. }));
                assert_eq!(
                    commands[1],
                    Command::ReportClientBuild {
                        conn: ConnId(1),
                        patch_version: "1.05.02".into(),
                        dlc_version: "4.01".into(),
                    }
                );
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn login_and_player_selection_reach_the_world() {
        let w = world();
        let mut login = request("CMD_LOGIN");
        login.set_text("username", &format!("{:x}", 141458799_u64));
        match w.world_side_effect(ConnId(1), &login) {
            Some(Command::Authenticated {
                account, profiles, ..
            }) => {
                assert_eq!(account.display_name.as_str(), "someone");
                assert_eq!(profiles[0].id, ProfileId(141458799));
            }
            other => panic!("{other:?}"),
        }
        let mut select = request("CMD_SET_CURRENTPLAYER");
        select.set_num("player_id", 1);
        assert_eq!(
            w.world_side_effect(ConnId(1), &select),
            Some(Command::SelectProfile {
                conn: ConnId(1),
                profile: ProfileId(141458799)
            }),
        );
    }

    #[test]
    fn a_cup_search_is_a_qualifying_search_on_pes2017_to_2019_only() {
        let mut compe = request("CMD_START_MATCHING");
        compe.set_text("matching_type", "COMPE");
        let mode_of = |w: &Pes2021World| match w.world_side_effect(ConnId(1), &compe) {
            Some(Command::QuickMatch { criteria, .. }) => criteria.mode,
            other => panic!("{other:?}"),
        };
        let accounts = AccountStore::default();
        for title in [Title::Pes2017, Title::Pes2018, Title::Pes2019] {
            let w = Pes2021World::new(title, accounts.clone());
            assert_eq!(mode_of(&w), pes_world::competition::QUALIFYING_SEARCH);
        }
        for wire in [Title::Pes2014, Title::Pes2015, Title::Pes2016] {
            let w = Pes2021World::new(Title::Pes2017, accounts.clone()).for_wire(wire);
            assert_eq!(mode_of(&w), pes_world::competition::QUALIFYING_SEARCH);
        }
        let twentyone = Pes2021World::new(Title::Pes2021, accounts);
        assert_ne!(
            mode_of(&twentyone),
            pes_world::competition::QUALIFYING_SEARCH
        );
    }

    #[test]
    fn a_search_and_its_cancellation_reach_the_world() {
        let w = world();
        assert!(matches!(
            w.world_side_effect(ConnId(1), &request("CMD_START_MATCHING")),
            Some(Command::QuickMatch { .. })
        ));
        assert!(matches!(
            w.world_side_effect(ConnId(1), &request("CMD_CANCEL_MATCHING")),
            Some(Command::CancelQuickMatch { .. })
        ));
    }

    #[test]
    fn each_notice_is_delivered_on_its_own_watch() {
        let w = world();
        let mut system = request("CMD_SEND_SYSTEM_NOTICE");
        system.set_text("data", "START:pid=1;time=2;");
        let Some(Command::SendNotice { channel, data, .. }) =
            w.world_side_effect(ConnId(1), &system)
        else {
            panic!("the system notice did not reach the World");
        };
        assert_eq!(channel, NoticeChannel::System);
        let out = w.render_world(&Message::NoticeReceived {
            from: ProfileId(2),
            data,
            channel,
        });
        assert_eq!(out[0].command(), Some("CMD_WATCH_SYSTEM_NOTICE"));
        assert_eq!(out[0].text("data"), Some("START:pid=1;time=2;"));

        let sync = Message::NoticeReceived {
            from: ProfileId(2),
            data: "2,".into(),
            channel: NoticeChannel::Sync,
        };
        assert_eq!(
            w.render_world(&sync)[0].command(),
            Some("CMD_WATCH_SYNC_NOTICE")
        );
    }

    #[test]
    fn a_relayed_address_is_sent_to_the_room_and_pushed_with_its_size() {
        let w = world();
        let mut send = request("CMD_SEND_TURN_ADDRESS_DATA");
        send.set_text("address", "AAEC");
        send.set_num("address_data_size", 3);
        let Some(Command::SendTurnAddress { address, size, .. }) =
            w.world_side_effect(ConnId(1), &send)
        else {
            panic!("the address did not reach the World");
        };
        assert_eq!((address.as_str(), size), ("AAEC", 3));
        let out = w.render_world(&Message::TurnAddressReceived { address, size });
        assert_eq!(out[0].command(), Some("CMD_WATCH_TURN_ADDRESS_DATA"));
        assert_eq!(
            (out[0].text("address"), out[0].num("address_data_size")),
            (Some("AAEC"), Some(3))
        );
        assert_eq!(out[0].num("rqid"), Some(crate::room::UNSOLICITED_RQID));
    }

    /// PES 2017's room notice reaches the room on `CMD_WATCH_NOTICE`; PES
    /// 2021's same command is its co-op barrier, left to the co-op handler.
    #[test]
    fn a_pes2017_room_notice_is_relayed_and_a_pes2021_one_is_left_to_co_op() {
        let mut notice = request("CMD_SEND_NOTICE");
        notice.set_text("data", "ROOM_SHARE_INFO");
        let pes2017 = Pes2021World::new(Title::Pes2017, AccountStore::default());
        let Some(Command::SendNotice { channel, data, .. }) =
            pes2017.world_side_effect(ConnId(1), &notice)
        else {
            panic!("the room notice did not reach the World");
        };
        assert_eq!(channel, NoticeChannel::Room);
        let out = pes2017.render_world(&Message::NoticeReceived {
            from: ProfileId(2),
            data,
            channel,
        });
        assert_eq!(
            (out[0].command(), out[0].text("data")),
            (Some("CMD_WATCH_NOTICE"), Some("ROOM_SHARE_INFO"))
        );
        assert!(world().world_side_effect(ConnId(1), &notice).is_none());
    }

    #[test]
    fn a_pes_2015_search_and_cancel_are_pushed_though_its_handlers_are_pes_2017s() {
        let w = Pes2021World::new(Title::Pes2017, AccountStore::default()).for_wire(Title::Pes2015);
        let searching = w.render_world(&Message::QuickMatchSearching);
        assert_eq!(searching[0].text("matching_state"), Some("SEARCHING"));
        let cancelled = w.render_world(&Message::QuickMatchCancelled);
        assert_eq!(cancelled[0].text("matching_state"), Some("CANCEL"));
        let pes2017 = Pes2021World::new(Title::Pes2017, AccountStore::default());
        let searching = pes2017.render_world(&Message::QuickMatchSearching);
        assert_eq!(searching[0].text("matching_state"), Some("SEARCHING"));
    }

    #[test]
    fn a_pes_2016_pairing_is_pes_2017s_finish_and_a_pes_2015_one_is_found() {
        let found_for = |wire: Title| {
            let w = Pes2021World::new(Title::Pes2017, AccountStore::default()).for_wire(wire);
            let request = request("CMD_SEND_MATCHING_CHECK_RES");
            w.answer(&request).is_some()
        };
        assert!(found_for(Title::Pes2015));
        assert!(!found_for(Title::Pes2016));
    }

    #[test]
    fn pes_2015s_network_quality_report_is_acknowledged() {
        let w = Pes2021World::new(Title::Pes2017, AccountStore::default()).for_wire(Title::Pes2015);
        let reply = w
            .answer(&request("CMD_SEND_NETWORK_QUALITY"))
            .expect("answered");
        assert_eq!(reply.text("result"), Some("NOERR"));
        let pes2016 =
            Pes2021World::new(Title::Pes2017, AccountStore::default()).for_wire(Title::Pes2016);
        assert!(pes2016
            .answer(&request("CMD_SEND_NETWORK_QUALITY"))
            .is_none());
    }

    #[test]
    fn a_pes_2018_search_is_registered_on_the_matching_watch() {
        let w = Pes2021World::new(Title::Pes2018, AccountStore::default());
        let out = w.render_world(&Message::QuickMatchSearching);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].command(), Some(crate::pairing::WATCH_MATCHING));
        assert_eq!(out[0].text("matching_state"), Some("SEARCHING"));
        assert_eq!(out[0].text("result"), Some("NOERR"));
        let w = Pes2021World::new(Title::Pes2014, AccountStore::default());
        assert_eq!(w.render_world(&Message::QuickMatchSearching).len(), 1);
        let w = Pes2021World::new(Title::Pes2019, AccountStore::default());
        assert!(w.render_world(&Message::QuickMatchSearching).is_empty());
        let w = Pes2021World::new(Title::Pes2017, AccountStore::default());
        assert_eq!(w.render_world(&Message::QuickMatchSearching).len(), 1);
    }

    #[test]
    fn a_cancelled_search_is_ended_on_the_matching_watch() {
        for title in [
            Title::Pes2014,
            Title::Pes2017,
            Title::Pes2018,
            Title::Pes2019,
            Title::Pes2020,
            Title::Pes2021,
        ] {
            let w = Pes2021World::new(title, AccountStore::default());
            let out = w.render_world(&Message::QuickMatchCancelled);
            assert_eq!(out.len(), 1, "{title:?}");
            assert_eq!(out[0].command(), Some(crate::pairing::WATCH_MATCHING));
            assert_eq!(out[0].text("matching_state"), Some("CANCEL"));
            assert_eq!(out[0].text("result"), Some("NOERR"));
        }
    }

    /// Two searchers of the same `matching_type` are paired, for every
    /// `matching_type` the clients send and every title sharing this handler.
    #[test]
    fn two_searchers_of_any_matching_type_pair_in_every_title() {
        use pes_world::ids::LobbyId;
        use pes_world::{LobbyConfig, World};

        for title in [
            Title::Pes2017,
            Title::Pes2018,
            Title::Pes2019,
            Title::Pes2020,
            Title::Pes2021,
        ] {
            for matching_type in ["OC_QUICK", "OC_RANK", "OC_MYCLUB", "OC_DIVISION", "OC_COOP"] {
                let mut world = World::new([LobbyConfig {
                    id: LobbyId(1),
                    name: "Lobby 1".into(),
                    capacity: 100,
                    max_rooms: 40,
                    type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
                    title,
                }]);
                let mut paired = false;
                for i in 0..2i64 {
                    let pid = 910_000 + i;
                    let accounts = AccountStore::default();
                    accounts.remember_steam_id(&pid.to_string());
                    accounts.create(&format!("q{i}"));
                    let handler = Pes2021World::new(title, accounts);
                    let conn = ConnId(91_000_000 + i as u64);
                    world.apply(Command::Connected { conn, title });
                    let mut login = request("CMD_LOGIN");
                    login.set_text("username", &format!("{pid:x}"));
                    world.apply(handler.world_side_effect(conn, &login).expect("login"));
                    let mut select = request("CMD_SET_CURRENTPLAYER");
                    select.set_num("player_id", 1);
                    world.apply(handler.world_side_effect(conn, &select).expect("select"));
                    let mut start = request("CMD_START_MATCHING");
                    start.set_text("matching_type", matching_type);
                    let out = world.apply(handler.world_side_effect(conn, &start).expect("start"));
                    paired = out
                        .effects
                        .iter()
                        .any(|e| format!("{e:?}").contains("QuickMatchPaired"));
                }
                assert!(
                    paired,
                    "{title:?} {matching_type}: the second searcher was not paired"
                );
            }
        }
    }

    #[test]
    fn it_answers_nothing_itself() {
        assert!(world().answer(&request("CMD_START_MATCHING")).is_none());
        assert!(world().commands().is_empty());
    }

    #[test]
    fn a_pairing_lists_an_account_id_above_two_to_the_31_unsigned() {
        let member = |user: u32| pes_world::command::QuickMatchMember {
            profile: Profile::new(ProfileId(user as i32), UserId(user), Name::new("p")),
            addresses: Default::default(),
            guests: false,
        };
        let paired = Message::QuickMatchPaired {
            room: pes_world::ids::RoomId(1),
            members: vec![member(2_233_764_731), member(2_400_500_286)],
        };
        let out = world().render_world_for(ConnId(1), &paired);
        let members = out[0].list("member").expect("members");
        assert_eq!(members[0].num("pid"), Some(2_233_764_731));
        assert_eq!(members[1].num("pid"), Some(2_400_500_286));
    }

    #[test]
    fn the_pairing_is_rendered_as_watch_matching() {
        let member = |pid: i32| pes_world::command::QuickMatchMember {
            profile: Profile::new(
                ProfileId(pid),
                UserId(pid as u32),
                Name::new(format!("p{pid}")),
            ),
            addresses: Default::default(),
            guests: false,
        };
        let paired = Message::QuickMatchPaired {
            room: pes_world::ids::RoomId(1),
            members: vec![member(11), member(22)],
        };
        let out = world().render_world_for(ConnId(1), &paired);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].command(), Some(crate::pairing::WATCH_MATCHING));
        let members = out[0].list("member").expect("members");
        assert_eq!(members[0].num("pid"), Some(11));
        assert_eq!(members[0].text("is_owner"), Some("YES"));
        assert!(members[1].list("game_result_wdl").is_none());
    }

    /// `pname` is text for the titles that read text and a name record for
    /// PES 2019 to 2021 (READ from each schema; the text form made both PES
    /// 2019 clients exit when paired, OBSERVED).
    #[test]
    fn each_title_gets_the_pname_shape_it_reads() {
        let member = |pid: i32| pes_world::command::QuickMatchMember {
            profile: Profile::new(
                ProfileId(pid),
                UserId(pid as u32),
                Name::new(format!("p{pid}")),
            ),
            addresses: Default::default(),
            guests: false,
        };
        let paired = Message::QuickMatchPaired {
            room: pes_world::ids::RoomId(1),
            members: vec![member(11), member(22)],
        };
        for (title, text) in [
            (Title::Pes2017, true),
            (Title::Pes2018, true),
            (Title::Pes2019, false),
            (Title::Pes2020, false),
            (Title::Pes2021, false),
        ] {
            let out = Pes2021World::new(title, AccountStore::default())
                .render_world_for(ConnId(1), &paired);
            let members = out[0].list("member").expect("members");
            assert_eq!(members[0].text("pname").is_some(), text, "{title:?}");
            assert_eq!(members[0].record("pname").is_some(), !text, "{title:?}");
        }
    }

    /// A Master League quick match introduces each player with his team; an
    /// ordinary quick match keeps the generic record.
    #[test]
    fn a_master_league_pairing_carries_each_players_team() {
        use crate::pes2013_ml::{Club, PES2014_CLUB_KEY};
        let store = crate::player_settings::PlayerSettings::default();
        for (pid, name) in [(7011, "Home FC"), (7022, "Away FC")] {
            let club = Club {
                name: name.to_string(),
                base_team_id: 101,
                ..Club::default()
            };
            store.save(pid, PES2014_CLUB_KEY, club.to_fields());
        }
        let member = |pid: i32| pes_world::command::QuickMatchMember {
            profile: Profile::new(
                ProfileId(pid),
                UserId(pid as u32),
                Name::new(format!("p{pid}")),
            ),
            addresses: Default::default(),
            guests: false,
        };
        let paired = Message::QuickMatchPaired {
            room: pes_world::ids::RoomId(1),
            members: vec![member(7011), member(7022)],
        };
        let accounts = AccountStore::default();
        let w = Pes2021World::new(Title::Pes2014, accounts)
            .for_wire(Title::Pes2014)
            .with_ml_teams(store);
        let team_names = |w: &Pes2021World| -> Vec<String> {
            let out = w.render_world_for(ConnId(1), &paired);
            out[0]
                .list("member")
                .expect("members")
                .iter()
                .map(|m| m.text("team_name").unwrap_or("?").to_string())
                .collect()
        };
        {
            let mut t = search_types().lock().unwrap();
            t.insert(7011, "ML_RANK".into());
            t.insert(7022, "ML_RANK".into());
        }
        assert_eq!(team_names(&w), ["Home FC", "Away FC"]);
        let out = w.render_world_for(ConnId(1), &paired);
        let members = out[0].list("member").unwrap();
        assert_eq!(members[0].text("team_power_lv"), Some("TEAM_POWER_LV1"));
        assert_eq!(members[0].num("base_team_id"), Some(101));
        search_types().lock().unwrap().insert(7022, "NONE".into());
        assert_eq!(team_names(&w), ["", ""]);
    }

    /// A paired player's kept myClub results reach his opponent as
    /// `game_result_wdl`; a player with none is sent without the key.
    #[test]
    fn the_pairing_carries_each_players_myclub_form() {
        let store = crate::player_settings::PlayerSettings::default();
        store.save(
            22,
            crate::pes2021_myclub_book::WALLET_KEY,
            crate::player_settings::fields(&[(
                "last_results",
                "L,1791266942,A,2493,174,2,0,0,0,0,NORMAL,NORMAL_END".into(),
            )]),
        );
        let member = |pid: i32| pes_world::command::QuickMatchMember {
            profile: Profile::new(
                ProfileId(pid),
                UserId(pid as u32),
                Name::new(format!("p{pid}")),
            ),
            addresses: Default::default(),
            guests: false,
        };
        let paired = Message::QuickMatchPaired {
            room: pes_world::ids::RoomId(1),
            members: vec![member(11), member(22)],
        };
        let out = world()
            .with_form(store)
            .render_world_for(ConnId(1), &paired);
        let members = out[0].list("member").expect("members");
        assert!(members[0].list("game_result_wdl").is_none());
        let form = members[1].list("game_result_wdl").expect("the form");
        assert_eq!(form.len(), 1);
        assert_eq!(form[0].num("team_id"), Some(2493));
        assert_eq!(form[0].text("game_result"), Some("LOSE"));
    }

    /// The one shape difference between the two titles this handler serves:
    /// `CMD_GET_GAMERESULTS` renders PES 2017's flat `player` entries and PES
    /// 2021's nested `pname` for the same recorded match.
    #[test]
    fn the_game_score_poll_reaches_the_world_and_renders_the_rooms_score() {
        let h = Pes2021World::new(Title::Pes2021, AccountStore::default()).with_match_records();
        let mut ask = KvMessage::new();
        ask.set_text("msg", "CMD_GET_GAME_SCORE");
        ask.set_num("pid", 5);
        assert!(matches!(
            h.world_command(ConnId(1), &ask),
            Some(Command::GetRoomScore { .. })
        ));
        let out = h.render_world(&Message::RoomScore(None));
        assert_eq!(out[0].command(), Some("CMD_GET_GAME_SCORE"));
    }

    #[test]
    fn the_result_push_names_both_players_on_every_title_that_reads_it() {
        use pes_world::command::MatchEndReason;
        use pes_world::model::Side;
        for title in [
            Title::Pes2017,
            Title::Pes2018,
            Title::Pes2019,
            Title::Pes2020,
            Title::Pes2021,
        ] {
            let accounts = AccountStore::default();
            let mut pids = Vec::new();
            for (steam, name) in [
                (76561198101724527u64, "Home Name"),
                (76561198200000011, "Away Name"),
            ] {
                accounts.create_for(&steam.to_string(), name);
                let w = Pes2021World::new(title, accounts.clone());
                let mut login = request("CMD_LOGIN");
                login.set_text("username", &format!("{steam:x}"));
                assert!(w.world_side_effect(ConnId(1), &login).is_some());
                pids.push(ProfileId(
                    player_ids(title, &steam.to_string()).unwrap().1 .0,
                ));
            }
            let result = Message::MatchResult {
                room: pes_world::ids::RoomId(1),
                winner: Some(Side::Home),
                reason: MatchEndReason::Normal,
                score: Default::default(),
                home: Some(pids[0]),
                away: Some(pids[1]),
                lines: Vec::new(),
                session: None,
            };
            let out = Pes2021World::new(title, accounts).render_world(&result);
            let names: Vec<_> = out[0]
                .list("player_list")
                .expect("players")
                .iter()
                .map(|p| {
                    p.record("pes_pname")
                        .and_then(|n| n.text("name"))
                        .map(str::to_string)
                })
                .collect();
            assert_eq!(
                names,
                vec![Some("Home Name".to_string()), Some("Away Name".to_string())],
                "{title:?}"
            );
        }
    }

    #[test]
    fn only_the_ranking_match_placement_list_goes_to_the_world() {
        let world = |title| Pes2021World::new(title, AccountStore::default()).with_match_records();
        let ask = |rating_type: &str| {
            let mut r = request(GET_BEGINNERRATING);
            r.set_num("pid", 7);
            r.set_text("rating_type", rating_type);
            r
        };
        let routed = world(Title::Pes2014).world_command(ConnId(1), &ask("NONE"));
        assert!(matches!(
            routed,
            Some(Command::GetPlayerRecord {
                profile: ProfileId(7),
                view: pes_world::records::RecordView::BeginnerRating,
                ..
            })
        ));
        for other in ["ML_MATCH", "ML_DIVISION_1"] {
            assert!(world(Title::Pes2014)
                .world_command(ConnId(1), &ask(other))
                .is_none());
        }
        for title in [Title::Pes2017, Title::Pes2021] {
            assert!(world(title)
                .world_command(ConnId(1), &ask("NONE"))
                .is_none());
        }
    }

    #[test]
    fn match_records_render_by_title() {
        use pes_world::ids::MatchId;
        use pes_world::model::{Period, Side};
        use pes_world::records::{MatchRecord, MatchSide, PlayerRecord, RecordView};

        let side = |p: i32| MatchSide {
            profile: ProfileId(p),
            name: format!("p{p}"),
            team: None,
            goals: [1, 0, 0, 0, 0],
            progress: None,
        };
        let record = PlayerRecord {
            view: RecordView::MatchResults,
            profile: ProfileId(1),
            name: "p1".into(),
            stats: Default::default(),
            rank: 0,
            matches: vec![MatchRecord {
                match_id: MatchId(1),
                date: 1,
                home: side(1),
                away: side(2),
                winner: Some(Side::Home),
                reason: pes_world::command::MatchEndReason::Normal,
                abandoned_by: None,
                last_period: Period::FirstHalf,
                duration: 0,
                started_at: 0,
                extras: Vec::new(),
                ranked: true,
                coop: None,
                season: 0,
                extra: None,
            }],
            names: Vec::new(),
        };
        let message = Message::PlayerRecord(Box::new(record));

        let p2017 = Pes2021World::new(Title::Pes2017, AccountStore::default()).with_match_records();
        let out = p2017.render_world(&message);
        assert_eq!(
            out[0].list("rlist").unwrap()[0].list("player").unwrap()[0].text("pname"),
            None,
            "2017 has no pname record"
        );
        assert_eq!(
            out[0].list("rlist").unwrap()[0].list("player").unwrap()[0].text("name"),
            Some("p1")
        );

        let p2021 = Pes2021World::new(Title::Pes2021, AccountStore::default()).with_match_records();
        let out = p2021.render_world(&message);
        let player = &out[0].list("rlist").unwrap()[0].list("player").unwrap()[0];
        assert_eq!(
            player.record("pname").and_then(|p| p.text("name")),
            Some("p1")
        );
    }

    /// The regression `docs/architecture-review.md` asked for: connect, log
    /// in, select a player and start searching on several connections through
    /// a real `World`, then disconnect every one of them, and check that
    /// nothing this handler keeps outside the `World` - [`players`],
    /// [`matches`], and this deployment's matchmaking queue - is still
    /// holding an entry for a connection that is gone.
    ///
    /// Before `forget` existed, every one of these grew by one entry per
    /// connection ever accepted, for the life of the process; `ConnId` is
    /// never reused, so nothing ever aliased a stale entry and nothing ever
    /// noticed either.
    #[test]
    fn disconnect_releases_players_matches_and_matchmaking_tickets() {
        use pes_world::ids::LobbyId;
        use pes_world::{LobbyConfig, World};

        let queue = crate::matchmaking::MatchQueue::default();
        let mut world = World::new([LobbyConfig {
            id: LobbyId(1),
            name: "Lobby 1".into(),
            capacity: 100,
            max_rooms: 40,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: Title::Pes2021,
        }]);

        // `players()` and `matches()` are process-wide, shared with every
        // other test in this module running concurrently, so this test's own
        // connection ids must not collide with the small ones (`ConnId(1)`,
        // `ConnId(2)`, ...) those tests use, or it would be racing them for
        // the same map entries rather than testing its own.
        const N: i64 = 5;
        let mut conns = Vec::new();
        for i in 0..N {
            let pid = 900_000 + i;
            let accounts = AccountStore::default();
            accounts.remember_steam_id(&pid.to_string());
            accounts.create(&format!("p{i}"));
            let handler = Pes2021World::new(Title::Pes2021, accounts).with_queue(queue.clone());
            let conn = ConnId(90_000_000 + i as u64);

            world.apply(Command::Connected {
                conn,
                title: Title::Pes2021,
            });
            let mut login = request("CMD_LOGIN");
            // `username` is read as hex (see `account::login_platform_id`).
            login.set_text("username", &format!("{pid:x}"));
            let Some(command) = handler.world_side_effect(conn, &login) else {
                panic!("login")
            };
            world.apply(command);
            let mut select = request("CMD_SET_CURRENTPLAYER");
            select.set_num("player_id", 1);
            let Some(command) = handler.world_side_effect(conn, &select) else {
                panic!("select")
            };
            world.apply(command);
            // Unique constraints, so nobody here is paired away by the queue
            // before the assertions below can see their ticket.
            queue.join(
                pid,
                crate::matchmaking::Constraints {
                    class_type: format!("c{i}"),
                    ..Default::default()
                },
            );
            conns.push((conn, handler, pid));
        }
        // The shape `render_world_for` leaves in `matches()` once a pairing is
        // rendered, for one of these connections.
        matches().lock().unwrap().insert(conns[0].0, (1, true));

        for (conn, _, _) in &conns {
            assert!(
                players().lock().unwrap().contains_key(conn),
                "{conn:?} selected a player"
            );
        }
        assert!(matches().lock().unwrap().contains_key(&conns[0].0));
        assert_eq!(
            queue.waiting(),
            N as usize,
            "every connection is still searching"
        );

        for (conn, handler, _) in &conns {
            world.apply(Command::Disconnected { conn: *conn });
            handler.forget(*conn);
        }

        for (conn, _, _) in &conns {
            assert!(
                !players().lock().unwrap().contains_key(conn),
                "{conn:?}'s player id was never released"
            );
            assert!(
                !matches().lock().unwrap().contains_key(conn),
                "{conn:?}'s match id was never released"
            );
        }
        assert_eq!(
            queue.waiting(),
            0,
            "a departing connection's matchmaking ticket was left waiting forever"
        );
    }

    /// A player who reconnects before the old connection's teardown arrives
    /// has two connections on one `pid` for a moment. The old one going away
    /// must not take the new one's matchmaking ticket or co-op state with it.
    #[test]
    fn a_late_teardown_of_an_old_connection_leaves_the_new_one_searching() {
        let queue = crate::matchmaking::MatchQueue::default();
        let handler =
            Pes2021World::new(Title::Pes2021, AccountStore::default()).with_queue(queue.clone());
        let pid = 910_000;
        let (old, new) = (ConnId(91_000_000), ConnId(91_000_001));
        {
            let mut p = players().lock().unwrap();
            p.insert(old, pid);
            p.insert(new, pid);
        }
        queue.join(pid, crate::matchmaking::Constraints::default());
        crate::pes2021_coop::enter_coop(pid);

        handler.forget(old);
        assert_eq!(queue.waiting(), 1, "the new session's ticket survives");
        assert!(crate::pes2021_coop::in_coop(pid));
        assert!(players().lock().unwrap().contains_key(&new));

        handler.forget(new);
        assert_eq!(queue.waiting(), 0);
        assert!(!crate::pes2021_coop::in_coop(pid));
    }

    /// The game relay's key: a player's match, found by `pid` across the
    /// player's connections, the same for every player noted into it, and
    /// gone with the connection.
    #[test]
    fn a_players_match_is_found_by_pid_and_released_with_the_connection() {
        let (a, b, c) = (
            ConnId(0x7a00_0001),
            ConnId(0x7a00_0002),
            ConnId(0x7a00_0003),
        );
        let (pa, pb, pc) = (0x7a01, 0x7a02, 0x7a03);
        {
            let mut p = players().lock().unwrap();
            p.insert(a, pa);
            p.insert(b, pb);
            p.insert(c, pc);
        }
        assert_eq!(match_of_player(pa), None, "no match before a pairing");
        note_match(a, 9001, true);
        note_match(b, 9001, false);
        note_match(c, 9002, true);
        assert_eq!(match_of_player(pa), Some(9001));
        assert_eq!(match_of_player(pb), Some(9001));
        assert_eq!(match_of_player(pc), Some(9002));
        let w = Pes2021World::default();
        for conn in [a, b, c] {
            w.forget(conn);
        }
        assert_eq!(match_of_player(pa), None);
    }
}
