//! The replies PES 2010-2013 reads that nothing here used to send.
//!
//! # Where these come from
//!
//! Not from traffic. Each command below has a
//! reply field table in the client's own binary that belongs to that command
//! alone, extracted into `corpus/pes2013/reference/command-schema.txt`. Of the
//! seventy-two commands with a reply block there, forty-six share their block
//! with other commands - one parser serving many messages, so the block is a
//! superset and says nothing about which fields any one command reads. Those
//! are left alone. The twenty-six with a block of their own are the ones this
//! module can act on, and it implements the twenty that were not already
//! answered in full elsewhere.
//!
//! # Why a handler of its own
//!
//! [`crate::menu::MenuHandler`] is also the fallback behind
//! [`crate::pes2021_menu::Pes2021MenuHandler`] in the 2017 and 2021 chain, so a
//! field table read out of the PES 2013 binary put there would be sent to two
//! titles nothing has checked it against. This handler is placed ahead of the
//! menu in the 2010-2013 chain only. It is the same arrangement the 2021
//! generation already uses, in the other direction.
//!
//! # Empty is an answer
//!
//! Most of what is here is a list count, and every one of them is zero. That is
//! not a placeholder: a client reads a count before it loops, and a count that
//! is present and zero is the difference between "nobody is on your friends
//! list" and a reply the client cannot parse. Refusing instead stops it at an
//! error dialog, which is how `CMD_GET_SERVER_ENV` was found.
//!
//! Where a count has a companion list whose wire key this project has not read,
//! only the count is sent. A client that reads zero never asks for the entries,
//! so inventing a name for them would be a guess that buys nothing.

use pes_proto::KvMessage;
use pes_world::ids::wire_pid;

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::service::{ContextHandler, Fidelity};

/// Counts of things this server has none of.
///
/// Each name is the whole reply its command's field table lists, so a zero here
/// is a complete answer and not a partial one.
const EMPTY_COUNTS: &[(&str, &str)] = &[
    ("CMD_GET_BEGINNERRATING", "rating_list_num"),
    ("CMD_GET_COMPLETEDWINTEAMLIST", "team_id_list_num"),
    ("CMD_GET_FRIENDLIST", "friend_num"),
    ("CMD_GET_GAMERESULTS", "rlist_num"),
    ("CMD_GET_JOINEDCOMMULIST", "commu_num"),
    ("CMD_GET_MATCHREJECTLIST", "reject_list_num"),
    ("CMD_GET_SENDSHORTMAILLIST", "smail_num"),
];

/// How many matches this player finished properly, as a percentage.
///
/// Four names, two horizons: the last ten matches and every match. The answer
/// of a service with no World behind it, which records no matches; with one,
/// the bridge answers from the player's record (`crate::match_records`).
/// **Chosen** at a hundred rather than zero for the same reason
/// [`crate::menu::SERVER_ENV`]'s thresholds are permissive - a player who has
/// never disconnected has not disconnected. Zero would read as "abandons every
/// game" to any deployment that later sets a threshold.
const NORMALEND_RATE: &[&str] = &[
    "normalend_10_rate",
    "normalend_all_rate",
    "lastlogin_normalend_10_rate",
    "lastlogin_normalend_all_rate",
];

/// How many people are in each of the three places the top menu counts them.
///
/// Zero until something counts them. The World knows its own population, and
/// this is the seam where that would be read; it is not wired up because the
/// handler ahead of this one is the bridge, and a count this one invented would
/// disagree with the block list the client is about to be sent.
const PLAYER_NUMBERS: &[&str] = &["network_player_num", "commu_player_num", "compe_player_num"];

/// The top menu's ranking tables, and the error slot beside each one.
///
/// Six counts and nine error strings. A client shown zero rankings and no error
/// renders an empty table, which is what a server with no match history has.
const TOPMENU_COUNTS: &[&str] = &[
    "rank_list_num",
    "div3_rank_list_num",
    "div4_rank_list_num",
    "div5_rank_list_num",
    "commu_versus_rank_list_num",
    "ml_popular_rank_num",
];

