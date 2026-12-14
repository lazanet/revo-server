//! The menu and lobby context: session thresholds, blocks, and joining one.
//!
//! The third stage, and where a client ends up once it has an account. Two tags
//! reach one destination here: the client connects to the `MENU` server-list
//! entry and then tags requests `MENU` or `LOBBY` depending on the call site.
//! See [`crate::context`].
//!
//! ```text
//! CMD_LOGIN (svrtype "LOBBY")
//!   -> CMD_SET_CURRENTPLAYER   session ping and latency thresholds
//!   -> CMD_GET_BLOCKLIST       pick the least-full block
//!   -> CMD_JOIN_BLOCK          with NAT information
//!   -> CMD_GET_PLAYERINFO
//! ```
//!
//! # `CMD_SET_CURRENTPLAYER` is the best-known response in this era
//!
//! Twenty-six fields, **all read by name** in the decompile, which makes it the
//! only response in the generation where the full set is established. Most of it
//! is the connection-quality model: three tiers of ping and bandwidth thresholds
//! that the client uses to colour opponents green, yellow or red, plus the
//! peer-to-peer timeout and the checks it applies before letting a match start.
//!
//! The **names** are established. The **values** are a deployment's choice, the
//! same way a lobby's capacity is, so they are configuration with defaults here
//! rather than constants. Nothing establishes what Konami's own values were.
//!
//! # Blocks are lobbies
//!
//! What this era calls a block is what the fixed-binary era calls a lobby, and
//! what `pes_world` calls a lobby. The client fetches the list, picks the
//! least-full one itself, and joins it by index. So the server does not choose;
//! it reports occupancy and the client decides.
//!
//! `CMD_JOIN_BLOCK`'s response is **complete**: the decompile records the client
//! reading nothing from it but success or failure.

use pes_proto::KvMessage;

use pes_world::{Command, ConnId};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::service::{ContextHandler, ContextService, Fidelity};

/// Commands the menu and lobby context serves.
pub const MENU_COMMANDS: &[&str] = &[
    "CMD_LOGIN",
    // The top menu fetches both of these as soon as it is reached, and a
    // refusal stops the session. `CMD_GET_PRETOPINFOLIST` has no reply fields
    // this project can name yet, so it gets a bare acknowledgement; see
    // `docs/pes2017-command-schema.md` for why the extraction leaves some
    // replies blank.
    "CMD_GET_PRETOPINFOLIST",
    "CMD_GET_LASTLOGINMATCHESRESULT",
    // Sent once, right after CMD_SET_CURRENTPLAYER, before anything can be
    // searched for. **Observed** from a retail PES 2013: `ntl_nat_type`, plus
    // `host_addr` and `reflexive_addr`, each a nested record of
    // `address_family` and a hex `sa_data`. Refusing it stopped the client with
    // "An unexpected problem has occurred while communicating with the PES2013
    // server" before it ever reached a lobby.
    "CMD_SEND_IPANDPORT_NTL",
    // PES 2011's form of the same report (READ, message-table: `ex_ip`,
    // `ex_port`, `in_ip`, `in_port`, `nat`), sent once after
    // `CMD_SET_CURRENTPLAYER` (OBSERVED); a refusal ended the session with
    // "An error has occurred."
    "CMD_SEND_IPANDPORT",
    // The client sends this on the lobby socket as well as the gate's, every
    // few seconds, from the moment it logs in. The gate has always answered it;
    // this service refused it, and a retail PES 2013 got `ERR_REFUSED` to every
    // heartbeat it sent. It carries nothing back, so a bare acknowledgement is
    // the whole reply.
    "CMD_SEND_HEARTBEAT",
    // Asked once, right after CMD_SEND_IPANDPORT_NTL, and a refusal stops the
    // client dead with "An unexpected problem has occurred while communicating
    // with the PES2013 server" (observed). See `SERVER_ENV`.
    "CMD_GET_SERVER_ENV",
    "CMD_SET_CURRENTPLAYER",
    "CMD_GET_BLOCKLIST",
    "CMD_JOIN_BLOCK",
    "CMD_GET_PLAYERINFO",
    "CMD_GET_BLACKLIST",
    "CMD_GET_RANKING",
    // The list commands, each answered with four frames rather than one. See
    // `crate::lists` for why their frame names are a table.
    crate::lists::BLOCK_PLAYER_LIST.request,
    crate::lists::ROOM_MEMBER_LIST.request,
    crate::lists::ROOM_LIST.request,
    // Quick match. Answered twice, the second frame carrying the tolerances the
    // client widens its search by. See `QuickMatchTolerances`.
    QUICK_MATCH_START,
    // And the NTL commands the search itself runs on: this title enters through
    // CMD_START_QUICKMATCH_NTL and polls CMD_WATCH_MATCHING_CONDITION, which
    // are different names from the later generations'. See `crate::pairing`.
    crate::pairing::START_QUICKMATCH_NTL,
    crate::pairing::CANCEL_QUICKMATCH_NTL,
    crate::pairing::MATCHING_CONDITION,
];

/// The client asking to be matched with anybody.
pub const QUICK_MATCH_START: &str = "MSG_QUICK_REQ_MATCHING_START";
/// The frame carrying the search tolerances back.
pub const QUICK_MATCH_START_RES: &str = "MSG_QUICK_MATCHING_START_RES";

/// How far a quick match may relax its requirements, and how many times.
///
/// The client searches for an opponent within `ping` milliseconds and `band` of
/// bandwidth, and after each failed round widens the window by the matching
/// `Add` before trying again, up to the try count. So a deployment that wants
/// matches found faster on a thin population raises the additions, and one that
/// wants matches to play well keeps them low.
///
/// Every field and every value observed from a recorded session. The server
/// chooses them; nothing about the client requires these particular numbers, and
/// they are its defaults rather than a protocol constant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuickMatchTolerances {
    /// Rounds of widening before the search gives up.
    pub try_count: i64,
    /// Starting round-trip time allowed, in milliseconds.
    pub ping: i64,
    /// Added to `ping` after each failed round.
    pub ping_add: i64,
    /// Rounds of widening for the bandwidth window, counted separately from
    /// `try_count`. The recorded session carries the same number for both; they are
    /// two fields on the wire, so they stay two here.
    pub band_try_count: i64,
    pub band: i64,
    pub band_add: i64,
}

impl Default for QuickMatchTolerances {
    fn default() -> Self {
        Self {
            try_count: 3,
            ping: 100,
            ping_add: 50,
            band_try_count: 3,
            band: 128,
            band_add: 64,
        }
    }
}

impl QuickMatchTolerances {
    pub fn write_into(&self, out: &mut KvMessage) {
        out.set_num("tryCount", self.try_count);
        out.set_num("ping", self.ping);
        out.set_num("pingAdd", self.ping_add);
        out.set_num("bandTryCount", self.band_try_count);
        out.set_num("band", self.band);
        out.set_num("bandAdd", self.band_add);
    }
}

/// What the client is told about the server it just reached.
///
/// **The eight names are read from the client**, not from traffic: its own
/// field table for `CMD_GET_SERVER_ENV` (state machine `0x632050`) lists these
/// and nothing else. See `corpus/pes2013/reference/command-schema.txt`.
///
/// Which of them are read as text is read from the client the same way, and it
/// is the pair of `manner_warning_*` flags - the same two PES 2017 converts
/// with `strtol`, so this generation and that one agree on their type. See
/// `crate::pes2021_menu::SERVER_ENV_AS_TEXT`.
///
/// The values are this deployment's, because nothing establishes Konami's. They
/// are chosen permissive, on the same reasoning as [`SessionLimits`]: a server
/// that starts by refusing matches on latency nobody measured is worse than one
/// that lets them happen.
const SERVER_ENV: &[(&str, i64)] = &[
    // Chosen: community size caps, for a feature nothing here implements yet.
    ("commu_member_limited_max_num", 100),
    ("commu_topic_limited_max_num", 100),
    // Chosen: zero, meaning no completion rate is demanded of a player. These
    // gate on how often someone finishes a match; nothing records that yet, so
    // demanding a rate would refuse everybody.
    ("normalend_10_rate_level", 0),
    ("normalend_all_rate_level", 0),
    // Chosen: milliseconds, the same scale and the same permissive intent as
    // `SessionLimits`' own ping thresholds below.
    ("ntl_allow_rtt_avg", 300),
    ("ntl_allow_rtt_peak", 500),
];

/// The two `CMD_GET_SERVER_ENV` fields the client reads as text. See
/// [`SERVER_ENV`] for why, and for the values.
///
/// Zero for both: no warning is shown, because this server does not score
/// anyone's manners.
const SERVER_ENV_AS_TEXT: &[(&str, &str)] = &[
    ("manner_warning_at_login", "0"),
    ("manner_warning_at_result", "0"),
];

/// `CMD_GET_SERVER_ENV`'s fields as PES 2013 reads them. PES 2014's decoder
/// reads the same names (`corpus/pes2014/reference/command-schema.txt`), so its
/// reply is this one.
pub(crate) fn write_server_env_2013(reply: &mut KvMessage) {
    for (field, value) in SERVER_ENV {
        reply.set_num(field, *value);
    }
    for (field, value) in SERVER_ENV_AS_TEXT {
        reply.set_text(field, value);
    }
}

/// Field carrying the number of blocks.
pub const BLOCK_COUNT: &str = "count";
/// Field carrying the blocks themselves.
pub const BLOCK_LIST: &str = "bklist";

/// The connection-quality and session model the client is handed at login.
///
/// Every field name here is established: the decompile lists all twenty-six as
/// read by name from `CMD_SET_CURRENTPLAYER`'s response. The values are not, and
/// are a deployment's to choose.
///
/// The defaults are chosen to be permissive rather than to imitate Konami's,
/// which nobody recorded. A server that starts by refusing matches on latency
/// grounds is harder to diagnose than one that allows them, and an operator can
/// tighten these once real players are connecting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLimits {
    /// How many teams the player may use, and which.
    pub usable_team_size: u32,
    pub usable_team_ids: Vec<u32>,
    /// Inbox state, shown in the menu.
    pub mail_count: u32,
    pub new_mail: u32,
    /// Feature permissions. `probi` is the client's own abbreviation and is not
    /// expanded anywhere; from context these gate text chat, camera, voice and
    /// bandwidth reporting.
    pub chat_probi: u32,
    pub camera_probi: u32,
    pub voice_probi: u32,
    pub band_probi: u32,
    /// Ping and bandwidth thresholds for the three-tier connection indicator.
    pub green_ping: u32,
    pub green_band: u32,
    pub yellow_ping: u32,
    pub yellow_band: u32,
    pub red_ping: u32,
    pub red_band: u32,
    /// Delay applied per tier.
    pub green_delay: u32,
    pub yellow_delay: u32,
    pub red_delay: u32,
    /// How long the client waits on a peer-to-peer connection before giving up.
    pub p2p_timeout: u32,
    pub first_login: u32,
    pub lossframe_match: u32,
    /// Packet-loss thresholds, the third of each colour's triple beside ping
    /// and bandwidth. **Read by the client** at `0x550150` and never sent
    /// until now; the values are chosen, because nothing establishes Konami's.
    pub green_loss: u32,
    pub yellow_loss: u32,
    pub red_loss: u32,
    /// How many frames of input delay a match runs with, by player count, and
    /// the ceiling. Read as numbers by the same consumer. Chosen.
    pub delay_frame_2players: u32,
    pub delay_frame_4players: u32,
    pub max_input_delay_frames: u32,
    /// Protocol options, read into a string buffer. Chosen empty.
    pub proto_opt: String,
    pub avg_max_combination: u32,
    pub avg_total_combination: u32,
    pub invite_num: u32,
    /// Checks applied before a lobby match may start.
    pub check_lobbygame_ping_diff: u32,
    pub check_game_ping_max: u32,
    pub mcount10flg: u32,
}

impl Default for SessionLimits {
    fn default() -> Self {
        Self {
            usable_team_size: 0,
            usable_team_ids: Vec::new(),
            mail_count: 0,
            new_mail: 0,
            // Permissive: every feature on. A server that starts by disabling
            // chat is one whose operator has to work out why chat is disabled.
            chat_probi: 1,
            camera_probi: 1,
            voice_probi: 1,
            band_probi: 1,
            // Three tiers, in milliseconds and whatever unit the bandwidth
            // fields use, which is not recorded.
            green_ping: 100,
            green_band: 100,
            yellow_ping: 200,
            yellow_band: 50,
            red_ping: 400,
            red_band: 20,
            green_delay: 0,
            yellow_delay: 1,
            red_delay: 2,
            p2p_timeout: 40,
            first_login: 0,
            lossframe_match: 0,
            avg_max_combination: 0,
            avg_total_combination: 0,
            invite_num: 0,
            // Deliberately loose. Both are gates on starting a match, and a
            // server that refuses matches before anyone has played one is the
            // harder thing to debug.
            check_lobbygame_ping_diff: 1000,
            check_game_ping_max: 1000,
            mcount10flg: 0,
            // Chosen, and ordered like the ping and bandwidth triples above:
            // a little loss is green, a lot is red.
            green_loss: 1,
            yellow_loss: 5,
            red_loss: 10,
            // Chosen. Two frames for a one-on-one and three for a four-player
            // game is the shape this generation's netcode is described with;
            // nothing here establishes Konami's own numbers.
            delay_frame_2players: 2,
            delay_frame_4players: 3,
            max_input_delay_frames: 8,
            proto_opt: String::new(),
        }
    }
}

impl SessionLimits {
    /// PES 2013's limits: the defaults, with every team the client can pick.
    ///
    /// An empty `useable_team_id` leaves the client's usable-team list all
    /// 0xffff, and at kickoff the match object finds no valid team for a side
    /// and abandons the match (`0xb4a210` -> reason 11, "communications with
    /// other users have been lost"). The ids are the client's own team
    /// database, national teams, clubs, the Copa Libertadores add-on and the
    /// classics: `corpus/pes2013/reference/useable-team-ids.txt`, which says
    /// where each came from. What Konami sent is not observable.
    pub fn pes2013() -> Self {
        Self {
            usable_team_ids: pes2013_usable_teams(),
            ..Self::default()
        }
    }

    /// PES 2010's limits: the defaults, with every team its client lists.
    ///
    /// Without them a room match is abandoned at its setup: the setup reads
    /// each side's team (0xb73b20), finds none of the client's usable teams
    /// (0x766230), and posts 0x4000010 (0xb76573), which ends the scene with
    /// "An error has occurred." (READ; OBSERVED on two clients, 2026-10-08).
    /// The ids are the client's own: `corpus/pes2010/reference/useable-team-ids.txt`.
    pub fn pes2010() -> Self {
        Self {
            usable_team_ids: pes2010_usable_teams(),
            ..Self::default()
        }
    }

    /// PES 2011's limits: the defaults, with the teams of its own team
    /// database (`corpus/pes2011/reference/useable-team-ids.txt`, the last
    /// table of the install's `img/dt04.img` entry 0x21; that it is the
    /// usable set is INFERRED from PES 2010, where the same table was checked
    /// against the client's memory).
    pub fn pes2011() -> Self {
        Self {
            usable_team_ids: pes2011_usable_teams(),
            ..Self::default()
        }
    }

    /// PES 2012's limits: the defaults, with the teams of its own team
    /// database (`corpus/pes2012/reference/useable-team-ids.txt`, read from
    /// the install's `img/dt04.img`; which tables are usable is INFERRED from
    /// PES 2013's, not read from this client).
    pub fn pes2012() -> Self {
        Self {
            usable_team_ids: pes2012_usable_teams(),
            ..Self::default()
        }
    }