/// `"0"` in every one of these means the section loaded. See [`TOPMENU_COUNTS`].
///
/// **Chosen**: the field table gives the names and says they are text, not what
/// a set error looks like. `"0"` is the spelling this era uses for every other
/// text flag - `manner_warning_at_login`, `is_restricted` - so an unset error
/// is spelled the same way.
const TOPMENU_ERRORS: &[&str] = &[
    "error_div1_rank",
    "error_div4_rank",
    "error_div5_rank",
    "error_commu_versus_rank",
    "error_compe_notice",
    "error_last_compe",
    "error_ml_popumar_rank",
    "error_mlo_compe_notice",
    "error_mlo_last_compe",
];

/// Which of a player's own numbers quick match is allowed to filter on, for a
/// player who has never saved a choice.
///
/// **Chosen**, all off, on this project's standing preference for the
/// permissive default: a new deployment has one or two people in it, and a
/// search that filters on rating finds nobody. Once a player saves their own
/// with `CMD_SET_QUICKMATCHOPTION`, they get those back instead.
const QUICK_MATCH_OPTION_DEFAULT: &str = "0";

/// How many players are queueing in each quick-match mode.
///
/// OBSERVED: `FUN_00620d30`, the reply consumer the client's request template
/// hands `CMD_GET_QUICKMATCHNUMBERS` to, reads exactly these three as numbers
/// and stores them at `+0x180`, `+0x184`, `+0x188`. There is no
/// `free_1vs1_num`; the symmetry is a trap.
const QUICK_MATCH_NUMBERS: &[&str] = &["rank_1vs1_num", "rank_2vs2_num", "free_2vs2_num"];

/// What the Master League data object reads from the same command.
///
/// OBSERVED: the ML data object (`0x5ca3a0`, slot `+0xdf4`) sends
/// `CMD_GET_QUICKMATCHNUMBERS` with no fields too, and its reader `0x5c9690`
/// takes these two (int32, optional) once `result` is NOERR. Both requests
/// are the same, so every reply carries all five.
const ML_MATCH_NUMBERS: &[&str] = &["ml_match_num", "ml_coach_num"];

/// The lobby's list of matches being played (`CMD_REQWATCHL_LOBBY_MATCH_LIST`).
///
/// OBSERVED: the lobby match-list scene (vtable `0x1430090`) arms it from job
/// `0x685ea0` with the player's `pid`; the kind table names the count
/// `match_num`, the list `match_list` and the id `room_id`, at most 50. On
/// every reply or push the scene's parser `0x6262f0` needs `match_num` (int32)
/// and reads each `match_list[i]` through `0x625cb0`, every field required and
/// a failing entry skipped: `room_name`, `home` and `away` (`0x6258f0`:
/// `name`, `pid`, `xuid` i64, `team_id`, and `score` with `score_1st`,
/// `score_2nd`, `score_ex1st`, `score_ex2nd`, `score_pk`), `game_phase` (table
/// 0x23), `match_id` and `room_id`. A non-NOERR reply ends the watch with the
/// error. `list_type` `DEL` removes entries by `room_id` (`0x12fd870`).
///
/// Answered from the rooms this connection was last sent
/// ([`crate::pes2013_lists::lobby_match_list`]); a connection that has not
/// asked for the room list sees none, which the scene shows as no match.
const LOBBY_MATCH_LIST: &str = "CMD_REQWATCHL_LOBBY_MATCH_LIST";

/// The notice of communities that completed a win with a team
/// (`CMD_GET_UNLOCKEDWINCOMPLETELIST`).
///
/// OBSERVED: sent by scene `0x64af50` (`0x64ae30`: `pid`, `team_id`); the
/// scene parses any reply with `0x64afd0` without checking `result`:
/// `unlock_data_list_num` (int32, required), then for each of three slots
/// `unlock_data_list[i].is_unlock` (`NO` when missing) and, unless `NO`,
/// `is_defaultcommu` (int32) and `commu_name`. A count of 0 closes the scene;
/// any other opens the notice.
///
/// SEAM: no community's completed wins are kept per team, so nothing is ever
/// newly unlocked and the count is 0.
const UNLOCKED_WIN_COMPLETE: &str = "CMD_GET_UNLOCKEDWINCOMPLETELIST";

/// `CMD_GET_IPANDPORT_NTL`, answered with `result` alone, by choice.
///
/// OBSERVED (static): the room join (`0x624262`, after `CMD_JOIN_ROOM`, `pid`
/// = the room's owner) reads the reply with `0x54f970`. Missing a field it
/// skips the peer setup; with `pid`, `ntl_nat_type` and the three addresses
/// it signs the peer (`0x54cd90`) and hands it to the Multiplayer object
/// `[0x19e8648]` (`0x10da600`, called at `0x54fd48`). The NTL peer object
/// (`0x58d500`) reads the same fields and fails without them.
///
/// OBSERVED (two retail clients, 2026-10-02): with every field sent from the
/// World's peer lookup, the joiner registered the owner early and the room
/// match hung at "Establishing communications" on both clients; with
/// `result` alone, as here, room matches play. So the fields stay unsent
/// until the client is shown to need them; see
/// `docs/pes2013-live-commands.md`.
const IPANDPORT_NTL: &str = "CMD_GET_IPANDPORT_NTL";

/// Answered with less than their readers take, on purpose; see each note.
const RESULT_ONLY_BY_CHOICE: &[&str] = &[IPANDPORT_NTL, HOME_COMMU];

/// `CMD_SET_HOME_COMMU`, which PES 2011 and PES 2012 send when Edit Basic Info is
/// left (OBSERVED on PES 2012, `commu_id=0` with nothing chosen; send sites
/// `0x5543bf` and `0x6426a4`). Refused, the client shows "An error has
/// occurred." over the same screen and cannot leave it. The client reads
/// `result` only. The home community is not kept: the World has no such field
/// (a named seam).
const HOME_COMMU: &str = "CMD_SET_HOME_COMMU";

/// `CMD_GET_MATCHID`; see [`crate::pes2013_match::match_id`].
const MATCH_ID: &str = "CMD_GET_MATCHID";

/// Answered with their whole shape and no data, for want of the state that
/// would fill them. See each one's note.
const EMPTY_FOR_WANT_OF_STATE: &[&str] = &[UNLOCKED_WIN_COMPLETE];

/// Answered from a read of each reply reader, which the scraped schema has no
/// block of its own for (`CMD_GET_QUICKMATCHNUMBERS`'s is shared with another
/// command: readers `0x620d30` and `0x5c9690`).
#[cfg(test)]
const READ_FROM_THEIR_READERS: &[&str] = &[
    HOME_COMMU,
    LOBBY_MATCH_LIST,
    UNLOCKED_WIN_COMPLETE,
    "CMD_GET_QUICKMATCHNUMBERS",
    IPANDPORT_NTL,
];

/// The three fields `CMD_SET_PLAYERPROFILE` answers with.
///
/// One error slot per field the client just tried to set. `"0"` is "accepted",
/// spelled as in [`TOPMENU_ERRORS`]. Nothing here validates a profile, so all
/// three are always accepted - which is a statement about this server, not
/// about the protocol.
pub const PROFILE_ERRORS: &[&str] = &[
    "error_intro",
    "error_favorite_team",
    "error_favorite_player",
];

/// Commands answered with the envelope and nothing else.
///
/// The client's own reply tables give these no block, so `result` is the whole
/// answer and there is no field to check them against. Named rather than left
/// to fall out of the tests, because "answers no fields" and "was forgotten"
/// look identical from outside.
#[allow(dead_code)] // a named list for readers; the tests do not iterate it
const ENVELOPE_IS_THE_ANSWER: &[&str] = &[
    "CMD_JOIN_LOBBY",
    "CMD_LEAVE_LOBBY",
    "CMD_SET_QUICKMATCHOPTION",
];