    /// Every scalar field, paired with its wire name.
    ///
    /// One list so the names appear exactly once in this crate and a test can
    /// check none went missing. Only what `FUN_00550150` reads: `first_login`,
    /// the two `avg_*_combination` and `mcount10flg` used to go out here and
    /// appear nowhere in it.
    fn scalars(&self) -> [(&'static str, i64); 22] {
        [
            // The list's own length, not a separately settable number: it
            // bounds the client's read loop, and the two disagreeing is a bug
            // the client shows as teams it cannot use.
            ("useable_team_size", self.usable_team_ids.len() as i64),
            ("mailcount", self.mail_count as i64),
            ("green_ping", self.green_ping as i64),
            ("green_band", self.green_band as i64),
            ("green_loss", self.green_loss as i64),
            ("yellow_ping", self.yellow_ping as i64),
            ("yellow_band", self.yellow_band as i64),
            ("yellow_loss", self.yellow_loss as i64),
            ("red_ping", self.red_ping as i64),
            ("red_band", self.red_band as i64),
            ("red_loss", self.red_loss as i64),
            ("green_delay", self.green_delay as i64),
            ("yellow_delay", self.yellow_delay as i64),
            ("red_delay", self.red_delay as i64),
            ("p2ptimeout", self.p2p_timeout as i64),
            ("lossframe_match", self.lossframe_match as i64),
            ("invite_num", self.invite_num as i64),
            (
                "check_lobbygame_ping_diff",
                self.check_lobbygame_ping_diff as i64,
            ),
            ("check_game_ping_max", self.check_game_ping_max as i64),
            // The peer-to-peer timing the client needs before it can bring a
            // match up. Read as type 4 by the consumer at `0x550150`, and never
            // sent until now.
            ("delay_frame_2players", self.delay_frame_2players as i64),
            ("delay_frame_4players", self.delay_frame_4players as i64),
            ("max_input_delay_frames", self.max_input_delay_frames as i64),
        ]
    }

    /// The fields the consumer reads as text, not as numbers.
    ///
    /// **Read from `FUN_00550150`**, which builds a descriptor per field with
    /// the type immediately after the name: these carry 9, the text code, while
    /// every other field here carries 4. A recorded session independently sends
    /// them as `"YES"`/`"NO"`, so two sources agree. This server sent them as
    /// numbers.
    fn texts(&self) -> [(&'static str, &'static str); 5] {
        fn yn(on: bool) -> &'static str {
            if on {
                "YES"
            } else {
                "NO"
            }
        }
        [
            ("newmail", yn(self.new_mail != 0)),
            ("chat_probi", yn(self.chat_probi != 0)),
            ("camera_probi", yn(self.camera_probi != 0)),
            ("voice_probi", yn(self.voice_probi != 0)),
            ("band_probi", yn(self.band_probi != 0)),
        ]
    }

    pub(crate) fn write_into(&self, reply: &mut KvMessage) {
        for (name, value) in self.scalars() {
            reply.set_num(name, value);
        }
        for (name, value) in self.texts() {
            reply.set_text(name, value);
        }
        // Also type 9. Chosen empty: the consumer reads it into a string buffer
        // and nothing here establishes what Konami put in it.
        reply.set_text("proto_opt", &self.proto_opt);
        // A list of bare numbers. The client reads it with `FUN_00ce5f80`,
        // which builds the path `useable_team_id[i]` (`FUN_00ce5e20`, joining
        // the literals `[` and `]` at `0x14d12f4` and `0x14d12f0`) and looks it
        // up in the parsed record - the index is the getter's, not the key's.
        // `useable_team_size` bounds that read loop at `0x54d680`.
        //
        // A list on the wire, never `name[i]=`. The client's record builder
        // (`FUN_00ce4610`) requires `=` after every key and gives up on the
        // whole message otherwise, so one `name[0]=` token loses every field,
        // `rqid` included, and the request it answers times out. The bracketed
        // spelling in the client's image is the *path* its getters build to
        // index into a list (`FUN_00ce5e20` concatenating `[` and `]`), not a
        // key it expects to find.
        let ids: Vec<i64> = self.usable_team_ids.iter().map(|id| *id as i64).collect();
        reply.set_num_array("useable_team_id", &ids);
    }
}