/// Commands this handler answers.
pub const PES2013_MENU_COMMANDS: &[&str] = &[
    "CMD_GET_BEGINNERRATING",
    "CMD_GET_COMMUSEASONRESULT",
    "CMD_GET_COMPLETEDWINTEAMLIST",
    "CMD_GET_FRIENDLIST",
    "CMD_GET_GAMERESULTS",
    "CMD_GET_JOINEDCOMMULIST",
    "CMD_GET_LOBBYINFO",
    "CMD_GET_LOBBYLIST",
    "CMD_JOIN_LOBBY",
    "CMD_LEAVE_LOBBY",
    "CMD_GET_MATCHREJECTLIST",
    "CMD_GET_ML_PLAYERPARAMSIZE",
    "CMD_GET_NORMALEND_RATE",
    "CMD_GET_PLAYERNUMBERS",
    "CMD_GET_PRETOPINFOLIST",
    "CMD_GET_QUICKMATCHNUMBERS",
    "CMD_GET_QUICKMATCHOPTION",
    "CMD_GET_MATCHID",
    "CMD_GET_IPANDPORT_NTL",
    "CMD_GET_UNLOCKEDWINCOMPLETELIST",
    "CMD_REQWATCHL_LOBBY_MATCH_LIST",
    "CMD_GET_RANKING",
    "CMD_GET_SENDSHORTMAILLIST",
    "CMD_GET_TOPMENU_INFO",
    // Sent on this context and not the account one, which is where it was first
    // implemented and where a retail PES 2013 never sends it: **observed**, the
    // client tagging it `svrtype="MENU"` and getting `ERR_REFUSED` from the
    // catalog's verb rule right after choosing its avatar and nickname.
    //
    // The request carries the profile as one nested record; see
    // `crate::player_profile` for its fields and where they are kept.
    "CMD_SET_PLAYERPROFILE",
    // One of the nine this generation's post-registration screen owns (see
    // `docs/pes2013-bringup.md`), and the only one of the nine no handler
    // served: its `SET` verb made it a mutation, so it would have been refused
    // the moment the client sent it. The client's own table gives it three
    // request fields and no reply block, so the envelope is the whole answer.
    "CMD_SET_QUICKMATCHOPTION",
    HOME_COMMU,
];

/// What a deployment writes at the top of its lobby.
///
/// The three names are the client's; the words are the operator's. Empty is a
/// legitimate value and is what a deployment that has said nothing gets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LobbyInfo {
    pub title: String,
    pub intro: String,
    pub info: String,
}

impl LobbyInfo {
    fn write_into(&self, reply: &mut KvMessage) {
        reply.set_text("title", &self.title);
        reply.set_text("sentence_intro", &self.intro);
        reply.set_text("sentence_info", &self.info);
    }
}

/// The greeting, shared and updatable without a restart. See
/// [`crate::live::Live`].
pub type LobbyInfoFeed = crate::live::Live<LobbyInfo>;

/// One entry in `CMD_GET_LOBBYLIST`, the "Select server" screen of the
/// Friendly Match Lobby.
///
/// The fields are the consumer's own: FUN_00629e70, run under emulation
/// (tools/pes13/emu), reads `lobby_list_num` and, per entry,
/// `lobby_list[i].lobby_id`, `.name` and `.player_num`, and nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lobby {
    pub id: i64,
    pub name: String,
    pub players: i64,
}

/// **Chosen**: one lobby, the Open Community every player is put in.
///
/// A seam. This generation has three levels - block, lobby, room - and the
/// World models two, the World's lobby being this generation's block. With a
/// World behind the service, [`crate::bridge`] answers the list and counts
/// everyone in any block as present in this one lobby, which is right while
/// there is one; a second would need the third level in the World. An empty
/// list is worse than a fixed one: the client shows an empty "Select server"
/// screen and there is nothing to choose (observed).
pub(crate) fn default_lobbies() -> Vec<Lobby> {
    vec![Lobby {
        id: 1,
        name: "Open Community".into(),
        players: 0,
    }]
}

/// `CMD_GET_LOBBYLIST`'s body: the count, and each lobby's id, name and
/// player count (the consumer's fields; see [`Lobby`]).
pub(crate) fn write_lobby_list(reply: &mut KvMessage, lobbies: &[Lobby]) {
    reply.set_num("lobby_list_num", lobbies.len() as i64);
    let entries = lobbies
        .iter()
        .map(|lobby| {
            let mut entry = KvMessage::new();
            entry.set_num("lobby_id", lobby.id);
            entry.set_text("name", &lobby.name);
            entry.set_num("player_num", lobby.players);
            entry
        })
        .collect();
    reply.set_list("lobby_list", entries);
}

/// The PES 2010-2013 menu replies, ahead of [`crate::menu::MenuHandler`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pes2013MenuHandler {
    /// Off for a title these field tables were not read from.
    ///
    /// The chain this sits in is built for every key-value title, and a chain
    /// whose shape changed with the title would be a different type per branch.
    /// So the handler is always in place and answers nothing unless the title is
    /// one of PES 2010 to 2013 - the same arrangement
    /// [`crate::bridge::WorldBridge::disabled`] uses.
    enabled: bool,
    /// The lobby's greeting. Read fresh on every `CMD_GET_LOBBYINFO`, so an
    /// operator's edit reaches the next client that asks without a restart.
    /// See [`LobbyInfoFeed`].
    pub lobby: LobbyInfoFeed,
    /// What `CMD_GET_LOBBYLIST` offers. See [`default_lobbies`].
    pub lobbies: Vec<Lobby>,
    /// Where saved quick-match filters are kept, shared with every other
    /// connection. See [`crate::matchmaking::QuickMatchOption`].
    queue: crate::matchmaking::MatchQueue,
    /// Where saved player profiles are kept, shared with the bridge that
    /// renders them. See [`crate::player_profile`].
    profiles: crate::player_profile::PlayerProfiles,
    /// Which connection this is, and so which player: neither quick-match
    /// command nor the profile names one (**observed**, the client's own
    /// field tables give them no `pid`).
    own: crate::bridge::OwnConnection,
    /// The keys `CMD_GET_QUICKMATCHOPTION` answers and `CMD_SET_QUICKMATCHOPTION`
    /// keeps, each with the value sent when the player saved none. PES 2013's
    /// unless [`Self::with_quickmatch_fields`] says otherwise.
    quickmatch_fields: &'static [(&'static str, &'static str)],
}

/// PES 2013's quick-match keys with their default. See
/// [`crate::matchmaking::PES2013_QUICKMATCH_FIELDS`].
const PES2013_QUICKMATCH_DEFAULTS: [(&str, &str); 3] = [
    ("is_pass_level", QUICK_MATCH_OPTION_DEFAULT),
    ("is_rating", QUICK_MATCH_OPTION_DEFAULT),
    ("is_team_power", QUICK_MATCH_OPTION_DEFAULT),
];

impl Default for Pes2013MenuHandler {
    fn default() -> Self {
        Self {
            enabled: true,
            lobby: LobbyInfoFeed::default(),
            lobbies: default_lobbies(),
            queue: Default::default(),
            profiles: Default::default(),
            own: Default::default(),
            quickmatch_fields: &PES2013_QUICKMATCH_DEFAULTS,
        }
    }
}

impl Pes2013MenuHandler {
    /// A handler that claims nothing, for a title this module is not about.
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            ..Self::default()
        }
    }

    /// Keep saved quick-match filters in this queue, which every connection
    /// shares, rather than in one of this handler's own.
    pub fn with_match_queue(mut self, queue: crate::matchmaking::MatchQueue) -> Self {
        self.queue = queue;
        self
    }

    /// Keep saved player profiles here. The bridge that renders
    /// `CMD_GET_PLAYERINFO` has to be given the same store.
    pub fn with_player_profiles(mut self, store: crate::player_profile::PlayerProfiles) -> Self {
        self.profiles = store;
        self
    }

    /// Share a live greeting instead of a fixed one, so an edit through the
    /// web panel is visible to the next request without rebuilding this
    /// profile.
    /// Answer and keep these quick-match keys instead of PES 2013's, for a
    /// title whose client reads others (PES 2011's
    /// [`crate::matchmaking::PES2011_QUICKMATCH_FIELDS`]).
    pub fn with_quickmatch_fields(
        mut self,
        fields: &'static [(&'static str, &'static str)],
    ) -> Self {
        self.quickmatch_fields = fields;
        self
    }

    pub fn with_lobby_feed(mut self, feed: LobbyInfoFeed) -> Self {
        self.lobby = feed;
        self
    }

    /// Learn which connection this is from the bridge in front of it. See
    /// [`crate::bridge::OwnConnection`].
    pub fn with_connection(mut self, own: crate::bridge::OwnConnection) -> Self {
        self.own = own;
        self
    }

    /// The player this connection selected, as the id the stores key on.
    fn player(&self) -> Option<i64> {
        self.own.player().map(|p| wire_pid(p.0))
    }
}

impl ContextHandler for Pes2013MenuHandler {
    fn context(&self) -> Context {
        Context::Menu
    }