/// The team ids in `corpus/pes2013/reference/useable-team-ids.txt`, one per
/// line after its `#` header. At most 400: the client reads them into a
/// 400-entry stack buffer without checking the count (`0x54d680`).
pub fn pes2013_usable_teams() -> Vec<u32> {
    include_str!("../../../corpus/pes2013/reference/useable-team-ids.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.parse().ok())
        .take(400)
        .collect()
}

/// The team ids in `corpus/pes2011/reference/useable-team-ids.txt`. At most
/// 400, the size of the client's buffer (READ, reader 0x513680).
pub fn pes2011_usable_teams() -> Vec<u32> {
    include_str!("../../../corpus/pes2011/reference/useable-team-ids.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.parse().ok())
        .take(400)
        .collect()
}

/// The team ids in `corpus/pes2012/reference/useable-team-ids.txt`. At most
/// 400, the size of the client's list.
pub fn pes2012_usable_teams() -> Vec<u32> {
    include_str!("../../../corpus/pes2012/reference/useable-team-ids.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.parse().ok())
        .take(400)
        .collect()
}

/// The team ids in `corpus/pes2010/reference/useable-team-ids.txt`. At most
/// 400, the size of the client's list (0x7661f0).
pub fn pes2010_usable_teams() -> Vec<u32> {
    include_str!("../../../corpus/pes2010/reference/useable-team-ids.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.parse().ok())
        .take(400)
        .collect()
}

/// One block, which is what this era calls a lobby.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub name: String,
    pub players: u32,
    pub max_players: u32,
    /// The World lobby this block is, when a World is behind the list.
    ///
    /// Sent as `block_id`, and what the client sends back in `CMD_JOIN_BLOCK`
    /// (observed: a retail PES 2013 joins the first entry of a list as
    /// `block_id=0` when that entry said `block_id=0`). Without it the entry's
    /// position stands in, which is all a stateless deployment has.
    pub id: Option<i64>,
}

impl Block {
    pub fn new(name: &str, max_players: u32) -> Self {
        Self {
            name: name.to_string(),
            players: 0,
            max_players,
            id: None,
        }
    }

    /// One entry in a `bklist`.
    ///
    /// Here rather than inside the handler that answers `CMD_GET_BLOCKLIST`,
    /// because two paths build this list: the stateless handler and the World
    /// bridge. They drifted once already, and the bridge kept an earlier,
    /// disproven spelling for months after the handler was corrected. One
    /// builder is what stops that happening again.
    pub fn record(&self) -> KvMessage {
        let mut record = KvMessage::new();
        // `name`, not `svrname`. This project guessed the latter by analogy with
        // the server list and was wrong; the recorded session carries `name`.
        record.set_text("name", &self.name);
        record.set_num("player_num", self.players as i64);
        record.set_num("max_player_num", self.max_players as i64);
        record
    }

    /// The identifier the client reads beside the other three.
    ///
    /// Inferred, and more weakly than the rest of this list. `block_id` sits in
    /// the same string pool as `bklist[`, `name`, `player_num` and
    /// `max_player_num` in a dump of the running client, which is how the other
    /// three were confirmed, but unlike `].gameNum` it is not fused to the list
    /// literal, so the pool places it in the function and not in the list.
    ///
    /// The value is the entry's position, because that is what the client sends
    /// back: a captured `CMD_JOIN_BLOCK` names its block as `index=0`, and the
    /// zeroth entry is the one it had just been offered. No recorded session
    /// sends this field, so nothing else arbitrates it.
    fn block_id(index: usize) -> i64 {
        index as i64
    }

    pub fn with_players(mut self, players: u32) -> Self {
        self.players = players;
        self
    }
}

/// The menu and lobby context.
pub type MenuProfile = ContextService<MenuHandler>;

/// The menu and the rooms it leads into, on one connection.
///
/// What a deployment actually binds. The two `svrtype` tags reach one
/// destination, so a client works through the menu's commands and the room's on
/// the same socket. See [`crate::service::Chain`].
pub type LobbyProfile = ContextService<
    crate::service::Chain<
        crate::pes2010::weekly::WeeklyDates,
        crate::service::Chain<
            crate::pes2013_commu::Pes2013Commu,
            crate::service::Chain<
                crate::pes2013_ml::Pes2013MlHandler,
                crate::service::Chain<
                    crate::pes2013_teamrank::Pes2013TeamRank,
                    crate::service::Chain<
                        crate::pes2013_compe::Pes2013Compe,
                        crate::service::Chain<
                            crate::pes2013_session::Pes2013Session,
                            crate::service::Chain<
                                crate::bridge::WorldBridge,
                                crate::service::Chain<
                                    crate::pes2013_player::Pes2013PlayerHandler,
                                    crate::service::Chain<
                                        crate::pes2013_settings::Pes2013Settings,
                                        crate::service::Chain<
                                            crate::pes2013_menu::Pes2013MenuHandler,
                                            crate::service::Chain<
                                                MenuHandler,
                                                crate::service::Chain<
                                                    crate::room::RoomHandler,
                                                    crate::catalog::CatalogHandler,
                                                >,
                                            >,
                                        >,
                                    >,
                                >,
                            >,
                        >,
                    >,
                >,
            >,
        >,
    >,
>;

impl LobbyProfile {
    /// The whole lobby service: the World bridge, the menu, the rooms, and the
    /// catalog behind all three.
    ///
    /// Order is the design. The bridge goes first so a command that reaches real
    /// shared state is routed there rather than answered from configuration by
    /// one of the handlers behind it. The catalog goes last so a command nobody
    /// claimed still gets a defined answer instead of a bare refusal. See
    /// [`crate::bridge`] and [`crate::catalog`].
    pub fn menu_and_rooms(title: pes_proto::Title, menu: MenuHandler) -> Self {
        Self::menu_and_rooms_with_profiles(title, menu, None)
    }

    /// The same chain, reading the account's profiles from a store.
    ///
    /// Without a store a login can only report a profile invented from the
    /// login name, and a player the client created on an earlier connection is
    /// not in that list. See [`crate::bridge::ProfileStore`].
    pub fn menu_and_rooms_with_profiles(
        title: pes_proto::Title,
        menu: MenuHandler,
        profiles: Option<std::sync::Arc<dyn crate::bridge::ProfileStore>>,
    ) -> Self {
        let bridge = crate::bridge::WorldBridge::default();
        // PES 2010 to PES 2013 log in with the handshake and never send
        // `CMD_LOGIN`, so the bridge must not answer the login for them.
        let bridge = if handshake_login(title) {
            bridge.with_handshake_login()
        } else {
            bridge
        };
        let bridge = if watch_list_dialect(title) {
            let bridge = bridge.with_list_watches().with_match_records();
            let bridge = match title {
                pes_proto::Title::Pes2011 => bridge.with_pes2011(),
                pes_proto::Title::Pes2012 => bridge.with_pes2012(),
                _ => bridge,
            };
            match title {
                pes_proto::Title::Pes2011 => bridge.with_session_limits(SessionLimits::pes2011()),
                pes_proto::Title::Pes2012 => bridge.with_session_limits(SessionLimits::pes2012()),
                _ => bridge,
            }
        } else if title == pes_proto::Title::Pes2010 {
            bridge.with_pes2010()
        } else {
            bridge
        };
        let menu = if watch_list_dialect(title) && menu.limits.usable_team_ids.is_empty() {
            menu.with_limits(match title {
                pes_proto::Title::Pes2011 => SessionLimits::pes2011(),
                pes_proto::Title::Pes2012 => SessionLimits::pes2012(),
                _ => SessionLimits::pes2013(),
            })
        } else if title == pes_proto::Title::Pes2010 && menu.limits.usable_team_ids.is_empty() {
            menu.with_limits(SessionLimits::pes2010())
        } else {
            menu
        };
        let bridge = match profiles.clone() {
            Some(store) => bridge.with_profiles(store),
            None => bridge,
        };
        // One record per connection: the catalog writes it when the handshake
        // arrives, the bridge reads it when it answers later on the same
        // connection. This whole chain is built per connection, so the record
        // is scoped to one client by construction.
        let versions: crate::handshake::SharedVersions = Default::default();
        let bridge = bridge.with_versions(versions.clone());
        Self::chain(title, menu, bridge, profiles, Some(versions))
    }

    fn chain(
        title: pes_proto::Title,
        menu: MenuHandler,
        bridge: crate::bridge::WorldBridge,
        profiles: Option<std::sync::Arc<dyn crate::bridge::ProfileStore>>,
        versions: Option<crate::handshake::SharedVersions>,
    ) -> Self {
        // The catalog routes this era's login only when there is a World to
        // route it to, so it is told the same thing the bridge was built with.
        let world = bridge.routes_to_world();
        let (queue, player_profiles) = (menu.queue.clone(), menu.player_profiles.clone());
        let player_settings = menu.player_settings.clone();
        let lobby = menu.lobby.clone();
        let konami = menu.konami.clone();
        // The quick-match filters, player profiles and queue tickets the PES
        // 2013 handlers keep belong to whoever this connection selected, which
        // only the bridge can learn; they share this to find out.
        let own = crate::bridge::OwnConnection::default();
        let menu = if watch_list_dialect(title) {
            menu.with_own_player(crate::bridge::OwnPlayer::Selected(own.clone()))
        } else {
            menu
        };
        let bridge = match &konami {
            Some(logins) => bridge.with_konami_logins(logins.clone()),
            None => bridge,
        };
        let tail = crate::service::Chain::new(
            menu,
            crate::service::Chain::new(crate::room::RoomHandler::default(), {
                let catalog = crate::catalog::CatalogHandler::for_context(Context::Lobby);
                let catalog = if world { catalog.with_world() } else { catalog };
                // What each PES 2013 reply is read for, so an acknowledgement
                // whose readers read `result` alone is reported complete.
                let catalog = if title == pes_proto::Title::Pes2013 {
                    catalog.with_schema(title)
                } else {
                    catalog
                };
                // This era logs in with the handshake, which the catalog owns,
                // so the store has to reach it too and not only the bridge.
                let catalog = match profiles {
                    Some(store) => catalog.with_profiles(store),
                    None => catalog,
                };
                let catalog = match konami {
                    Some(logins) => catalog.with_konami_logins(logins),
                    None => catalog,
                };
                match versions {
                    Some(v) => catalog.with_versions(v),
                    None => catalog,
                }
            }),
        );
        // The PES 2013 generation's own replies, ahead of the generic menu for
        // the same reason `crate::pes2021` puts its handler ahead of it: that
        // one is shared with two later titles, and these field tables were read
        // out of this generation's binary. See `crate::pes2013_menu`.
        let bridge = bridge
            .with_connection(own.clone())
            .with_player_profiles(player_profiles.clone());
        let bridge = if handshake_login(title) {
            bridge.with_ml_clubs(player_settings.clone())
        } else {
            bridge
        };
        let pes2013 = if handshake_login(title) {
            crate::pes2013_menu::Pes2013MenuHandler::default()
        } else {
            crate::pes2013_menu::Pes2013MenuHandler::disabled()
        }
        .with_match_queue(queue)
        .with_player_profiles(player_profiles)
        .with_connection(own.clone())
        .with_lobby_feed(lobby);
        let pes2013 = if title == pes_proto::Title::Pes2011 {
            pes2013.with_quickmatch_fields(&crate::matchmaking::PES2011_QUICKMATCH_FIELDS)
        } else {
            pes2013
        };
        // A player's own records, kept for whoever this connection selected,
        // which is why it shares the bridge's view of the connection too.
        let settings = if handshake_login(title) {
            crate::pes2013_settings::Pes2013Settings::enabled(player_settings.clone(), own.clone())
        } else {
            crate::pes2013_settings::Pes2013Settings::disabled()
        };
        // Master League sits in front of the bridge, not for its commands
        // (the bridge claims none of them) but to see each match result on its
        // way to the bridge's renderer: that is how an ML match reaches the
        // club's record. See `crate::pes2013_ml`.
        let (player, ml) = if handshake_login(title) {
            (
                crate::pes2013_player::Pes2013PlayerHandler::enabled(),
                crate::pes2013_ml::Pes2013MlHandler::enabled(player_settings.clone())
                    .with_connection(own.clone())
                    .for_title(title),
            )
        } else {
            (Default::default(), Default::default())
        };
        // In front of the bridge, so the community commands whose replies
        // were read from this title's client reach the World through it. See
        // `crate::pes2013_commu`.
        // Team-rank matching pairs rooms in the World, so it needs one. See
        // `crate::pes2013_teamrank`.
        let teamrank = if world && title == pes_proto::Title::Pes2013 {
            crate::pes2013_teamrank::Pes2013TeamRank::enabled(player_settings.clone())
        } else {
            crate::pes2013_teamrank::Pes2013TeamRank::disabled()
        };
        // Competitions are played in the World, ahead of the fallback in
        // `crate::pes2013_player` that answers entry without one. See
        // `crate::pes2013_compe`.
        let compe = if world {
            crate::pes2013_compe::Pes2013Compe::enabled_for(title)
        } else {
            crate::pes2013_compe::Pes2013Compe::disabled()
        };
        // Session rooms are the World's, ahead of the bridge, which routes
        // the room path's CMD_ENTRY_GAME and CMD_LEAVE_ROOM a session also
        // sends. See `crate::pes2013_session`.
        let session = if world && title == pes_proto::Title::Pes2013 {
            crate::pes2013_session::Pes2013Session::enabled(player_settings.clone())
        } else {
            crate::pes2013_session::Pes2013Session::disabled()
        };
        let commu = if world {
            crate::pes2013_commu::Pes2013Commu::enabled_for(title, player_settings.clone())
                .with_connection(own.clone())
        } else {
            crate::pes2013_commu::Pes2013Commu::disabled()
        };
        // PES 2010's weekly ranking periods. See `crate::pes2010::weekly`.
        let weekly = if title == pes_proto::Title::Pes2010 {
            crate::pes2010::weekly::WeeklyDates::enabled()
        } else {
            Default::default()
        };
        Self::bind(
            title,
            crate::service::Chain::new(
                weekly,
                crate::service::Chain::new(
                    commu,
                    crate::service::Chain::new(
                        ml,
                        crate::service::Chain::new(
                            teamrank,
                            crate::service::Chain::new(
                                compe,
                                crate::service::Chain::new(
                                    session,
                                    crate::service::Chain::new(
                                        bridge,
                                        crate::service::Chain::new(
                                            player,
                                            crate::service::Chain::new(
                                                settings,
                                                crate::service::Chain::new(pes2013, tail),
                                            ),
                                        ),
                                    ),
                                ),
                            ),
                        ),
                    ),
                ),
            ),
        )
    }

    /// The lobby service with no World behind it.
    ///
    /// Answers from configuration only, which is what a deployment serving the
    /// gate and nothing else wants. Stateless, so it scales across cores.
    pub fn stateless(title: pes_proto::Title, menu: MenuHandler) -> Self {
        Self::chain(
            title,
            menu,
            crate::bridge::WorldBridge::disabled(),
            None,
            None,
        )
    }
}

/// What `CMD_GET_LASTLOGINMATCHESRESULT` answers with.
///
/// **Observed** in the client's decoder, which fetches every one of these
/// through a numeric reader; a value sent as text would leave the client with
/// nothing. In the order the decoder reads them, which costs nothing and makes
/// the reply diffable against the extracted schema by eye.
pub(crate) const LAST_LOGIN_MATCHES_FIELDS: [&str; 10] = [
    "match_before",
    "win_before",
    "draw_before",
    "lose_before",
    "lost_before",
    "score_before",
    "rank_before",
    "rank_after",
    "rating_before",
    "rating_after",
];

/// Whether this title asks for its lists with the `CMD_REQWATCHL_*` commands
/// and `CMD_WATCH_*` pushes, which PES 2013 does (observed) and PES 2011's
/// client vocabulary shares (READ, `corpus/pes2011/reference/message-table.txt`:
/// `CMD_REQWATCHL_ROOMLIST`, `CMD_REQWATCHL_BLOCKPLAYERLIST`, `CMD_JOIN_BLOCK`
/// with `block_id`). PES 2010 does not.
pub(crate) fn watch_list_dialect(title: pes_proto::Title) -> bool {
    matches!(
        title,
        pes_proto::Title::Pes2011 | pes_proto::Title::Pes2012 | pes_proto::Title::Pes2013
    )
}

/// Whether this title authenticates with the handshake instead of `CMD_LOGIN`.
///
/// **Observed** for PES 2013, whose retail client sends `MSG_REQCCODE` and
/// `MSG_REQAUTH` and no `CMD_LOGIN` at all. The three titles before it speak the
/// same dialect; PES 2017 and PES 2021 send `CMD_LOGIN`.
pub(crate) fn handshake_login(title: pes_proto::Title) -> bool {
    use pes_proto::Title::*;
    matches!(title, Pes2010 | Pes2011 | Pes2012 | Pes2013)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuHandler {
    limits: SessionLimits,
    blocks: Vec<Block>,
    /// What `CMD_GET_PLAYERINFO` reports.
    ///
    /// The same command the account context answers, and the client sends it on
    /// both. The recorded session carries it identically on each, so this holds
    /// the same type rather than a menu-flavoured copy of it. `None` reports a brand-new
    /// player, which is what a deployment with nothing to look up can say.
    player: Option<crate::playerinfo::PlayerInfo>,
    /// Everyone in the block, for `MSG_REQBLOCKPLAYERLIST`.
    block_players: Vec<crate::lists::BlockPlayer>,
    /// Everyone in the room, for `MSG_REQRMEMBERLIST`.
    room_members: Vec<crate::lists::RoomMember>,
    /// The block's rooms, for `MSG_REQROOMLIST`.
    rooms: Vec<crate::roomlist::RoomRecord>,
    /// How far a quick match may widen its search.
    quick_match: QuickMatchTolerances,
    /// Everyone searching for a quick match, shared with every other connection
    /// so two players on two sockets can be paired with each other.
    queue: crate::matchmaking::MatchQueue,
    /// Saved PES 2013 player profiles, handed on to the handlers that keep and
    /// render them when the chain is built. See [`crate::player_profile`].
    player_profiles: crate::player_profile::PlayerProfiles,
    /// A player's other records (nicknames, game plans, the avatar), handed on
    /// to the handler that keeps them. See [`crate::player_settings`].
    player_settings: crate::player_settings::PlayerSettings,
    /// The 2010-2013 lobby's greeting, handed on to
    /// [`crate::pes2013_menu::Pes2013MenuHandler`]. Shared and live for the
    /// same reason `player_settings` is shared: an operator's edit has to
    /// reach every connection, not just the next one built.
    lobby: crate::pes2013_menu::LobbyInfoFeed,
    /// What the handshake titles' logins are checked against, handed on to
    /// the bridge and the catalog when the chain is built. See
    /// [`crate::konami_login`].
    konami: Option<crate::konami_login::KonamiLogins>,
    /// Whose queue ticket this connection's quick-match commands act on. See
    /// [`MenuHandler::with_own_player`].
    own: Option<crate::bridge::OwnPlayer>,
    /// `CMD_CHECK_CHEAT`'s allowlist. Off (accepts everything) unless a
    /// deployment configures one. See [`crate::cheat`].
    cheat: crate::cheat::CheatPolicy,
    /// The gate's information commands, answered on this service too.
    ///
    /// READ and OBSERVED for PES 2014 (`docs/pes2014-bringup.md`): after the
    /// gate sequence the client opens the server list's `MENU` entry and sends
    /// `CMD_GET_URLLIST` (tagged `GATE`) and `CMD_GET_GLOBALINFOTITLELIST`
    /// (tagged `MENU`) there, and a service that answers neither leaves the top
    /// menu's information fetch without a reply. `None` for every other title.
    gate_info: Option<crate::gate::GateHandler>,
}

/// The gate commands a PES 2014 client sends to the menu service.
///
/// OBSERVED: the two the client sent on its second connection. The version and
/// time commands are included because the same fetch code sits behind both
/// connections (INFERRED), and answering one that never comes costs nothing.
pub const MENU_GATE_COMMANDS: &[&str] = &[
    "CMD_GET_URLLIST",
    "CMD_GET_GLOBALINFOTITLELIST",
    "CMD_GET_SVRVERSION",
    "CMD_GET_SVRTIME",
];

impl MenuProfile {
    pub fn new(title: pes_proto::Title) -> Self {
        Self::bind(title, MenuHandler::default())
    }
}

impl MenuHandler {
    /// Answer the gate's information commands on this service as well. See
    /// [`MENU_GATE_COMMANDS`].
    pub fn with_gate_info(mut self, gate: Option<crate::gate::GateHandler>) -> Self {
        self.gate_info = gate;
        self
    }

    pub fn with_limits(mut self, limits: SessionLimits) -> Self {
        self.limits = limits;
        self
    }

    /// The blocks this deployment offers. The client picks the least-full one.
    pub fn with_blocks(mut self, blocks: Vec<Block>) -> Self {
        self.blocks = blocks;
        self
    }

    /// `CMD_CHECK_CHEAT`'s allowlist. See [`crate::cheat::CheatPolicy`].
    pub fn with_cheat_policy(mut self, cheat: crate::cheat::CheatPolicy) -> Self {
        self.cheat = cheat;
        self
    }

    /// The block this connection is standing in, for `MSG_REQBLOCKPLAYERLIST`.
    ///
    /// Empty reports an empty block, which is a real answer and not a stub: the
    /// list still goes out with a zero count between its markers. Filling it is
    /// the World's job, and this is where that arrives.
    pub fn with_block_players(mut self, players: Vec<crate::lists::BlockPlayer>) -> Self {
        self.block_players = players;
        self
    }

    /// The room this connection is in, for `MSG_REQRMEMBERLIST`. Same seam as
    /// [`Self::with_block_players`].
    pub fn with_room_members(mut self, members: Vec<crate::lists::RoomMember>) -> Self {
        self.room_members = members;
        self
    }

    /// The rooms in this block, for `MSG_REQROOMLIST`. Same seam again.
    pub fn with_rooms(mut self, rooms: Vec<crate::roomlist::RoomRecord>) -> Self {
        self.rooms = rooms;
        self
    }

    /// Act for this connection's own player in the quick-match queue, whatever
    /// `pid` a request names. Without it the request's `pid` is trusted,
    /// which only a bare handler in a test, and PES 2010 to 2012 (whose
    /// selection the bridge does not record), still get.
    pub fn with_own_player(mut self, own: crate::bridge::OwnPlayer) -> Self {
        self.own = Some(own);
        self
    }

    /// The player a quick-match request acts for.
    fn queue_player(&self, request: &KvMessage) -> Option<i64> {
        match &self.own {
            Some(own) => own.pid(),
            None => request.num("pid").or_else(|| request.num("my_pid")),
        }
    }

    /// Check this service's logins against the Konami ID check before them.
    /// Without it every login succeeds; see [`crate::konami_login`].
    pub fn with_konami_logins(mut self, logins: crate::konami_login::KonamiLogins) -> Self {
        self.konami = Some(logins);
        self
    }

    /// Share one queue across connections. Without this each connection pairs
    /// only against itself, which never matches anyone.
    pub fn with_match_queue(mut self, queue: crate::matchmaking::MatchQueue) -> Self {
        self.queue = queue;
        self
    }

    /// Share saved player profiles across connections, and with the copy of
    /// the chain that renders the World's replies.
    pub fn with_player_profiles(mut self, store: crate::player_profile::PlayerProfiles) -> Self {
        self.player_profiles = store;
        self
    }

    /// Share a player's own records across connections. See
    /// [`crate::player_settings`].
    pub fn with_player_settings(mut self, store: crate::player_settings::PlayerSettings) -> Self {
        self.player_settings = store;
        self
    }

    /// Share a live lobby greeting across connections. See
    /// [`crate::pes2013_menu::LobbyInfoFeed`].
    pub fn with_lobby_feed(mut self, feed: crate::pes2013_menu::LobbyInfoFeed) -> Self {
        self.lobby = feed;
        self
    }

    pub fn with_quick_match(mut self, tolerances: QuickMatchTolerances) -> Self {
        self.quick_match = tolerances;
        self
    }

    /// Report this player from `CMD_GET_PLAYERINFO`.
    ///
    /// The same seam `crate::account::AccountHandler::players` is on the other
    /// context. Neither is fed from the World yet; both name where it goes.
    pub fn with_player(mut self, player: crate::playerinfo::PlayerInfo) -> Self {
        self.player = Some(player);
        self
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// `CMD_GET_BLOCKLIST`, whose entries are indexed keys and not a nested
    /// literal.
    ///
    /// **Read from the client's own key builder**, in a dump of the running
    /// process: it concatenates the literal `bklist[`, the loop counter, and the
    /// literal `].`, then appends the field name, with `count` and `player_num`
    /// sitting beside those two in the same block of strings. So the keys are
    /// `bklist[0].name` and its siblings, and a nested `bklist=[{...}]` is a
    /// name this client never looks up.
    ///
    /// Both spellings exist in this protocol and neither is the rule. `svrlist`
    /// and `ulist` are nested, verified against a recorded session; these are
    /// indexed. Which one a list uses has to be read per list, and the image
    /// says which to expect: a name that appears only as `<name>[` is built with
    /// an index, and one with a bare literal can be read whole.
    fn answer_blocklist(&self, request: &KvMessage) -> KvMessage {
        let mut reply = envelope::reply_to(request, ResultCode::NoErr);
        write_block_list(&mut reply, &self.blocks);
        reply
    }
}

/// Write a block list into a reply, as the nested list the client parses.
///
/// The stateless handler and the world bridge both answer `CMD_GET_BLOCKLIST`,
/// and the last correction to this spelling was applied to one of them. They
/// call this instead of each writing the keys, so the next correction cannot
/// land in one path only.
///
/// `bklist[` in the client's image is the path prefix its getters build to
/// index into this list. It was once read as proof of `bklist[i].field=` keys
/// on the wire, which the client's record builder rejects outright.
pub(crate) fn write_block_list(reply: &mut KvMessage, blocks: &[Block]) {
    reply.set_num(BLOCK_COUNT, blocks.len() as i64);
    let entries = blocks
        .iter()
        .enumerate()
        .map(|(i, block)| {
            let mut entry = block.record();
            entry.set_num("block_id", block.id.unwrap_or_else(|| Block::block_id(i)));
            entry
        })
        .collect();
    reply.set_list(BLOCK_LIST, entries);
}

impl ContextHandler for MenuHandler {
    fn context(&self) -> Context {
        Context::Menu
    }

    /// With the gate's information commands attached, a request tagged `GATE`
    /// has arrived where it belongs.
    fn serves(&self, context: Context) -> bool {
        context == Context::Menu || (self.gate_info.is_some() && context == Context::Gate)
    }

    fn commands(&self) -> &'static [&'static str] {
        MENU_COMMANDS
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        if self.gate_info.is_some() && MENU_GATE_COMMANDS.contains(&command) {
            return self.gate_info.as_ref().and_then(|g| g.fidelity(command));
        }
        match command {
            // Twenty-six fields, all read by name, and all sent.
            "CMD_SET_CURRENTPLAYER" => Some(Fidelity::Full),
            // The client reads nothing but success or failure.
            "CMD_JOIN_BLOCK" => Some(Fidelity::Complete),
            // PES 2013's job (0x66d480, slot 5 0x589860) reads `result` alone;
            // the allowlist decides it.
            "CMD_CHECK_CHEAT" => Some(Fidelity::Complete),
            // Two of its three per-block fields are known and the third is a
            // guess, so this is not settled however useful it is.
            "CMD_GET_BLOCKLIST" => Some(Fidelity::Partial),
            "CMD_LOGIN" => Some(Fidelity::Full),
            // All eight names read from the client and all eight sent. The
            // values are a deployment's choice, which is not a gap in the shape.
            "CMD_GET_SERVER_ENV" => Some(Fidelity::Full),
            // Every field observed and sent. See `crate::playerinfo`.
            "CMD_GET_PLAYERINFO" => Some(Fidelity::Full),
            // Four frames, every name and every entry field observed. What is
            // missing is who is in the block or the room, which is state and not
            // protocol. See `crate::lists`.
            other if crate::lists::list_for(other).is_some() => Some(Fidelity::Full),
            // Both frames and all six tolerances observed. The values are this
            // deployment's choice; the shape is settled.
            QUICK_MATCH_START => Some(Fidelity::Full),
            other if MENU_COMMANDS.contains(&other) => Some(Fidelity::Partial),
            _ => None,
        }
    }

    /// The start, data and end frames of a list command.
    ///
    /// The acknowledgement is what `answer` returned; these are the three that
    /// follow it. See `crate::lists`.
    fn follow_up(&self, request: &KvMessage, _reply: &KvMessage) -> Vec<KvMessage> {
        let Some(command) = request.command() else {
            return Vec::new();
        };
        if command == QUICK_MATCH_START {
            let mut frame = envelope::reply_to(request, ResultCode::NoErr);
            frame.set_text(envelope::MSG, QUICK_MATCH_START_RES);
            self.quick_match.write_into(&mut frame);
            return vec![frame];
        }
        let Some(list) = crate::lists::list_for(command) else {
            return Vec::new();
        };
        let entries = if list == crate::lists::BLOCK_PLAYER_LIST {
            self.block_players
                .iter()
                .map(crate::lists::BlockPlayer::record)
                .collect()
        } else if list == crate::lists::ROOM_MEMBER_LIST {
            self.room_members
                .iter()
                .map(crate::lists::RoomMember::record)
                .collect()
        } else {
            self.rooms
                .iter()
                .map(crate::roomlist::RoomRecord::record)
                .collect()
        };
        list.frames(request, entries)
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        if MENU_GATE_COMMANDS.contains(&command) {
            if let Some(gate) = &self.gate_info {
                return gate.answer(request);
            }
        }
        match command {
            "CMD_SET_CURRENTPLAYER" => {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                self.limits.write_into(&mut reply);
                Some(reply)
            }
            // PES 2013's quick match, which is a different door from the later
            // generations': they enter through CMD_START_MATCHING and this
            // title through CMD_START_QUICKMATCH_NTL. The queue behind it is
            // the same one, because the pairing rules do not differ.
            crate::pairing::START_QUICKMATCH_NTL => {
                if let Some(pid) = self.queue_player(request) {
                    if let Some(pairing) = self.queue.join(pid, Default::default()) {
                        tracing::info!(
                            home = pairing.home.pid,
                            away = pairing.away.pid,
                            "quick match paired; each half is collected by its own {} poll",
                            crate::pairing::MATCHING_CONDITION,
                        );
                    }
                }
                Some(envelope::reply_to(request, ResultCode::NoErr))
            }
            // What the top menu shows about the player's last session.
            //
            // The ten names and their types are **read from the client's own
            // decoder** in a memory dump: each is fetched through one of the
            // numeric readers, so each must arrive as a number and not as text.
            // See `corpus/pes2013/reference/command-schema-from-dump.txt`.
            //
            // Every value zero, which is what a player with no recorded history
            // has, for a service with no World behind it. With one, PES 2013's
            // bridge answers from the player's record first; see
            // `crate::match_records`.
            "CMD_GET_LASTLOGINMATCHESRESULT" => {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                for field in LAST_LOGIN_MATCHES_FIELDS {
                    reply.set_num(field, 0);
                }
                Some(reply)
            }
            // What kind of NAT this player is behind, told to the server before
            // it searches. PES 2013 sends no `pid` here, unlike PES 2021, so
            // the record is keyed by the connection's own player when this
            // handler knows it. Otherwise the value is acknowledged and logged
            // rather than silently dropped, because the relay decision this era
            // needs will be made from it.
            "CMD_SEND_IPANDPORT_NTL" | "CMD_SEND_IPANDPORT" => {
                if let (Some(pid), Some(nat)) =
                    (self.queue_player(request), request.num("ntl_nat_type"))
                {
                    self.queue.note_nat_type(pid, nat);
                } else if let Some(nat) = request.num("ntl_nat_type") {
                    tracing::info!(
                        nat_type = nat,
                        "NAT type reported without a player id; not recorded",
                    );
                }
                Some(envelope::reply_to(request, ResultCode::NoErr))
            }
            crate::pairing::CANCEL_QUICKMATCH_NTL => {
                if let Some(pid) = self.queue_player(request) {
                    self.queue.leave(pid);
                }
                Some(envelope::reply_to(request, ResultCode::NoErr))
            }
            // The poll a searching client repeats, answered with `result` alone
            // until someone is waiting for them.
            crate::pairing::MATCHING_CONDITION => {
                let pid = self.queue_player(request);
                let paired = pid.and_then(|pid| self.queue.collect_pairing(pid).map(|p| (p, pid)));
                Some(match paired {
                    Some((pairing, pid)) => {
                        let mut reply = pairing.announce_2013(pid);
                        reply.set_num(envelope::RQID, request.num("rqid").unwrap_or(0));
                        reply
                    }
                    // Still searching. The four bounds the client's reply
                    // parser names for this command - `manner_less`,
                    // `manner_more`, `rating_abs`, `team_power_abs` - are read
                    // through its nested readers, so they belong inside the
                    // `member` record of the paired announcement and not at the
                    // top of this poll's answer. Sending them flat was caught by
                    // `no_pes2013_reply_contradicts_the_clients_own_field_types`.
                    None => envelope::reply_to(request, ResultCode::NoErr),
                })
            }
            // The thresholds and caps the client applies for the rest of the
            // session. See `SERVER_ENV`.
            "CMD_GET_SERVER_ENV" => {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                write_server_env_2013(&mut reply);
                Some(reply)
            }
            "CMD_GET_BLOCKLIST" => Some(self.answer_blocklist(request)),
            "CMD_GET_PLAYERINFO" => {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                self.player
                    .clone()
                    .unwrap_or_default()
                    .write_into(&mut reply);
                Some(reply)
            }
            "CMD_LOGIN" => {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                reply.set_num(crate::account::ACCOUNT_FIRST_LOGIN, 0);
                Some(reply)
            }
            // See `crate::cheat`: off by default, an allowlist of accepted
            // (entry_check_sum, param_check_sum) pairs.
            "CMD_CHECK_CHEAT" => {
                let entry = request.text("entry_check_sum").unwrap_or_default();
                let param = request.text("param_check_sum").unwrap_or_default();
                let result = if self.cheat.accepts(entry, param) {
                    ResultCode::NoErr
                } else {
                    ResultCode::ParamCheckFailed
                };
                Some(envelope::reply_to(request, result))
            }
            other if MENU_COMMANDS.contains(&other) => {
                Some(envelope::reply_to(request, ResultCode::NoErr))
            }
            _ => None,
        }
    }

    /// `CMD_CHECK_CHEAT` is answered above from the allowlist alone, on this
    /// connection's own request; this is the copy the World keeps so a later
    /// pairing or room match can compare it against an actual opponent's. See
    /// `Command::ReportChecksums` and `World::set_checksum_comparison`.
    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if request.command()? != "CMD_CHECK_CHEAT" {
            return None;
        }
        let entry = request.text("entry_check_sum").unwrap_or_default();
        let param = request.text("param_check_sum").unwrap_or_default();
        let deviation = self.cheat.deviation(entry, param);
        if let Some(detail) = &deviation {
            let pid = request.num("pid").unwrap_or(0);
            crate::client_error::report("CMD_CHECK_CHEAT", "INTEGRITY", conn.0, pid, detail);
        }
        Some(Command::ReportChecksums {
            conn,
            entry_check_sum: entry.to_string(),
            param_check_sum: param.to_string(),
            dlc_version: request.text("dlc_version").unwrap_or_default().to_string(),
            ranked_barred: deviation.is_some() && self.cheat.refuses_ranked(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, 9);
        m.set_text(envelope::MSG, command);
        m.set_text(envelope::SVRTYPE, Context::Menu.svrtype());
        m
    }

    /// The whole point of this context. Twenty-six field names are established;
    /// if one goes missing here, a client reads a default it was not given.
    #[test]
    fn set_currentplayer_carries_every_field_its_consumer_reads() {
        let handler = MenuHandler::default().with_limits(SessionLimits {
            usable_team_ids: vec![1, 2],
            ..Default::default()
        });
        let reply = handler.answer(&request("CMD_SET_CURRENTPLAYER")).unwrap();

        // Read from `FUN_00550150`, which builds a descriptor per field with
        // the type code after the name: 4 for a number, 9 for text.
        let numbers = [
            "useable_team_size",
            "mailcount",
            "green_ping",
            "green_band",
            "green_loss",
            "yellow_ping",
            "yellow_band",
            "yellow_loss",
            "red_ping",
            "red_band",
            "red_loss",
            "green_delay",
            "yellow_delay",
            "red_delay",
            "p2ptimeout",
            "lossframe_match",
            "invite_num",
            "check_lobbygame_ping_diff",
            "check_game_ping_max",
            "delay_frame_2players",
            "delay_frame_4players",
            "max_input_delay_frames",
        ];
        let texts = [
            "newmail",
            "chat_probi",
            "camera_probi",
            "voice_probi",
            "band_probi",
            "proto_opt",
        ];
        assert_eq!(
            numbers.len() + texts.len(),
            28,
            "the consumer reads twenty-eight fields"
        );
        for name in numbers {
            assert!(
                reply.num(name).is_some(),
                "{name} is read as a number and is missing"
            );
        }
        for name in texts {
            assert!(
                reply.text(name).is_some(),
                "{name} is read as text and is missing"
            );
        }
        // Sent as numbers until the consumer was read, which is the mistake
        // this checks for rather than only checking presence.
        assert_eq!(reply.text("chat_probi"), Some("YES"));
        assert_eq!(reply.text("newmail"), Some("NO"));

        assert_eq!(
            reply.array("useable_team_id").and_then(|a| a[0].as_i64()),
            Some(1)
        );
        assert!(
            reply.get("useable_team_id[0]").is_none(),
            "never an indexed key"
        );
        assert_eq!(reply.num("useable_team_size"), Some(2));
    }

    #[test]
    fn the_thresholds_are_configuration_and_not_constants() {
        let limits = SessionLimits {
            green_ping: 42,
            p2p_timeout: 7,
            ..Default::default()
        };
        let reply = MenuHandler::default()
            .with_limits(limits)
            .answer(&request("CMD_SET_CURRENTPLAYER"))
            .unwrap();
        assert_eq!(reply.num("green_ping"), Some(42));
        assert_eq!(reply.num("p2ptimeout"), Some(7));
    }

    /// The defaults must not refuse a match, because a server that refuses
    /// before anyone has played one is the harder thing to diagnose.
    #[test]
    fn the_default_thresholds_are_permissive() {
        let d = SessionLimits::default();
        assert!(
            d.check_game_ping_max >= 1000,
            "a default that blocks play is a trap"
        );
        assert!(d.check_lobbygame_ping_diff >= 1000);
        assert_eq!(d.chat_probi, 1, "chat on by default");
        assert!(
            d.green_ping < d.yellow_ping && d.yellow_ping < d.red_ping,
            "tiers ordered"
        );
    }

    #[test]
    fn the_block_list_reports_occupancy_for_the_client_to_choose_from() {
        let handler = MenuHandler::default().with_blocks(vec![
            Block::new("England", 100).with_players(40),
            Block::new("Italy", 100).with_players(3),
        ]);
        let reply = handler.answer(&request("CMD_GET_BLOCKLIST")).unwrap();
        assert_eq!(reply.num(BLOCK_COUNT), Some(2));
        let blocks = reply.list(BLOCK_LIST).expect("a nested list");
        assert_eq!(blocks[0].num("player_num"), Some(40));
        assert_eq!(blocks[0].num("max_player_num"), Some(100));
        assert_eq!(blocks[1].num("player_num"), Some(3));
        // `name`, which is what the recorded session carries. This project guessed
        // `svrname` by analogy with the server list and was wrong.
        assert_eq!(blocks[1].text("name"), Some("Italy"));
    }

    /// A nested literal, because that is the only list the client's record
    /// builder parses. This assertion has flipped twice, each time on a reading
    /// of the client's string pool: `bklist[` there is the path its getters
    /// build to index into the list, and a key spelled that way fails the parse
    /// of the whole reply. It is settled by `FUN_00ce4610`, not by the strings.
    #[test]
    fn the_block_list_is_a_nested_literal() {
        let handler = MenuHandler::default().with_blocks(vec![Block::new("England", 100)]);
        let reply = handler.answer(&request("CMD_GET_BLOCKLIST")).unwrap();
        let payload = reply.to_payload();
        assert!(payload.contains("bklist=[{"), "a nested literal: {payload}");
        assert!(
            !payload.contains("bklist["),
            "never an indexed key: {payload}"
        );
        assert!(payload.contains("count=1"), "{payload}");
    }

    #[test]
    fn cmd_check_cheat_is_accepted_with_no_policy_configured() {
        let mut req = request("CMD_CHECK_CHEAT");
        req.set_text("entry_check_sum", "anything");
        req.set_text("param_check_sum", "anything");
        let reply = MenuHandler::default().answer(&req).unwrap();
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
    }

    #[test]
    fn cmd_check_cheat_refuses_a_checksum_not_on_the_allowlist() {
        let handler = MenuHandler::default().with_cheat_policy(
            crate::cheat::CheatPolicy::allowing([("e1".to_string(), "p1".to_string())]),
        );
        let mut good = request("CMD_CHECK_CHEAT");
        good.set_text("entry_check_sum", "e1");
        good.set_text("param_check_sum", "p1");
        assert_eq!(
            handler.answer(&good).unwrap().text(envelope::RESULT),
            Some("NOERR")
        );

        let mut bad = request("CMD_CHECK_CHEAT");
        bad.set_text("entry_check_sum", "e1");
        bad.set_text("param_check_sum", "tampered");
        assert_eq!(
            handler.answer(&bad).unwrap().text(envelope::RESULT),
            Some("ERR_PARAMCHECK_FAILED")
        );
    }

    #[test]
    fn cmd_check_cheat_also_reports_its_checksums_to_the_world() {
        let handler = MenuHandler::default();
        let mut req = request("CMD_CHECK_CHEAT");
        req.set_text("entry_check_sum", "e1");
        req.set_text("param_check_sum", "p1");
        req.set_text("dlc_version", "3");
        let Some(Command::ReportChecksums {
            conn,
            entry_check_sum,
            param_check_sum,
            dlc_version,
            ranked_barred,
        }) = handler.world_side_effect(ConnId(7), &req)
        else {
            panic!("CMD_CHECK_CHEAT must route a side effect to the World");
        };
        assert_eq!(conn, ConnId(7));
        assert_eq!(entry_check_sum, "e1");
        assert_eq!(param_check_sum, "p1");
        assert_eq!(dlc_version, "3");
        assert!(!ranked_barred, "no reference configured");
    }

    #[test]
    fn a_digest_off_the_reference_bars_ranked_only_for_refuse_ranked() {
        use crate::cheat::{CheatPolicy, IntegrityAction};
        let barred = |action, param: &str| {
            let handler = MenuHandler::default().with_cheat_policy(
                CheatPolicy::disabled().with_reference(None, Some("p1".into()), action),
            );
            let mut req = request("CMD_CHECK_CHEAT");
            req.set_text("param_check_sum", param);
            let Some(Command::ReportChecksums { ranked_barred, .. }) =
                handler.world_side_effect(ConnId(1), &req)
            else {
                panic!("routed");
            };
            ranked_barred
        };
        assert!(barred(IntegrityAction::RefuseRanked, "other"));
        assert!(!barred(IntegrityAction::RefuseRanked, "p1"));
        assert!(!barred(IntegrityAction::Flag, "other"));
    }

    #[test]
    fn other_commands_carry_no_checksum_side_effect() {
        assert!(MenuHandler::default()
            .world_side_effect(ConnId(7), &request("CMD_LOGIN"))
            .is_none());
    }

    #[test]
    fn every_command_in_the_flow_is_answered() {
        let handler = MenuHandler::default();
        for command in MENU_COMMANDS {
            let reply = handler.answer(&request(command)).expect("answered");
            assert_eq!(reply.text(envelope::RESULT), Some("NOERR"), "{command}");
            assert_eq!(
                reply.num(envelope::RQID),
                Some(9),
                "{command} must echo rqid"
            );
        }
    }

    #[test]
    fn nine_commands_are_settled_and_the_rest_are_not() {
        let handler = MenuHandler::default();
        let mut settled = handler.settled();
        settled.sort_unstable();
        assert_eq!(
            settled,
            [
                "CMD_GET_PLAYERINFO",
                // Eight names read from the client, eight sent. See SERVER_ENV.
                "CMD_GET_SERVER_ENV",
                "CMD_JOIN_BLOCK",
                "CMD_LOGIN",
                "CMD_SET_CURRENTPLAYER",
                // Two frames, and all six search tolerances observed.
                "MSG_QUICK_REQ_MATCHING_START",
                // Four frames each, every name and every entry field observed.
                "MSG_REQBLOCKPLAYERLIST",
                "MSG_REQRMEMBERLIST",
                "MSG_REQROOMLIST",
            ],
        );
        // Two fields known, one guessed. Useful and not finished.
        assert_eq!(
            handler.fidelity("CMD_GET_BLOCKLIST"),
            Some(Fidelity::Partial)
        );
    }

    /// The two halves must not claim the same command, because the first would
    /// win silently and nobody would know which answered.
    #[test]
    fn the_menu_and_room_command_sets_do_not_overlap() {
        let chain =
            crate::service::Chain::new(MenuHandler::default(), crate::room::RoomHandler::default());
        assert_eq!(chain.overlap(), Vec::<&str>::new());
    }

    /// One service, both command sets, which is what the client's single
    /// connection to this destination requires.
    #[test]
    fn a_chained_handler_answers_commands_from_both_halves() {
        use crate::service::ContextHandler as _;
        let chain =
            crate::service::Chain::new(MenuHandler::default(), crate::room::RoomHandler::default());
        assert!(
            chain.answer(&request("CMD_GET_BLOCKLIST")).is_some(),
            "the menu's"
        );
        assert!(
            chain.answer(&request("CMD_LEAVE_ROOM")).is_some(),
            "the room's"
        );
        assert!(chain.answer(&request("CMD_NOT_A_COMMAND")).is_none());
        // Settled counts walk both halves: nine from the menu, twelve from
        // rooms. The menu's three list commands and quick match, and the room's
        // three roster watches, are all settled because every frame name and
        // every field of each is observed.
        assert_eq!(chain.settled().len(), 21);
    }

    #[test]
    fn an_empty_deployment_reports_no_blocks_rather_than_omitting_the_count() {
        let reply = MenuHandler::default()
            .answer(&request("CMD_GET_BLOCKLIST"))
            .unwrap();
        assert_eq!(reply.num(BLOCK_COUNT), Some(0));
    }
}