    fn commands(&self) -> &'static [&'static str] {
        if self.enabled {
            PES2013_MENU_COMMANDS
        } else {
            &[]
        }
    }

    /// Every one of these sends its command's whole field table, so each is as
    /// finished as the client's own code allows. What is not finished is the
    /// data behind them, which is a different kind of gap: see the module's
    /// note on why an empty list is an answer.
    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        (self.enabled && PES2013_MENU_COMMANDS.contains(&command)).then(|| {
            if EMPTY_FOR_WANT_OF_STATE.contains(&command)
                || RESULT_ONLY_BY_CHOICE.contains(&command)
            {
                Fidelity::Partial
            } else {
                Fidelity::Full
            }
        })
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        if !self.enabled || !PES2013_MENU_COMMANDS.contains(&command) {
            return None;
        }
        let mut reply = envelope::reply_to(request, ResultCode::NoErr);
        match command {
            // The same announcement pair the gate already answers
            // `CMD_GET_TOPINFOLIST` with, including Konami's three-n typo. See
            // `crate::gateinfo::write_announcements`.
            "CMD_GET_PRETOPINFOLIST" => {
                crate::gateinfo::write_announcements(&mut reply);
            }
            // A second announcement list with its own count name. The list's own
            // wire key is not established, so only the count goes out; see the
            // module note.
            "CMD_GET_COMMUSEASONRESULT" => {
                reply.set_num("annnounce_season_list_num", 0);
            }
            "CMD_GET_LOBBYINFO" => self.lobby.snapshot().write_into(&mut reply),
            "CMD_GET_LOBBYLIST" => write_lobby_list(&mut reply, &self.lobbies),
            // **Seam.** Entering and leaving a lobby, acknowledged and not
            // recorded: the client's own tables give neither command a reply
            // block, and the World has no lobby level to record it in (see
            // `default_lobbies`). Refused, as the catalog refuses every mutation
            // it cannot back, the client would stop at the lobby's door.
            "CMD_JOIN_LOBBY" | "CMD_LEAVE_LOBBY" => {}

            // The size of the Master League player parameter file the Sign
            // Player screen downloads (see `crate::ml_player_params`). Only PES
            // 2012 sends this over the lobby connection (PES 2011 has no such
            // command, PES 2013 asks over HTTP), so the file is PES 2012's. Both
            // sizes zero says there is nothing to download, which is the state a
            // client handles; a size with no file behind it is not.
            "CMD_GET_ML_PLAYERPARAMSIZE" => {
                let (size, full) = crate::ml_player_params::file(pes_proto::Title::Pes2012)
                    .map_or((0, 0), |f| (f.file_size(), f.uncompressed));
                reply.set_num("file_size", size as i64);
                reply.set_num("uncompressed_file_size", full as i64);
            }
            "CMD_GET_NORMALEND_RATE" => {
                for field in NORMALEND_RATE {
                    reply.set_num(field, 100);
                }
            }
            "CMD_GET_PLAYERNUMBERS" => {
                for field in PLAYER_NUMBERS {
                    reply.set_num(field, 0);
                }
            }
            // SEAM: zero, for the reason `PLAYER_NUMBERS` gives.
            "CMD_GET_QUICKMATCHNUMBERS" => {
                for field in QUICK_MATCH_NUMBERS.iter().chain(ML_MATCH_NUMBERS) {
                    reply.set_num(field, 0);
                }
            }
            IPANDPORT_NTL | HOME_COMMU => {}
            MATCH_ID => {
                let id = self
                    .own
                    .get()
                    .and_then(crate::pes2013_match::match_id)
                    .unwrap_or_default();
                reply.set_text("match_id", &id);
            }
            LOBBY_MATCH_LIST => {
                let rooms = self
                    .own
                    .get()
                    .map(crate::bridge::rooms_seen_by)
                    .unwrap_or_default();
                let listed = crate::pes2013_lists::lobby_match_list(&rooms);
                reply.set_num("match_num", listed.num("match_num").unwrap_or(0));
                reply.set_list(
                    "match_list",
                    listed.list("match_list").unwrap_or(&[]).to_vec(),
                );
                reply.set_text("list_type", "ADD");
            }
            UNLOCKED_WIN_COMPLETE => {
                reply.set_num("unlock_data_list_num", 0);
            }
            // What this player saved, field by field, and the default for
            // anything they never set: the client reads all three.
            "CMD_GET_QUICKMATCHOPTION" => {
                let saved = self
                    .player()
                    .and_then(|pid| self.queue.quickmatch_option(pid));
                for (field, default) in self.quickmatch_fields {
                    let value = saved
                        .as_ref()
                        .and_then(|o| o.get(field))
                        .filter(|v| !v.is_empty())
                        .unwrap_or(default);
                    reply.set_text(field, value);
                }
            }
            // One text field carrying the whole table. Empty without a World,
            // which is the only thing that ranks anybody; with one, the bridge
            // answers first (`crate::match_records::ranking_2013`). The PES
            // 2013 PC client never sends this here: its network library
            // fetches the table from the `RANK` url and writes the reply
            // itself (`crate::match_records::ranking_document_2013`).
            "CMD_GET_RANKING" => {
                reply.set_text("ranking_data", "");
            }
            // One error slot per field the client just tried to set, and `"0"`
            // in each means accepted. Nothing here validates a profile, so
            // nothing here can reject one. Shared with the account context,
            // which answers the same command for the titles that send it there.
            //
            // Kept for `CMD_GET_PLAYERINFO` to send back, and stored through
            // the World by the bridge's side effect.
            "CMD_SET_PLAYERPROFILE" => {
                for field in PROFILE_ERRORS {
                    reply.set_text(field, "0");
                }
                let fields = crate::player_profile::fields_of(request);
                match self.player() {
                    Some(pid) if !fields.is_empty() => self.profiles.save(pid, fields),
                    Some(_) => {}
                    None => {
                        tracing::warn!("a profile arrived before a player was selected; not kept")
                    }
                }
            }
            // The three flags the client filters a quick match on, coming back
            // the other way. Kept per player for the next
            // `CMD_GET_QUICKMATCHOPTION`, and stored through the World by the
            // bridge's side effect so they outlive the process.
            "CMD_SET_QUICKMATCHOPTION" => {
                let names: Vec<&str> = self.quickmatch_fields.iter().map(|(n, _)| *n).collect();
                let option = crate::matchmaking::QuickMatchOption::from_request(request, &names);
                match self.player() {
                    Some(pid) => self.queue.save_quickmatch_option(pid, option),
                    None => tracing::warn!(
                        "quick match filters arrived before a player was selected; not kept"
                    ),
                }
            }
            "CMD_GET_TOPMENU_INFO" => {
                for field in TOPMENU_COUNTS {
                    reply.set_num(field, 0);
                }
                for field in TOPMENU_ERRORS {
                    reply.set_text(field, "0");
                }
            }
            other => {
                let (_, count) = EMPTY_COUNTS.iter().find(|(name, _)| *name == other)?;
                reply.set_num(count, 0);
            }
        }
        Some(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::envelope;

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, command);
        m.set_num(envelope::RQID, 7);
        m
    }

    /// The list this handler claims and the list it can answer are the same
    /// list. A name in one and not the other is a command answered with an
    /// empty success, which is the failure this module exists to remove.
    #[test]
    fn every_command_it_claims_it_answers_with_fields() {
        let handler = Pes2013MenuHandler::default();
        for command in PES2013_MENU_COMMANDS {
            let reply = handler.answer(&request(command)).expect(command);
            assert_eq!(reply.text(envelope::RESULT), Some("NOERR"), "{command}");
            assert_eq!(
                reply.num(envelope::RQID),
                Some(7),
                "{command} must echo rqid"
            );
            // msg and result are the envelope; anything past them is the answer,
            // except where the client reads nothing past them.
            if ENVELOPE_IS_THE_ANSWER.contains(command) || RESULT_ONLY_BY_CHOICE.contains(command) {
                continue;
            }
            assert!(reply.len() > 3, "{command} answered with nothing");
        }
    }

    #[test]
    fn a_disabled_handler_claims_nothing_so_a_later_title_is_unaffected() {
        let off = Pes2013MenuHandler::disabled();
        assert!(off.commands().is_empty());
        for command in PES2013_MENU_COMMANDS {
            assert!(off.answer(&request(command)).is_none(), "{command}");
            assert_eq!(off.fidelity(command), None, "{command}");
        }
    }

    #[test]
    fn the_player_parameter_size_reply_matches_the_file_served() {
        let reply = Pes2013MenuHandler::default()
            .answer(&request("CMD_GET_ML_PLAYERPARAMSIZE"))
            .unwrap();
        let file = crate::ml_player_params::file(pes_proto::Title::Pes2012).unwrap();
        assert_eq!(reply.num("file_size"), Some(file.file_size() as i64));
        assert_eq!(
            reply.num("uncompressed_file_size"),
            Some(file.uncompressed as i64)
        );
        assert_eq!(
            crate::ml_player_params::http_file(crate::ml_player_params::PATH_2012)
                .unwrap()
                .len(),
            file.file_size()
        );
    }

    #[test]
    fn a_command_this_handler_does_not_know_falls_through() {
        assert!(Pes2013MenuHandler::default()
            .answer(&request("CMD_GET_BLOCKLIST"))
            .is_none());
    }

    /// Read from the client, so it is a fact and not a preference: three n's.
    #[test]
    fn the_announcement_count_keeps_konamis_typo() {
        let reply = Pes2013MenuHandler::default()
            .answer(&request("CMD_GET_PRETOPINFOLIST"))
            .unwrap();
        assert_eq!(reply.num("annnounce_info_list_num"), Some(0));
    }

    #[test]
    fn the_lobby_greeting_is_the_deployments_to_write() {
        let handler = Pes2013MenuHandler {
            lobby: LobbyInfoFeed::new(LobbyInfo {
                title: "House".into(),
                intro: "Welcome".into(),
                info: "Be kind".into(),
            }),
            ..Default::default()
        };
        let reply = handler.answer(&request("CMD_GET_LOBBYINFO")).unwrap();
        assert_eq!(reply.text("title"), Some("House"));
        assert_eq!(reply.text("sentence_intro"), Some("Welcome"));
        assert_eq!(reply.text("sentence_info"), Some("Be kind"));
    }

    /// Every field this handler sends is one the client's own table lists for
    /// that command, and every field in that table is sent. The schema is the
    /// source, so the test reads it rather than repeating it.
    #[test]
    fn each_reply_matches_the_clients_own_field_table() {
        let schema = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/pes2013/reference/command-schema.txt"
        ));
        let handler = Pes2013MenuHandler::default();
        let (mut command, mut in_reply) = (String::new(), false);
        let mut expected: std::collections::BTreeMap<String, Vec<String>> = Default::default();
        for line in schema.lines() {
            if !line.starts_with(' ') && !line.is_empty() {
                command = line.trim().to_string();
                in_reply = false;
            } else if line.trim() == "reply:" {
                in_reply = true;
            } else if line.trim().starts_with("request") || line.trim().starts_with("reply (") {
                in_reply = false;
            } else if in_reply {
                if let Some(name) = line.split_whitespace().next() {
                    expected
                        .entry(command.clone())
                        .or_default()
                        .push(name.to_string());
                }
            }
        }
        for command in PES2013_MENU_COMMANDS {
            if ENVELOPE_IS_THE_ANSWER.contains(command) {
                assert!(
                    !expected.contains_key(*command),
                    "{command} has a reply block after all; it should be answered with its fields",
                );
                continue;
            }
            // The schema is the weaker source (fields placed by proximity in a
            // string pool); these were read from their reply readers instead,
            // and their notes cite them.
            if READ_FROM_THEIR_READERS.contains(command) {
                continue;
            }
            let want = expected
                .get(*command)
                .unwrap_or_else(|| panic!("{command} in schema"));
            let reply = handler.answer(&request(command)).unwrap();
            let sent: Vec<&str> = reply
                .iter()
                .map(|(k, _)| k)
                .filter(|k| ![envelope::MSG, envelope::RESULT, envelope::RQID].contains(k))
                .collect();
            for field in want {
                // A `record` field is a nested list whose wire key this project
                // has not read; the module note says why only its count goes.
                if field == "announce_basic_info" {
                    continue;
                }
                assert!(
                    sent.contains(&field.as_str()),
                    "{command} must send {field}"
                );
            }
        }
    }
}
