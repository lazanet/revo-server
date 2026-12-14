//! What a PES 2021 client asks for between logging in and drawing its menu.
//!
//! Every command and every field here is **observed**, from a real client
//! reaching a real online menu against a recorded session. The capture is
//! `corpus/pes2021/reference/online-menu-session.txt` and the sequence is
//! tabulated in `docs/pes2021-gate-sequence.md`.
//!
//! None of it is implementation. These are a player's store purchases, its
//! achievements, its saved teams and its warnings, and this server has none of
//! those: every list is empty and every counter is zero. What matters is that
//! each is answered in the shape the client reads, because the failure mode
//! here is not an error message. A client that gets a list it cannot walk dies
//! in a string copy, and one that gets silence stops asking and shows
//! `VMEO_0006` without contacting anything again.
//!
//! # The rule these all follow
//!
//! A list is always written together with its count, and an empty list is
//! written as an empty list rather than left out. That is what the recorded session
//! does for every one of them, and a count without a list is the shape that
//! crashes this client.

use std::sync::Arc;

use pes_proto::KvMessage;
use pes_world::{Command, ConnId};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::service::{ContextHandler, Fidelity};

/// Commands this answers, in the order a client sends them.
pub const MENU_COMMANDS: &[&str] = &[
    "CMD_SET_CURRENTPLAYER",
    "CMD_GET_STORE_PRODUCT_LIST",
    // `CMD_GET_GP_ACHIEVEMENT` and `CMD_SET_GP_ACHIEVEMENT` are the player's
    // own record, answered by `crate::pes2021_settings`. A refusal of the
    // second is not ignored: a retail PES 2017 answered `ERR_REFUSED` shows
    // `CODE:KJHD145`.
    "CMD_GET_STORE_TRANSACTION_STATE",
    "CMD_GET_SERVER_ENV",
    "CMD_GET_GAMERELAY",
    "CMD_GET_TURN_SERVER_LIST",
    "CMD_GET_GAME_TEAM_LIST",
    "CMD_GET_MANNER_WARN",
    "CMD_GET_MATCH_ANALYZE_ENV",
    "CMD_GET_PRIVATEINFOTITLELIST",
    "CMD_GET_DMM_NOTIFICATION",
    // Refused, a retail PES 2017 waits on it rather than reporting anything:
    // the online mode sits on its loading spinner for good. The reply is
    // `news_info`, one record of `announce_id`, `begin_date`, `end_date`,
    // `text` and `category`, with no count beside it. A deployment with no news
    // sends none, and the field is left out rather than sent empty, which is
    // what these decoders are safe with.
    "CMD_GET_DMM_ONLINE_NEWS",
    "CMD_GET_DMM_PLAYERINFO",
    "CMD_SEND_IPANDPORT_NTL",
    // The rest of the way into a match. Each of these was answered with a bare
    // acknowledgement during a session that reached "Searching for an
    // opponent", so that is what the client accepts, and it is what they send.
    // They are here rather than left to `PES_DISCOVERY` because a deployment
    // must not need a debugging switch set to work.
    "CMD_JOIN_ONLINE_MODE",
    "CMD_LEAVE_ONLINE_MODE",
    // Entering and leaving an offline mode from the online menu: Kick Off sends
    // `CMD_JOIN_OFFLINE_MODE offline_mode="EXHIBITION"` (observed). Refused, the
    // client shows `CODE:C_IVEQ_0096` and goes no further (observed). The
    // binary's field table has the reply as `result` alone, for both.
    "CMD_JOIN_OFFLINE_MODE",
    "CMD_LEAVE_OFFLINE_MODE",
    // A paired client's report of its relay check, sent once the pairing
    // arrives (observed: `error_code`, `game_sycom="P2P"`, `failed_reason`).
    // Refused, the client shows `CODE:C_XRKX_0096` (observed). The binary's
    // field table has the reply as `result` alone.
    "CMD_SET_GAMERELAY_CHECK_RES",
    // After a failed attempt the client reports it in CMD_SEND_MATCHING_RESULT,
    // leaves with this, and searches again by itself (observed). The reply is
    // `result` alone in the binary's field table.
    "CMD_LEAVE_ROOM",
    // Between the pairing and the match, each answered with `result` alone
    // (the binary's field table, and the client's session and matching tasks;
    // see `docs/pes2021-matching-sequence.md`). The sync notice is also
    // relayed to the players it names, by `crate::pes2021_world`, and so is
    // the system notice, which carries `START:pid=...;time=...` just before
    // the relay check (observed). Refused, the client carries on regardless
    // (observed), so the refusal hid nothing but the peer's copy.
    "CMD_SEND_SYNC_NOTICE",
    "CMD_SEND_SYSTEM_NOTICE",
    // The relayed address of the sender's TURN allocation, read back as
    // `result` alone; the World also hands it to the room's other players.
    "CMD_SEND_TURN_ADDRESS_DATA",
    "CMD_START_SEND_GAME_SEQUENCE_DATA",
    "CMD_SET_GAMEMEMBER",
    "CMD_SET_GAMEMEMBERENV",
    // A match's reports, sent after it ends, abnormally included (observed,
    // after `CMD_SEND_ABNORMALEND`), each read back as `result` alone (the
    // binary's field table). Refusing the last shows `CODE:C_HHFD_0096`
    // (observed). `CMD_REQ_GAMEADDPOINT` asks for the result again when its
    // push has not come; the World sends it again, as a side effect.
    "CMD_REQ_GAMEADDPOINT",
    "CMD_SEND_STATS_DATA",
    "CMD_SEND_GAME_RESULT",
    // Sent by both players once the peer link is up and the game phase is
    // DATASYNC (observed), asking for the parameters of `player_list`, which
    // was empty with `is_equalization="NO"` (observed). Refused, the client
    // shows `CODE:C_DXJE_0096` (observed). The reply's records
    // (`param_playerlist`, `parameters`, ...) are optional in the binary's
    // field table, and with no players asked about there is nothing to put in
    // them.
    "CMD_GET_PLAYER_PARAMETERLIST",
    // Reports a match sends while it loads and plays, each read back as
    // `result` alone (the binary's field table). The first is observed:
    // sent by both players as the game loads, with `match_team_info=[]`, and
    // refused it shows `CODE:C_MWLL_0096`. The rest are inferred from their
    // names and reply shape and acknowledged ahead of being seen, because the
    // first unanswered report ends the match.
    "CMD_SEND_MATCH_TEAM_INFO",
    "CMD_SEND_TAMPER_DATA",
    "CMD_SEND_GAME_SEQUENCE_DATA",
    "CMD_SET_GAMEPLAYER_PLAYTIME",
    "CMD_SEND_MATCH_ANALYZE",
    "CMD_SET_GAMERELAY_MATCH_QUALITY",
    "CMD_SET_GAMERELAY_QUALITY",
    "CMD_SET_GAMEENV",
    "CMD_LEAVE_GAME",
    "CMD_GET_QUICKMATCHOPTION",
    // The other half of the option screen. Not in the PES 2021 capture,
    // because the captured player never changed a filter, and unanswered until
    // now: it reaches neither a handler nor `crate::catalog`, whose table is
    // PES 2021's 160 requests and does not carry this name at all. A client
    // that saves its quick-match options and gets nothing back is the silence
    // this project keeps paying for.
    "CMD_SET_QUICKMATCHOPTION",
    "CMD_START_MATCHING",
    // What the searching screen actually waits on. The client arms this and
    // polls it while it looks for an opponent, and it was in neither the menu
    // commands nor the catalog table, so every poll went unanswered. Answered
    // with `result` alone, which is this command's "still looking": the client
    // reads about fifty fields out of a successful one (**observed**,
    // `corpus/pes2021/reference/command-schema.txt`) and touches none of them
    // when they are absent, so it waits and asks again. Filling that body in is
    // what ends a search, and [`crate::pairing`] says why it is not filled in
    // yet.
    "CMD_WATCH_MATCHING",
    // PES 2017 only - PES 2021's command table does not carry the name.
    "CMD_GET_MATCHID",
    // What a client reports after a match. It reads `result` and nothing else
    // (**observed**, both generations' field tables), and it too reached
    // nothing before now.
    "CMD_SEND_MATCHING_RESULT",
    "CMD_GET_URGENT_ANNOUNCEMENT",
    "CMD_GET_MAINTENANCE_INFO",
    "CMD_CHECK_CHEAT",
    "CMD_GET_STEAM_REPAYMENT",
    "CMD_SEND_LOG",
    // Leaving a search. Not in the capture, because the captured player never
    // backed out of one, but they are in this generation's own command table
    // and a cancel that goes unanswered leaves the client waiting on a reply
    // that never arrives - the silence this project keeps paying for. They are
    // answered with `result` alone, like every other acknowledgement here, and
    // they take the player out of the queue.
    "CMD_CANCEL_MATCHING",
    "CMD_LEAVE_QUICKMATCH",
    "CMD_CANCEL_STARTQUICKMATCH",
];

/// Commands answered with the result alone.
///
/// Observed to be enough: a client given exactly this for each of them went
/// from its main menu into matchmaking without an error.
///
/// Two of them have a richer shape in the binary's field table, which nothing
/// here sends because the bare answer works and the types are not established.
/// `CMD_GET_URGENT_ANNOUNCEMENT` names `is_announcement` and an
/// `announcement_data` of `announcement_type`, `region`, `announcement_id`,
/// `read_check`, `title` and `body`. `CMD_GET_STEAM_REPAYMENT` names
/// `is_repayment_view`, `is_repayment_user`, `pes_point_buy`, `repayment_code`,
/// `info_body` and a `banner_file_info` of `filename`, `hash_str` and
/// `link_url`. Both sit beside the literal `NO`, so their flags are very likely
/// the same "YES"/"NO" text `has_data` turned out to be.
#[cfg_attr(not(test), allow(dead_code))]
const ACKNOWLEDGED_ONLY: &[&str] = &[
    "CMD_JOIN_ONLINE_MODE",
    "CMD_LEAVE_ONLINE_MODE",
    "CMD_JOIN_OFFLINE_MODE",
    "CMD_LEAVE_OFFLINE_MODE",
    "CMD_SET_GAMERELAY_CHECK_RES",
    "CMD_LEAVE_ROOM",
    "CMD_SEND_SYNC_NOTICE",
    "CMD_SEND_SYSTEM_NOTICE",
    // The relayed address of the sender's TURN allocation, read back as
    // `result` alone; the World also hands it to the room's other players.
    "CMD_SEND_TURN_ADDRESS_DATA",
    "CMD_START_SEND_GAME_SEQUENCE_DATA",
    "CMD_SET_GAMEMEMBER",
    "CMD_SET_GAMEMEMBERENV",
    "CMD_REQ_GAMEADDPOINT",
    "CMD_SEND_STATS_DATA",
    "CMD_SEND_GAME_RESULT",
    "CMD_GET_PLAYER_PARAMETERLIST",
    "CMD_SEND_MATCH_TEAM_INFO",
    "CMD_SEND_TAMPER_DATA",
    "CMD_SEND_GAME_SEQUENCE_DATA",
    "CMD_SET_GAMEPLAYER_PLAYTIME",
    "CMD_SEND_MATCH_ANALYZE",
    "CMD_SET_GAMERELAY_MATCH_QUALITY",
    "CMD_SET_GAMERELAY_QUALITY",
    "CMD_SET_GAMEENV",
    "CMD_LEAVE_GAME",
    // Bare for a player who has never saved a set of quick-match filters, which
    // is every player here until one does. See the answer below.
    "CMD_GET_QUICKMATCHOPTION",
    "CMD_SET_QUICKMATCHOPTION",
    "CMD_START_MATCHING",
    "CMD_WATCH_MATCHING",
    "CMD_SEND_MATCHING_RESULT",
    "CMD_GET_URGENT_ANNOUNCEMENT",
    "CMD_GET_MAINTENANCE_INFO",
    "CMD_CHECK_CHEAT",
    "CMD_GET_STEAM_REPAYMENT",
    "CMD_SEND_LOG",
    "CMD_GET_PRIVATEINFOTITLELIST",
    "CMD_GET_DMM_NOTIFICATION",
    "CMD_SEND_IPANDPORT_NTL",
];

/// The client's own tuning, which it asks the server for.
///
/// Ping thresholds, timeouts and retry intervals. Observed values from a live
/// server; a deployment that wants different ones is changing how its own
/// clients behave, which is why they are named rather than inlined.
/// The `CMD_GET_SERVER_ENV` fields PES 2017 reads as text.
///
/// **Observed**, from `CmdGetServerEnvResult::decode` at `0x4093943`: every
/// `call` to the string-to-number helper at `0x2bf0f8f` is guarded by one of
/// these keys. Listing them from the decoder in one pass is the point - found
/// one at a time they cost a client run each, and two of them already had.
///
/// The values are still this server's own; only their type changes. Sending
/// them as text keeps what they meant, because the client converts them back.
const SERVER_ENV_AS_TEXT: &[&str] = &[
    "manner_warning_at_login",
    "manner_warning_at_result",
    "proto_opt",
    "max_division",
    "ps3_use_http_only",
    "is_revision_check",
    "is_check_myclub_level",
];

/// Seconds between two runs of the client's connection-quality task, which
/// re-prepares its whole NTL stack (a `GateInfo.php` fetch, a STUN round, a
/// fresh local port, `CMD_SEND_IPANDPORT_NTL`) on every run.
///
/// OBSERVED, two PES 2019 clients, 2026-10-21: with 0 the task ran back to
/// back once Online Divisions was entered (`CMD_GET_GAMERELAY_QUALITYCHECKLIST`,
/// then a `GateInfo.php` and a `CMD_SEND_IPANDPORT_NTL` with a new port every
/// two seconds, per client). A pairing during that churn gave the non-owner
/// `Error CreateMultiplaySession` (`MXNV222`, `failed_reason` 2) and the other
/// client the forced `ER_MATCHING_RETRY` verdict, on every attempt. Quick
/// Match never starts the task and paired cleanly. That the field is the task's
/// delay is INFERRED: its state 4 sets the next run to now plus a value of the
/// client's environment object, and PES 2021's decoder notes give this key as
/// seconds multiplied by 1000. The 3600 is CHOSEN; Konami's value is unknown.
const QUALITY_CHECK_WAIT_SEC: i64 = 3600;

const SERVER_ENV: &[(&str, i64)] = &[
    ("is_check_myclub_level", 0),
    ("is_revision_check", 0),
    ("konamiid_api_retry_sec", 5),
    ("lobby_ping_good", 50),
    ("lobby_ping_normal", 150),
    ("log_update_level", 0),
    ("match_client_timeout_cmd_lack", 60),
    ("match_client_timeout_init_not_end", 60),
    ("match_client_timeout_load_timeout", 60),
    ("match_client_timeout_long_outofplay", 60),
    ("matchrejectpid_max", 0),
    ("max_division", 10),
    ("proto_opt", 1),
    ("quality_check_wait_sec", QUALITY_CHECK_WAIT_SEC),
    ("quick_ping_good", 50),
    ("quick_ping_normal", 150),
    ("teamlobby_game_rating_border_hard", 0),
    ("teamlobby_game_rating_border_normal", 0),
    ("trigger_keep_alive", 30),
];

/// How the client's play is described back to it. All zero here: nothing
/// analyses a match yet.
const MATCH_ANALYSIS: &[&str] = &[
    "deffence",
    "favorite_play",
    "favorite_play_rate",
    "match_up",
    "passtype",
    "posession",
];

/// `CMD_SET_CURRENTPLAYER` fields PES 2017 reads that a recorded session
/// never sends. **Observed**: `corpus/pes2021/reference/online-menu-session.txt`
/// answers this command with only `current_player_id`, `player_id` and
/// `playerid`, while PES 2017's own field table -
/// `corpus/pes2017/reference/command-schema.txt` - names about thirty more.
///
/// The schema leaves every one of these unannotated, which was first taken to
/// mean "read as it arrives, so any scalar type is safe" - the same
/// conclusion the schema's own tool draws for a field with no converting
/// call. That conclusion does not hold here: disassembling
/// `CmdSetCurrentplayerResult::decode` directly (vtable `0x2234cf0` slot 2,
/// function `0x404dfbf`, in the PES 2017 binary) found that `useable_team_id`
/// and `key` are both run through the same `strtol` helper as
/// [`SERVER_ENV_AS_TEXT`]'s fields, which the schema's own scan missed. That
/// is **inferred**, from a decompile with no traffic to check it against, not
/// observed - and it is why they are pulled into
/// [`CURRENT_PLAYER_AS_TEXT`] below rather than trusted as plain numbers.
/// Every other field in the same decode function converts nothing and is a
/// genuine plain scalar.
///
/// `mailcount` and `useable_team_size` are **observed**, from a different
/// title's recorded session: `corpus/seam/captured-kv-session.json`
/// records a PES 2013 server's own `CMD_SET_CURRENTPLAYER` reply, and it
/// carries these two field names as numbers. Everything else numeric here is
/// this server's own choice, since neither capture nor decompile establishes
/// a value, and is **chosen** as noted per group. `key`'s value is chosen the
/// same way `max_division` is in [`SERVER_ENV`]: a number, sent as the text
/// this field's own strtol conversion expects.
const CURRENT_PLAYER_PES2017_NUMBERS: &[(&str, i64)] = &[
    // Observed: corpus/seam/captured-kv-session.json, PES 2013's own reply.
    ("mailcount", 0),
    ("useable_team_size", 0),
    // Chosen: pairs with useable_team_size above - no usable team assigned.
    // Inferred (decompile) to need strtol's text form; see CURRENT_PLAYER_AS_TEXT.
    ("useable_team_id", 0),
    // Chosen: nothing establishes what this session key holds; sent as the
    // text form its own strtol conversion expects (inferred, decompile).
    ("key", 0),
    // Chosen: mirrors this file's own SERVER_ENV good/normal ping split
    // above, extended with a red tier nothing establishes a real value for.
    ("green_ping", 50),
    ("yellow_ping", 150),
    ("red_ping", 300),
    // Chosen: delay is assumed to share ping's millisecond scale above;
    // nothing establishes a different one.
    ("green_delay", 50),
    ("yellow_delay", 150),
    ("red_delay", 300),
    // Chosen: mirrors this file's own match_client_timeout_* seconds in
    // SERVER_ENV above.
    ("p2ptimeout", 60),
    // Chosen, all: no capture or decompile establishes a unit, scale or sane
    // nonzero value for any of these, so each is left at the zero this file
    // already uses everywhere else nothing is implemented.
    ("green_band", 0),
    ("yellow_band", 0),
    ("red_band", 0),
    ("green_loss", 0),
    ("yellow_loss", 0),
    ("red_loss", 0),
    ("lossframe_match", 0),
    ("invite_num", 0),
    ("check_lobbygame_ping_diff", 0),
    ("check_game_ping_max", 0),
    ("delay_frame_2players", 0),
    ("delay_frame_4players", 0),
    ("max_input_delay_frames", 0),
    // `key_size` is not here: nothing establishes whether it counts `key`'s
    // digits, some other length, or is read before `key` is even consulted,
    // and a wrong count risks the client walking past what `key` actually
    // holds. Absent is safe; a guessed size is not.
];

/// Two of [`CURRENT_PLAYER_PES2017_NUMBERS`] that PES 2017 runs through
/// `strtol` and must go out as text, the same shape of fact as
/// [`SERVER_ENV_AS_TEXT`] and found the same way: a call to the
/// string-to-number helper at a field's key. **Inferred** from disassembling
/// `CmdSetCurrentplayerResult::decode` (PES 2017 binary, vtable `0x2234cf0`
/// slot 2, function `0x404dfbf`) rather than observed from traffic, because
/// nothing has captured a real client sending or reading either field.
const CURRENT_PLAYER_AS_TEXT: &[&str] = &["useable_team_id", "key"];

/// **Observed** as `"NO"` in the same PES 2013 reply cited above
/// (`corpus/seam/captured-kv-session.json`). PES 2017's schema leaves these
/// unannotated for the same reason `mailcount` is unannotated and still a
/// number: no annotation only says the decode function calls neither
/// conversion helper on that key, and a field that already arrives as a
/// string needs neither. `"NO"`-style text flags are this protocol's own
/// idiom for booleans, not a guess - the client's own
/// `CMD_SET_CURRENTPLAYER` request in
/// `corpus/pes2021/reference/online-menu-session.txt` sends `abnormal_disocn`
/// and `dlc_dl_status` the same way.
const CURRENT_PLAYER_TEXT_FLAGS: &[&str] = &[
    "newmail",
    "chat_probi",
    "camera_probi",
    "voice_probi",
    "band_probi",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pes2021MenuHandler {
    /// Everyone searching for a quick match, shared across connections because
    /// the two players being paired are on different ones.
    pub queue: crate::matchmaking::MatchQueue,
    /// Whether this connection is PES 2017 rather than PES 2021.
    ///
    /// The two share this handler, but PES 2017's own field table - read
    /// statically out of the binary into
    /// `corpus/pes2017/reference/command-schema.txt` - names fields and
    /// types a recorded session never sends, because PES 2021 answers
    /// with fewer fields for some commands and different wire types for
    /// others. The name predates that: it started out gating only
    /// `CMD_GET_SERVER_ENV`'s seven text fields ([`SERVER_ENV_AS_TEXT`]) and
    /// now also gates `CMD_GET_STORE_TRANSACTION_STATE`'s `state` and
    /// `CMD_SET_CURRENTPLAYER`'s extra fields below, all of the same shape of
    /// bug: a field PES 2017 reads with a type or presence PES 2021 does not
    /// share.
    pub server_env_as_text: bool,
    /// Whether this connection is PES 2014. Its session and server-environment
    /// replies are the 2010-2013 field lists (READ: the 2014 schema's `reads`
    /// for `CMD_SET_CURRENTPLAYER` and `CMD_GET_SERVER_ENV` are PES 2013's),
    /// not PES 2017's, so they are written by the PES 2013 writers.
    pub pes2014: bool,
    /// Answer every `CMD_START_MATCHING` with a pairing against a made-up
    /// opponent, pushed right after the acknowledgement. A test aid for a
    /// deployment with one client: it shows what the client does once paired.
    pub phantom_opponent: bool,
    /// `CMD_GET_DMM_ONLINE_NEWS`'s one record, read fresh on every request so
    /// an operator's edit reaches the next client that asks without a
    /// restart. `None` sends nothing, which is this command's own "no news"
    /// (see [`MENU_COMMANDS`]'s note on it).
    pub online_news: OnlineNewsFeed,
    /// The identity this connection's login was admitted under, whose player
    /// id every queue and filter operation here acts for. `None` trusts the
    /// request's own `pid`, which only a bare handler in a test gets;
    /// [`crate::pes2021::profile`] always wires it.
    pub identity: Option<crate::account::ConnectionIdentity>,
    /// `CMD_CHECK_CHEAT`'s allowlist. Off (accepts everything) unless a
    /// deployment configures one. See [`crate::cheat`].
    pub cheat: crate::cheat::CheatPolicy,
    /// The game relay a PES 2017 Team Play room's session runs on. Off
    /// answers every `CMD_GET_GAMERELAY` peer to peer. See [`TeamPlayRelay`].
    pub team_play_relay: TeamPlayRelay,
    /// Give the Team Play relay only to a room made in the Team Play Lobby
    /// (`match_type` `MULTI`), not to every lobby room. PES 2015 and PES 2016
    /// have a Friendly Match Lobby too, whose rooms were observed to play
    /// peer to peer; PES 2017's Team Play is told apart by being the only
    /// lobby room that asks (INFERRED), which these two titles do not share.
    pub multi_rooms_only: bool,
    /// The game relay a PES 2020 quick match runs on. Off answers every
    /// `CMD_GET_GAMERELAY` peer to peer. See [`MatchRelay`].
    pub match_relay: MatchRelay,
    /// The TURN server PES 2020's `CMD_GET_TURN_SERVER_LIST` names. Off
    /// answers with no servers. See [`TurnOffer`].
    pub turn_offer: TurnOffer,
}

/// The game relay a paired player's match runs on, for a title that asks for
/// it over the gate (PES 2020): the host and UDP port for the player, or
/// `None` to leave the match peer to peer.
///
/// INFERRED, not yet run against a retail client. Peer to peer between two
/// PES 2020 clients was never established in testing (OBSERVED: both reported
/// `ER_MATCHING_RETRY` `failed_reason` 2 after 30 s, three runs), and PES
/// 2021's pairing passed only because its HTTP
/// `CMD_GET_GAMERELAY` was answered with the relay. PES 2020 carries the same
/// client-server strategy and the same CS link key (READ: the key built at
/// `0x14118b2e0` equals PES 2021's byte for byte), and its decoder
/// (`0x141c0c520`) reads the `gamerelay` record beside `game_sycom` as PES
/// 2017's does. A callback because the relay ports belong to the server
/// binary.
#[derive(Clone, Default)]
pub struct MatchRelay(Option<Arc<MatchEndpoint>>);

/// See [`MatchRelay`].
pub type MatchEndpoint = dyn Fn(i64) -> Option<(String, u16)> + Send + Sync;

impl MatchRelay {
    pub fn new(endpoint: Arc<MatchEndpoint>) -> Self {
        Self(Some(endpoint))
    }

    fn endpoint(&self, pid: i64) -> Option<(String, u16)> {
        self.0.as_ref().and_then(|f| f(pid))
    }

    /// The same relay, offered only to the players `keep` accepts; every other
    /// player's match stays peer to peer.
    pub fn only_when(self, keep: fn(i64) -> bool) -> Self {
        Self(self.0.map(|f| {
            let narrowed: Arc<MatchEndpoint> =
                Arc::new(move |pid| if keep(pid) { f(pid) } else { None });
            narrowed
        }))
    }
}

impl std::fmt::Debug for MatchRelay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "MatchRelay(on)"
        } else {
            "MatchRelay(off)"
        })
    }
}

/// Compared for configuration, as [`TeamPlayRelay`] is.
impl PartialEq for MatchRelay {
    fn eq(&self, other: &Self) -> bool {
        self.0.is_some() == other.0.is_some()
    }
}

impl Eq for MatchRelay {}

/// A TURN server and the login minted for one player, as
/// `CMD_GET_TURN_SERVER_LIST` hands them to a PES 2020 client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnGrant {
    pub host: String,
    /// The UDP control port.
    pub port: u16,
    /// The TLS-over-TCP port the client connects to first.
    pub tls_port: u16,
    pub id: String,
    pub pw: String,
}

/// The TURN list a PES 2020 client is given over the gate.
///
/// READ (`0x141e23750`, the reply decoder of `CMD_GET_TURN_SERVER_LIST`): the
/// top level holds `msgid`, `rqid`, `result`, `turn_server_list` (each entry
/// `zone`, `address`, `port`, `tls_port`) and `turn_account`, whose children
/// `id`, `pw`, `origin`, `server_certificate` and
/// `server_certificate_data_size` fill the same stores PES 2021 fills from
/// its top level. With no entry in the list the client builds the plain mesh
/// (READ, chooser `0x141197160`); with one it builds the TURN-first mesh and
/// allocates on the listed server, then trades relayed addresses through
/// `CMD_SEND_TURN_ADDRESS_DATA` (`docs/konami-turn.md`). A callback because
/// the secret that keys the logins belongs to the TURN server.
#[derive(Clone, Default)]
pub struct TurnOffer(Option<Arc<TurnEndpoint>>);

/// See [`TurnOffer`].
pub type TurnEndpoint = dyn Fn(i64) -> TurnGrant + Send + Sync;

impl TurnOffer {
    pub fn new(endpoint: Arc<TurnEndpoint>) -> Self {
        Self(Some(endpoint))
    }

    fn grant(&self, pid: i64) -> Option<TurnGrant> {
        self.0.as_ref().map(|f| f(pid))
    }
}

impl std::fmt::Debug for TurnOffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "TurnOffer(on)"
        } else {
            "TurnOffer(off)"
        })
    }
}

/// Compared for configuration, as [`MatchRelay`] is.
impl PartialEq for TurnOffer {
    fn eq(&self, other: &Self) -> bool {
        self.0.is_some() == other.0.is_some()
    }
}

impl Eq for TurnOffer {}

/// The game relay of a PES 2017 Team Play room: given the room's match key
/// and the asking player, the host and UDP port the room's session runs on.
///
/// READ (PES 2017, `docs/pes2017-team-play-lobby.md`): Team Play's lobby
/// variant of `CMD_GET_GAMERELAY` (`CommandObjectCmdGetGamerelay` slot 9,
/// `0x352066d`) stores `gamerelay_index`, `ip_addr`, `port` and
/// `sg_identifier` from the reply's `gamerelay` record into the room, and
/// the room's connect task (`TaskConnectMatchSession`, `0x3566f03`) opens a
/// client-server link to `ip_addr:port`: the link `docs/konami-game-relay.md`
/// describes, under PES 2017's own CS link key. A callback because the relay
/// ports belong to the server binary, not to this crate.
#[derive(Clone, Default)]
pub struct TeamPlayRelay(Option<Arc<TeamPlayEndpoint>>);

/// See [`TeamPlayRelay`].
pub type TeamPlayEndpoint = dyn Fn(i64, i64) -> Option<(String, u16)> + Send + Sync;

impl TeamPlayRelay {
    pub fn new(endpoint: Arc<TeamPlayEndpoint>) -> Self {
        Self(Some(endpoint))
    }

    /// CHOSEN: a Team Play room's match key, kept apart from the World's
    /// room ids that PES 2021's matches are keyed by, so one relay never
    /// puts a PES 2017 room and a PES 2021 match on the same port.
    pub fn match_key(room: i64) -> i64 {
        (1 << 40) | room
    }

    fn endpoint(&self, room: i64, pid: i64) -> Option<(String, u16)> {
        self.0.as_ref().and_then(|f| f(Self::match_key(room), pid))
    }
}

impl std::fmt::Debug for TeamPlayRelay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "TeamPlayRelay(on)"
        } else {
            "TeamPlayRelay(off)"
        })
    }
}

/// Two handlers are the same whether or not they name the same callback:
/// the comparison is for configuration, and a callback has no value to
/// compare.
impl PartialEq for TeamPlayRelay {
    fn eq(&self, other: &Self) -> bool {
        self.0.is_some() == other.0.is_some()
    }
}

impl Eq for TeamPlayRelay {}

impl Pes2021MenuHandler {
    /// The player a request acts for: this connection's own once it logged
    /// in, and nobody before that, whatever `pid` the request names.
    fn player(&self, request: &KvMessage) -> Option<i64> {
        match &self.identity {
            Some(identity) => identity.pid(),
            None => request.num("pid"),
        }
    }
}

/// One item of `CMD_GET_DMM_ONLINE_NEWS`'s `news_info` record.
///
/// **Observed**: the reply is a single record of exactly these five fields,
/// with no count beside it (see the note on `CMD_GET_DMM_ONLINE_NEWS` in
/// [`MENU_COMMANDS`]). Nothing observed shows more than one record at a time,
/// so an operator with several news items only has the newest one shown here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewsInfo {
    pub announce_id: i64,
    /// Unix seconds. Chosen as the type: nothing observed exercises either
    /// bound, so no scale but this era's usual one is assumed.
    pub begin_date: i64,
    pub end_date: i64,
    pub text: String,
    /// Chosen: nothing observed names a real category, so this project's own
    /// operator-facing news carries none of its own and sends the same
    /// placeholder every recorded capture left uninterpreted.
    pub category: String,
}

impl NewsInfo {
    fn write_into(&self, reply: &mut KvMessage) {
        let mut record = KvMessage::new();
        record
            .set_num("announce_id", self.announce_id)
            .set_num("begin_date", self.begin_date)
            .set_num("end_date", self.end_date)
            .set_text("text", &self.text)
            .set_text("category", &self.category);
        reply.set_record("news_info", record);
    }
}

/// `CMD_GET_DMM_ONLINE_NEWS`'s one record, shared and updatable without a
/// restart. See [`crate::live::Live`].
pub type OnlineNewsFeed = crate::live::Live<Option<NewsInfo>>;

/// The made-up opponent's pid and name. Chosen; nothing establishes a value.
const PHANTOM_PID: i64 = 900;
const PHANTOM_NAME: &str = "phantom";

impl ContextHandler for Pes2021MenuHandler {
    fn context(&self) -> Context {
        Context::Menu
    }

    /// The client sends these under `MENU`, under `ACCOUNT`, and under
    /// `NotImplement`, on one connection (observed). Which context a command
    /// arrives under is the client's business and answering it is this
    /// handler's.
    fn serves(&self, context: Context) -> bool {
        matches!(context, Context::Menu | Context::Account)
    }

    fn commands(&self) -> &'static [&'static str] {
        MENU_COMMANDS
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        if !MENU_COMMANDS.contains(&command) {
            return None;
        }
        // Partial either way, for two different reasons. The commands with
        // fields send every field the recorded session carries, all empty or zero,
        // because this server has nothing to put in them. The commands in
        // [`ACKNOWLEDGED_ONLY`] send the result alone, which a real client
        // accepts and which is all that is established about them.
        //
        // `CMD_START_MATCHING` is the clearest case of why that is not
        // `Complete`: acknowledging it puts the client into a search that
        // nothing here will ever answer, because pairing two clients is not
        // built.
        Some(Fidelity::Partial)
    }

    /// With [`Self::phantom_opponent`], the pairing a search gets, pushed after
    /// its acknowledgement. The searcher owns the session and plays at home,
    /// since the phantom can host nothing.
    fn follow_up(&self, request: &KvMessage, reply: &KvMessage) -> Vec<KvMessage> {
        if !self.phantom_opponent
            || reply.text(envelope::RESULT) != Some(ResultCode::NoErr.as_str())
        {
            return Vec::new();
        }
        // The phantom's half of what follows the pairing: its sync notice,
        // and a verdict that the two reached each other. It cannot reach
        // anyone, so this is what shows the client's path past the verdict.
        match request.command() {
            Some("CMD_SEND_SYNC_NOTICE") => {
                let mut notice = crate::watches::push("CMD_WATCH_SYNC_NOTICE");
                notice.set_text("data", &format!("{PHANTOM_PID},"));
                return vec![notice];
            }
            Some("CMD_SET_GAMERELAY_CHECK_RES") => {
                let mut verdict = crate::watches::push("CMD_WATCH_GAMERELAY_CHECK_RES");
                verdict.set_text("error_code", "NOERR");
                return vec![verdict];
            }
            Some("CMD_START_MATCHING") => {}
            _ => return Vec::new(),
        }
        let Some(pid) = self.player(request) else {
            return Vec::new();
        };
        let searcher = crate::pairing::MatchMember {
            pid,
            name: crate::pes2021_world::name_of_pid(pid),
            nat_type: self.queue.nat_type(pid).unwrap_or(0),
            addresses: None,
        };
        let phantom = crate::pairing::MatchMember {
            pid: PHANTOM_PID,
            name: PHANTOM_NAME.into(),
            nat_type: 1,
            addresses: None,
        };
        tracing::info!(pid, "paired with the phantom opponent");
        vec![crate::pairing::watch_matching(&searcher, &phantom)]
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        if !MENU_COMMANDS.contains(&command) {
            return None;
        }
        let mut reply = envelope::reply_to(request, ResultCode::NoErr);

        match command {
            // The client's own log, uploaded when `log_update_level` asks for
            // it. Kept in the server log: it is the client's account of what
            // failed, which nothing else on the wire carries.
            "CMD_SEND_LOG" => {
                let title = request.text("title").unwrap_or_default();
                let log = request.text("log").unwrap_or_default();
                tracing::info!(
                    pid = request.num("pid").unwrap_or(0),
                    title,
                    log,
                    "client log"
                );
                crate::client_error::report(
                    "CMD_SEND_LOG",
                    title,
                    0,
                    request.num("pid").unwrap_or(0),
                    log,
                );
            }

            // The client asks with the player id it derived for itself and the
            // answer names it back under three spellings, all the same number.
            // PES 2014: the session limits as PES 2013 writes them. The usable
            // team list is PES 2013's, CHOSEN until PES 2014's own team
            // database is read; an empty list sent a 2013 client's match to
            // "communications lost" at kickoff.
            "CMD_SET_CURRENTPLAYER" if self.pes2014 => {
                crate::menu::SessionLimits::pes2013().write_into(&mut reply);
                // Not a field of PES 2014's decoder (it is PES 2013's session
                // string, read by 2013's consumer only).
                reply = envelope::without(&reply, "proto_opt");
            }
            "CMD_GET_SERVER_ENV" if self.pes2014 => {
                crate::menu::write_server_env_2013(&mut reply);
            }
            "CMD_SET_CURRENTPLAYER" => {
                let pid = request.num("pid").unwrap_or(1);
                for field in ["current_player_id", "player_id", "playerid"] {
                    reply.set_num(field, pid);
                }
                // PES 2017 reads about thirty more fields here that a live
                // PES 2021 server never sends. See
                // [`CURRENT_PLAYER_PES2017_NUMBERS`],
                // [`CURRENT_PLAYER_AS_TEXT`] and [`CURRENT_PLAYER_TEXT_FLAGS`]
                // for what each one is and where its value comes from.
                if self.server_env_as_text {
                    for (field, value) in CURRENT_PLAYER_PES2017_NUMBERS {
                        if CURRENT_PLAYER_AS_TEXT.contains(field) {
                            reply.set_text(field, &value.to_string());
                            continue;
                        }
                        reply.set_num(field, *value);
                    }
                    for field in CURRENT_PLAYER_TEXT_FLAGS {
                        reply.set_text(field, "NO");
                    }
                }
            }
            "CMD_GET_STORE_PRODUCT_LIST" => {
                empty_list(&mut reply, "product_list", "product_list_num")
            }
            "CMD_GET_GAME_TEAM_LIST" => empty_list(&mut reply, "team_list", "team_list_num"),
            "CMD_GET_STORE_TRANSACTION_STATE" => {
                for field in [
                    "live_transaction_id",
                    "product_id",
                    "steam_order_id",
                    "transaction_id",
                ] {
                    reply.set_text(field, "");
                }
                for field in ["possession_num", "use_num"] {
                    reply.set_num(field, 0);
                }
                // The recorded PES 2021 session carries `state` as a number (observed,
                // corpus/pes2021/reference/online-menu-session.txt). PES 2017's
                // own field table marks it `state:text` - confirmed against
                // corpus/pes2017/reference/command-schema.txt - and its
                // decoder calls strtol on it, so a number here leaves the
                // string empty and the client faults reading through null.
                // Same shape of bug as `SERVER_ENV_AS_TEXT`, so it reuses the
                // same per-title flag.
                if self.server_env_as_text {
                    reply.set_text("state", "0");
                } else {
                    reply.set_num("state", 0);
                }
                empty_list(
                    &mut reply,
                    "used_present_product_id_list",
                    "used_present_product_id_list_num",
                );
            }
            "CMD_GET_SERVER_ENV" => {
                for (field, value) in SERVER_ENV {
                    // PES 2017 parses `proto_opt` as JSON (`Json::Reader::parse`
                    // from the reply handler at `0x35eb7ac`) and later indexes
                    // the root as an object; `"1"` parses to a number and the
                    // first lookup crashes the match session (observed: access
                    // violation reading 0x5, both clients, just after pairing).
                    // An empty object leaves every section at the client's own
                    // defaults (`0x35aee9c`); the value is chosen.
                    if self.server_env_as_text && *field == "proto_opt" {
                        reply.set_text(field, "{}");
                        continue;
                    }
                    if self.server_env_as_text && SERVER_ENV_AS_TEXT.contains(field) {
                        reply.set_text(field, &value.to_string());
                        continue;
                    }
                    reply.set_num(field, *value);
                }
            }
            // A 1v1 plays peer to peer. PES 2017 asks for the relay over TCP
            // (PES 2021 over HTTP) and reads `game_sycom` from a table of `P2P`
            // and `SC`; the `gamerelay` record is read only for `SC`
            // (observed, decoder `0x3f9d20e`, handler `0x3514fa5`).
            //
            // A PES 2017 player in a lobby room is in Team Play: of the
            // client's flow nodes only Team Play's (`Online/MOMLobby/`) send
            // this command, and a quick match's room is not a lobby room
            // (INFERRED, `corpus/pes2017/reference/flow-online-nodes.txt`).
            // Its session is client-server, so it is given the room's relay
            // when one runs. The `gamerelay` record is one record carried as
            // its own MessagePack map, `gamerelay_index`, `port` and `grid`
            // numbers and `ip_addr` text (READ, decoder `0x3f9d20e`).
            "CMD_GET_GAMERELAY" => {
                let relay = self
                    .server_env_as_text
                    .then(|| self.player(request))
                    .flatten()
                    .and_then(|pid| {
                        let room = crate::pes2021_rooms::lobby_room_of_player(pid)?;
                        if self.multi_rooms_only && !crate::pes2021_rooms::in_team_play_room(pid) {
                            return None;
                        }
                        self.team_play_relay.endpoint(room, pid)
                    })
                    .or_else(|| {
                        let pid = self.player(request)?;
                        self.match_relay.endpoint(pid)
                    });
                match relay {
                    Some((host, port)) => {
                        // CHOSEN, as PES 2021's (`pes_service_gate::assets`):
                        // `gamerelay_index` and `grid` 1. `sg_identifier` is
                        // left out; the client keeps its default.
                        let mut record = KvMessage::new();
                        record
                            .set_num("gamerelay_index", 1)
                            .set_text("ip_addr", &host)
                            .set_num("port", i64::from(port))
                            .set_num("grid", 1);
                        reply
                            .set_text("game_sycom", "SC")
                            .set_record("gamerelay", record);
                    }
                    None => {
                        reply.set_text("game_sycom", "P2P");
                    }
                }
            }
            // Answered with `result` alone unless a TURN server is offered, which
            // the client reads as an empty list and carries on with the plain
            // mesh. The login is carried twice, under `turn_account` where the
            // PES 2020 decoder reads it (READ) and at the top level where PES
            // 2021's does (OBSERVED there), because the extra copy costs nothing.
            "CMD_GET_TURN_SERVER_LIST" => {
                if let Some(grant) = self
                    .player(request)
                    .and_then(|pid| self.turn_offer.grant(pid))
                {
                    let mut server = KvMessage::new();
                    server
                        .set_num("zone", 0)
                        .set_text("address", &grant.host)
                        .set_num("port", i64::from(grant.port))
                        .set_num("tls_port", i64::from(grant.tls_port));
                    let mut account = KvMessage::new();
                    account
                        .set_text("id", &grant.id)
                        .set_text("pw", &grant.pw)
                        .set_text("origin", "")
                        .set_text("server_certificate", "")
                        .set_num("server_certificate_data_size", 0);
                    reply
                        .set_list("turn_server_list", vec![server])
                        .set_record("turn_account", account)
                        .set_text("id", &grant.id)
                        .set_text("pw", &grant.pw)
                        .set_text("origin", "")
                        .set_text("server_certificate", "")
                        .set_num("server_certificate_data_size", 0);
                }
            }
            "CMD_GET_MANNER_WARN" => {
                reply.set_num("warn_kind", 0);
            }
            "CMD_GET_MATCH_ANALYZE_ENV" => {
                for field in MATCH_ANALYSIS {
                    reply.set_num(field, 0);
                }
            }
            "CMD_GET_DMM_PLAYERINFO" => {
                reply.set_num("is_present_inbox", 0);
            }
            // No count beside this one; see the note where it is listed in
            // `MENU_COMMANDS`. A deployment with nothing to say sends
            // nothing, which is what these decoders are safe with.
            "CMD_GET_DMM_ONLINE_NEWS" => {
                if let Some(news) = self.online_news.snapshot().as_ref() {
                    news.write_into(&mut reply);
                }
            }
            // The quick-match option screen, written and read back. The client
            // sends all six filters when it leaves the screen and asks for them
            // when it opens it, and this server is only their storage: every
            // value it sends back came from the client that set it.
            //
            // They go back as text because both clients convert all six with
            // `strtol` - PES 2021's field table marks them `:text` and PES
            // 2017's decoder calls the conversion helper on each
            // (**observed**, `corpus/*/reference/command-schema.txt` and
            // `corpus/pes2017/reference/decoder-types.txt`) - so a number
            // leaves the string empty and the client faults converting through
            // null.
            "CMD_SET_QUICKMATCHOPTION" => {
                if let Some(pid) = self.player(request) {
                    self.queue
                        .save_quickmatch_option(pid, quickmatch_option_from(request));
                }
            }
            // A player who has never saved a set gets none of these keys.
            // Nothing establishes what Konami's server answers a first-time
            // player with, and an absent key leaves the client on its own
            // default, which is what "has never chosen a filter" means. A
            // guessed number here would be a filter the player never picked.
            "CMD_GET_QUICKMATCHOPTION" => {
                if let Some(option) = self
                    .player(request)
                    .and_then(|pid| self.queue.quickmatch_option(pid))
                {
                    for (field, value) in option.fields() {
                        // A field the client never sent is a field it does not
                        // get back: these are numbers in text form and none of
                        // them is legitimately empty.
                        if !value.is_empty() {
                            reply.set_text(field, value);
                        }
                    }
                }
            }
            // The identifier the client hangs its match reporting off. Text,
            // because PES 2017 runs it through the same `strtol` helper as the
            // fields above (**observed**,
            // `corpus/pes2017/reference/decoder-types.txt` marks `match_id`
            // text under `CmdGetMatchidResult`), so it is a number in text
            // form. See [`crate::matchmaking::MatchQueue::allocate_match_id`]
            // for why each request gets its own.
            "CMD_GET_MATCHID" => {
                reply.set_text("match_id", &self.queue.allocate_match_id().to_string());
                // Against the phantom the searcher owns the match, and the
                // owner is the one told to upload.
                if self.phantom_opponent {
                    reply.set_text("upload", "YES");
                }
            }
            // The client tells the server what kind of NAT it is behind before
            // it starts searching. Kept against the player id, because two
            // clients that cannot reach each other directly are the ones that
            // will need the relay.
            "CMD_SEND_IPANDPORT_NTL" => {
                if let (Some(pid), Some(nat)) = (self.player(request), request.num("ntl_nat_type"))
                {
                    self.queue.note_nat_type(pid, nat);
                }
            }
            // Joining the queue is the part that is known. Answering with an
            // opponent is not: no capture of a successful pairing exists, and
            // the reply's field names cannot be guessed at. So a paired player
            // is recorded and still answered with `result` alone, which is what
            // an unpaired one gets and what this server has always sent.
            //
            // The introduction itself is `CMD_WATCH_MATCHING`, which the
            // client sends rather than waits for: both generations' schemas
            // list it under `sends`, and a searching client polls it. So it is
            // answered on the asking player's own connection like any other
            // command, and the pairing only has to survive from the join that
            // made it until each half is collected.
            //
            // The values are still placeholders. Their *types* are now taken
            // from the client's own decoder rather than guessed, which is what
            // `crates/pes-era-keyvalue/tests/pairing_types.rs` holds them to,
            // and a field whose type could not be established is left out
            // instead of filled in, because absent keeps the client's default
            // and wrong faults its unpacker.
            "CMD_START_MATCHING" => {
                if let Some(pid) = self.player(request) {
                    let mut constraints = constraints_from(request);
                    // One queue serves every listener (`pes_server` shares it),
                    // and nothing in this request names the title: its
                    // `patch_version` is empty for every client observed. So
                    // the connection's own title is the separator, or two
                    // titles' players would be paired with each other.
                    if let Some(identity) = &self.identity {
                        constraints.build =
                            format!("{}|{}", identity.title().spec().id, constraints.build);
                    }
                    if let Some(pairing) = self.queue.join(pid, constraints) {
                        tracing::info!(
                            home = pairing.home.pid,
                            away = pairing.away.pid,
                            "quick match paired; each half is collected by its own \
                             {} poll",
                            crate::pairing::WATCH_MATCHING,
                        );
                    }
                }
                // READ: PES 2014's decoder reads `try_info` as a record of
                // three numbers (`try_count`, `ping`, `ping_add`), the search
                // tolerances PES 2013's quick match negotiates the same way.
                // CHOSEN: that title's observed defaults, which nothing about
                // this client contradicts.
                if self.pes2014 {
                    let tolerances = crate::menu::QuickMatchTolerances::default();
                    let mut info = KvMessage::new();
                    info.set_num("try_count", tolerances.try_count)
                        .set_num("ping", tolerances.ping)
                        .set_num("ping_add", tolerances.ping_add);
                    reply.set_record("try_info", info);
                }
            }
            // The poll a searching client repeats. Answered with `result`
            // alone while nobody is waiting for them, which is this command's
            // "still searching": the client reads about fifty fields out of a
            // successful one, touches none of them when they are absent, and
            // polls again.
            "CMD_WATCH_MATCHING" => {
                if let Some(pid) = self.player(request) {
                    if let Some(pairing) = self.queue.collect_pairing(pid) {
                        reply = pairing.announce();
                        reply.set_num(crate::envelope::RQID, request.num("rqid").unwrap_or(0));
                    }
                }
            }
            // Leaving is unambiguous, and a player who stops searching has to
            // come out or the next arrival is paired with someone who has gone.
            "CMD_CANCEL_MATCHING" | "CMD_LEAVE_QUICKMATCH" | "CMD_CANCEL_STARTQUICKMATCH" => {
                if let Some(pid) = self.player(request) {
                    self.queue.leave(pid);
                }
            }
            // See `crate::cheat`: off by default, an allowlist of accepted
            // (entry_check_sum, param_check_sum) pairs. Same fields as PES
            // 2013's `CMD_CHECK_CHEAT` (`corpus/pes2017/reference/command-schema.txt`,
            // `corpus/pes2021/reference/command-schema.txt`).
            "CMD_CHECK_CHEAT" => {
                let entry = request.text("entry_check_sum").unwrap_or_default();
                let param = request.text("param_check_sum").unwrap_or_default();
                if !self.cheat.accepts(entry, param) {
                    reply.set_text(
                        crate::envelope::RESULT,
                        crate::envelope::ResultCode::ParamCheckFailed.as_str(),
                    );
                }
            }
            // `result` and nothing else, which is the whole answer the live
            // server gives. `CMD_SEND_IPANDPORT_NTL` is the client telling the
            // server where it is; nothing here keeps it yet.
            _ => {}
        }
        Some(reply)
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
            crate::client_error::report("CMD_CHECK_CHEAT", "INTEGRITY", conn.0, 0, detail);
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

/// Read the matchmaking constraints out of a `CMD_START_MATCHING`.
///
/// Missing fields become empty rather than a default that would pair with
/// anything: a request that does not name a constraint has not agreed to every
/// value of it.
fn constraints_from(request: &KvMessage) -> crate::matchmaking::Constraints {
    let text = |key: &str| request.text(key).unwrap_or_default().to_string();
    crate::matchmaking::Constraints {
        // Empty for every client observed so far: this command carries no
        // version. See `Constraints::build`.
        build: text("patch_version"),
        matching_type: text("matching_type"),
        class_type: text("class_type"),
        use_team_class_type: text("use_team_class_type"),
        ping_level: text("ping_level"),
        rating_level: text("rating_level"),
        pass_level: request.num("pass_level").unwrap_or_default(),
        is_pass_level: text("is_pass_level"),
        is_team_power_lv: text("is_team_power_lv"),
        is_coach_mode: text("is_coach_mode"),
        has_guestplayer: text("has_guestplayer"),
    }
}

/// Read the six quick-match filters out of a `CMD_SET_QUICKMATCHOPTION`.
///
/// Taken as text or as a number, because nothing establishes which of the two
/// the client encodes them in - the field tables name what a request sends
/// without typing it. Either way the stored form is the text the reply has to
/// go back out as.
fn quickmatch_option_from(request: &KvMessage) -> crate::matchmaking::QuickMatchOption {
    crate::matchmaking::QuickMatchOption::from_request(
        request,
        &crate::matchmaking::PES2021_QUICKMATCH_FIELDS,
    )
}

/// Write a list and its count together.
///
/// Never one without the other: a count with no list is what the client walks
/// off the end of, and an omitted empty list is not the same as an empty one.
fn empty_list(reply: &mut KvMessage, list: &str, count: &str) {
    reply.set_num(count, 0);
    reply.set_list(list, Vec::new());
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_server_env_fields_pes2017_converts_itself_go_out_as_text() {
        // The recorded PES 2021 session carries every one of them as a number. PES 2017
        // calls strtol on them, so a number leaves the string empty and the
        // client faults in the C runtime. See `SERVER_ENV_AS_TEXT`.
        let pes2021 = Pes2021MenuHandler::default();
        let reply = pes2021
            .answer(&request("CMD_GET_SERVER_ENV"))
            .expect("answered");
        assert_eq!(reply.num("max_division"), Some(10));
        assert_eq!(reply.num("proto_opt"), Some(1));

        let pes2017 = Pes2021MenuHandler {
            server_env_as_text: true,
            ..Default::default()
        };
        let reply = pes2017
            .answer(&request("CMD_GET_SERVER_ENV"))
            .expect("answered");
        for field in SERVER_ENV_AS_TEXT {
            if SERVER_ENV.iter().any(|(name, _)| name == field) {
                assert!(reply.text(field).is_some(), "{field} must be text");
                assert_eq!(reply.num(field), None, "{field} must not be a number");
            }
        }
        assert_eq!(reply.text("max_division"), Some("10"));

        // And every other field keeps its type.
        assert_eq!(reply.num("trigger_keep_alive"), Some(30));
    }

    #[test]
    fn the_quality_check_task_is_not_told_to_rerun_immediately() {
        // A wait of 0 made the client re-prepare its NTL stack every two
        // seconds in Online Divisions, which broke every pairing there.
        for as_text in [false, true] {
            let handler = Pes2021MenuHandler {
                server_env_as_text: as_text,
                ..Default::default()
            };
            let reply = handler
                .answer(&request("CMD_GET_SERVER_ENV"))
                .expect("answered");
            let wait = reply.num("quality_check_wait_sec").expect("a number");
            assert!(wait >= 60, "got {wait}");
        }
    }

    #[test]
    fn store_transaction_state_goes_out_as_text_for_pes2017_only() {
        // The recorded PES 2021 session carries `state` as a number (observed,
        // corpus/pes2021/reference/online-menu-session.txt). PES 2017's own
        // field table marks it `state:text`, so a number here leaves the
        // string empty and the client faults on `strtol(NULL)`.
        let pes2021 = Pes2021MenuHandler::default();
        let reply = pes2021
            .answer(&request("CMD_GET_STORE_TRANSACTION_STATE"))
            .expect("answered");
        assert_eq!(reply.num("state"), Some(0));
        assert_eq!(reply.text("state"), None);

        let pes2017 = Pes2021MenuHandler {
            server_env_as_text: true,
            ..Default::default()
        };
        let reply = pes2017
            .answer(&request("CMD_GET_STORE_TRANSACTION_STATE"))
            .expect("answered");
        assert_eq!(
            reply.text("state"),
            Some("0"),
            "state must be text for PES 2017"
        );
        assert_eq!(
            reply.num("state"),
            None,
            "state must not be a number for PES 2017"
        );
    }

    /// PES 2017 parses `proto_opt` as JSON and indexes the root as an
    /// object; a number there crashed both clients just after pairing.
    #[test]
    fn pes2017_gets_proto_opt_as_a_json_object_and_a_p2p_relay() {
        let pes2017 = Pes2021MenuHandler {
            server_env_as_text: true,
            ..Default::default()
        };
        let env = pes2017
            .answer(&request("CMD_GET_SERVER_ENV"))
            .expect("answered");
        assert_eq!(env.text("proto_opt"), Some("{}"));
        let pes2021 = Pes2021MenuHandler::default();
        let env = pes2021
            .answer(&request("CMD_GET_SERVER_ENV"))
            .expect("answered");
        assert_eq!(env.num("proto_opt"), Some(1), "PES 2021 keeps its number");
        let relay = pes2017
            .answer(&request("CMD_GET_GAMERELAY"))
            .expect("answered");
        assert_eq!(relay.text("game_sycom"), Some("P2P"));
        assert_eq!(relay.text("result"), Some("NOERR"));
    }

    /// A title whose handler carries a match relay is told to use it for a
    /// player the relay names, and stays peer to peer for one it does not.
    #[test]
    fn a_match_relay_is_named_for_the_player_it_applies_to() {
        let relay = MatchRelay::new(Arc::new(|pid| {
            (pid == 2_233_764_731).then(|| ("192.0.2.9".to_string(), 41009))
        }));
        let handler = Pes2021MenuHandler {
            match_relay: relay,
            ..Default::default()
        };
        let mut ask = request("CMD_GET_GAMERELAY");
        ask.set_num("pid", 2_233_764_731);
        let reply = handler.answer(&ask).expect("answered");
        assert_eq!(reply.text("result"), Some("NOERR"));
        assert_eq!(reply.text("game_sycom"), Some("SC"));
        let record = reply.record("gamerelay").expect("the gamerelay record");
        assert_eq!(record.text("ip_addr"), Some("192.0.2.9"));
        assert_eq!(record.num("port"), Some(41009));
        assert_eq!(record.num("gamerelay_index"), Some(1));
        assert_eq!(record.num("grid"), Some(1));
        ask.set_num("pid", 5);
        let reply = handler.answer(&ask).expect("answered");
        assert_eq!(reply.text("game_sycom"), Some("P2P"));
        assert!(reply.record("gamerelay").is_none());
    }

    /// A handler with a TURN offer names the server and the player's login
    /// under `turn_account` and at the top level; without one the list is
    /// absent, which the client reads as no TURN.
    #[test]
    fn a_turn_offer_is_carried_in_the_server_list_reply() {
        let handler = Pes2021MenuHandler {
            turn_offer: TurnOffer::new(Arc::new(|pid| TurnGrant {
                host: "192.0.2.9".into(),
                port: 3478,
                tls_port: 3478,
                id: format!("1792893600:{pid}"),
                pw: "secret".into(),
            })),
            ..Default::default()
        };
        let mut ask = request("CMD_GET_TURN_SERVER_LIST");
        ask.set_num("pid", 2_233_764_731);
        let reply = handler.answer(&ask).expect("answered");
        assert_eq!(reply.text("result"), Some("NOERR"));
        let servers = reply.list("turn_server_list").expect("the server list");
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].text("address"), Some("192.0.2.9"));
        assert_eq!(servers[0].num("port"), Some(3478));
        assert_eq!(servers[0].num("tls_port"), Some(3478));
        assert_eq!(servers[0].num("zone"), Some(0));
        let account = reply.record("turn_account").expect("the login record");
        assert_eq!(account.text("id"), Some("1792893600:2233764731"));
        assert_eq!(account.text("pw"), Some("secret"));
        assert_eq!(reply.text("id"), account.text("id"));
        let none = Pes2021MenuHandler::default();
        let reply = none.answer(&ask).expect("answered");
        assert_eq!(reply.text("result"), Some("NOERR"));
        assert!(reply.list("turn_server_list").is_none());
        assert!(reply.record("turn_account").is_none());
    }

    /// A PES 2017 player in a lobby room (Team Play) is given the room's
    /// relay as `SC` with the `gamerelay` record; the same player outside a
    /// room, and PES 2021 over TCP, stay peer to peer.
    #[test]
    fn a_pes2017_team_play_room_is_given_its_game_relay() {
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = asked.clone();
        let relay = TeamPlayRelay::new(Arc::new(move |key, pid| {
            seen.lock().unwrap().push((key, pid));
            Some(("192.0.2.7".to_string(), 41007))
        }));
        let pes2017 = Pes2021MenuHandler {
            server_env_as_text: true,
            team_play_relay: relay.clone(),
            ..Default::default()
        };
        let pid = 7_100_017;
        let mut ask = request("CMD_GET_GAMERELAY");
        ask.set_num("pid", pid);

        let reply = pes2017.answer(&ask).expect("answered");
        assert_eq!(
            reply.text("game_sycom"),
            Some("P2P"),
            "in no lobby room: a quick match"
        );
        assert!(reply.record("gamerelay").is_none());

        crate::pes2021_rooms::enter_lobby_room(ConnId(7_100_017), pid, 31);
        let reply = pes2017.answer(&ask).expect("answered");
        assert_eq!(reply.text("result"), Some("NOERR"));
        assert_eq!(reply.text("game_sycom"), Some("SC"));
        let record = reply.record("gamerelay").expect("the gamerelay record");
        assert_eq!(record.num("gamerelay_index"), Some(1));
        assert_eq!(record.text("ip_addr"), Some("192.0.2.7"));
        assert_eq!(record.num("port"), Some(41007));
        assert_eq!(record.num("grid"), Some(1));
        assert_eq!(
            asked.lock().unwrap().as_slice(),
            &[(TeamPlayRelay::match_key(31), pid)]
        );
        // On the wire the record is its own MessagePack map carried as a
        // binary value, the way the decoder (`0x3f9d20e`) unpacks it.
        let body = pes_proto::kv2021::encode_body(&reply);
        let at = body
            .windows(10)
            .position(|w| w == b"\xa9gamerelay")
            .expect("the key")
            + 10;
        assert_eq!(body[at], 0xc4, "a bin 8 value");
        let decoded = pes_proto::kv2021::decode(&body).expect("decodes");
        assert_eq!(
            decoded.record("gamerelay").and_then(|r| r.num("port")),
            Some(41007)
        );

        let pes2021 = Pes2021MenuHandler {
            team_play_relay: relay,
            ..Default::default()
        };
        assert_eq!(
            pes2021.answer(&ask).expect("answered").text("game_sycom"),
            Some("P2P")
        );
    }

    #[test]
    fn current_player_carries_pes2017s_extra_fields_only_for_pes2017() {
        // A recorded session answers this command with only the three
        // player-id spellings (observed,
        // corpus/pes2021/reference/online-menu-session.txt). PES 2017's own
        // field table names about thirty more, which must not leak into a
        // PES 2021 reply the real client never receives them in.
        let pes2021 = Pes2021MenuHandler::default();
        let reply = pes2021
            .answer(&request("CMD_SET_CURRENTPLAYER"))
            .expect("answered");
        for (field, _) in CURRENT_PLAYER_PES2017_NUMBERS {
            assert_eq!(
                reply.num(field),
                None,
                "{field} must be absent for PES 2021"
            );
            assert_eq!(
                reply.text(field),
                None,
                "{field} must be absent for PES 2021"
            );
        }
        for field in CURRENT_PLAYER_TEXT_FLAGS {
            assert_eq!(
                reply.text(field),
                None,
                "{field} must be absent for PES 2021"
            );
        }

        let pes2017 = Pes2021MenuHandler {
            server_env_as_text: true,
            ..Default::default()
        };
        let reply = pes2017
            .answer(&request("CMD_SET_CURRENTPLAYER"))
            .expect("answered");
        for (field, value) in CURRENT_PLAYER_PES2017_NUMBERS {
            if CURRENT_PLAYER_AS_TEXT.contains(field) {
                assert_eq!(
                    reply.text(field),
                    Some(value.to_string().as_str()),
                    "{field}"
                );
                assert_eq!(reply.num(field), None, "{field} must not be a number");
            } else {
                assert_eq!(reply.num(field), Some(*value), "{field}");
            }
        }
        for field in CURRENT_PLAYER_TEXT_FLAGS {
            assert_eq!(reply.text(field), Some("NO"), "{field}");
        }
        // The three spellings the client actually reads back are still sent.
        for field in ["current_player_id", "player_id", "playerid"] {
            assert_eq!(reply.num(field), Some(1), "{field}");
        }
    }
    use super::*;

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, 4)
            .set_text(envelope::MSG, command)
            .set_text(envelope::SVRTYPE, Context::Menu.svrtype());
        m
    }

    #[test]
    fn every_command_the_capture_shows_is_answered() {
        let handler = Pes2021MenuHandler::default();
        for command in MENU_COMMANDS {
            let reply = handler.answer(&request(command)).expect("answered");
            assert_eq!(reply.text(envelope::RESULT), Some("NOERR"), "{command}");
        }
    }

    #[test]
    fn cmd_check_cheat_refuses_a_checksum_not_on_the_allowlist() {
        let handler = Pes2021MenuHandler {
            cheat: crate::cheat::CheatPolicy::allowing([("e1".to_string(), "p1".to_string())]),
            ..Default::default()
        };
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
        let handler = Pes2021MenuHandler::default();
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

    /// Every list goes out beside its count, because a count without a list is
    /// what this client walks off the end of.
    #[test]
    fn no_list_is_sent_without_its_count() {
        let handler = Pes2021MenuHandler::default();
        for (command, list, count) in [
            (
                "CMD_GET_STORE_PRODUCT_LIST",
                "product_list",
                "product_list_num",
            ),
            ("CMD_GET_GAME_TEAM_LIST", "team_list", "team_list_num"),
            (
                "CMD_GET_STORE_TRANSACTION_STATE",
                "used_present_product_id_list",
                "used_present_product_id_list_num",
            ),
        ] {
            let reply = handler.answer(&request(command)).expect("answered");
            assert_eq!(reply.num(count), Some(0), "{command} has no {count}");
            assert!(reply.list(list).is_some(), "{command} has no {list}");
        }
    }

    /// The client asks with a player id and reads it back under three names.
    #[test]
    fn the_current_player_is_named_back_under_every_spelling() {
        let mut ask = request("CMD_SET_CURRENTPLAYER");
        ask.set_num("pid", 141458799);
        let reply = Pes2021MenuHandler::default()
            .answer(&ask)
            .expect("answered");
        for field in ["current_player_id", "player_id", "playerid"] {
            assert_eq!(reply.num(field), Some(141458799), "{field}");
        }
    }

    /// With nothing configured, `CMD_GET_DMM_ONLINE_NEWS` carries `result`
    /// alone, which is this command's own "no news" (no count, no empty
    /// record). Once an operator sets one, the next request carries it,
    /// which is the live-feed contract [`OnlineNewsFeed`] exists for.
    #[test]
    fn the_online_news_record_appears_once_the_feed_is_set() {
        let handler = Pes2021MenuHandler::default();
        let bare = handler
            .answer(&request("CMD_GET_DMM_ONLINE_NEWS"))
            .expect("answered");
        assert_eq!(bare.len(), 3, "no news configured: {}", bare.to_payload());

        handler.online_news.set(Some(NewsInfo {
            announce_id: 1,
            begin_date: 100,
            end_date: 200,
            text: "Maintenance Sunday".into(),
            category: "SYSTEM".into(),
        }));
        let reply = handler
            .answer(&request("CMD_GET_DMM_ONLINE_NEWS"))
            .expect("answered");
        let record = reply.record("news_info").expect("a news_info record");
        assert_eq!(record.text("text"), Some("Maintenance Sunday"));
        assert_eq!(record.num("announce_id"), Some(1));
    }

    /// The commands that carry nothing but a result carry nothing but a
    /// result: a field invented here is a field the client did not ask for.
    #[test]
    fn an_acknowledged_command_invents_no_fields() {
        for command in ACKNOWLEDGED_ONLY {
            let reply = Pes2021MenuHandler::default()
                .answer(&request(command))
                .expect("answered");
            assert_eq!(
                reply.len(),
                3,
                "{command} should carry msgid, rqid and result only: {}",
                reply.to_payload(),
            );
        }
    }

    /// The option screen round-trips through the server: what the client saved
    /// is what it reads back, and as the text both clients convert with
    /// `strtol`.
    #[test]
    fn the_quickmatch_filters_the_client_saved_go_back_as_the_text_it_converts() {
        let handler = Pes2021MenuHandler::default();

        // Before the client has saved anything, none of the six keys is sent:
        // nothing establishes a first-time player's values, and absent leaves
        // the client on its own defaults.
        let mut ask = request("CMD_GET_QUICKMATCHOPTION");
        ask.set_num("pid", 77);
        let reply = handler.answer(&ask).expect("answered");
        assert_eq!(reply.len(), 3, "{}", reply.to_payload());

        let mut save = request("CMD_SET_QUICKMATCHOPTION");
        save.set_num("pid", 77);
        // The client is free to send either wire type; both must come back as
        // text, because that is the only one it can read.
        save.set_text("is_pass_level", "1")
            .set_num("rating_level", 2)
            .set_text("ping_level", "3")
            .set_num("team_class", 4)
            .set_text("is_league", "5")
            .set_num("is_team_power_lv", 6);
        let saved = handler.answer(&save).expect("answered");
        assert_eq!(saved.len(), 3, "saving carries a result and nothing else");

        let reply = handler.answer(&ask).expect("answered");
        for (field, value) in [
            ("is_pass_level", "1"),
            ("rating_level", "2"),
            ("ping_level", "3"),
            ("team_class", "4"),
            ("is_league", "5"),
            ("is_team_power_lv", "6"),
        ] {
            assert_eq!(reply.text(field), Some(value), "{field}");
            assert_eq!(reply.num(field), None, "{field} must not be a number");
        }
    }

    /// A player on another connection has their own filters, which is what
    /// keeping them against the player id rather than the connection buys.
    #[test]
    fn saved_filters_belong_to_the_player_not_the_connection() {
        let queue = crate::matchmaking::MatchQueue::default();
        let one = Pes2021MenuHandler {
            queue: queue.clone(),
            ..Default::default()
        };
        let two = Pes2021MenuHandler {
            queue,
            ..Default::default()
        };

        let mut save = request("CMD_SET_QUICKMATCHOPTION");
        save.set_num("pid", 77).set_text("ping_level", "3");
        one.answer(&save);

        let mut ask = request("CMD_GET_QUICKMATCHOPTION");
        ask.set_num("pid", 77);
        assert_eq!(
            two.answer(&ask).expect("answered").text("ping_level"),
            Some("3")
        );

        ask.set_num("pid", 78);
        let other = two.answer(&ask).expect("answered");
        assert_eq!(other.len(), 3, "a different player has saved nothing");
    }

    /// `match_id` is a number in text form: PES 2017 runs it through the same
    /// `strtol` helper as every other converted field, so a number leaves its
    /// string empty.
    #[test]
    fn the_match_id_goes_out_as_text() {
        let handler = Pes2021MenuHandler::default();
        let first = handler
            .answer(&request("CMD_GET_MATCHID"))
            .expect("answered");
        assert_eq!(
            first.text("match_id"),
            Some("1"),
            "ids start at 1, not at the client's zero"
        );
        assert_eq!(first.num("match_id"), None, "match_id must not be a number");

        let second = handler
            .answer(&request("CMD_GET_MATCHID"))
            .expect("answered");
        assert_eq!(second.text("match_id"), Some("2"), "each one is its own");
    }

    /// The searching screen polls this. Answered, and answered with nothing but
    /// a result, which is what says the search is still running.
    #[test]
    fn polling_for_an_opponent_is_answered_rather_than_ignored() {
        let reply = Pes2021MenuHandler::default()
            .answer(&request("CMD_WATCH_MATCHING"))
            .expect("answered");
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
        assert_eq!(
            reply.len(),
            3,
            "an empty pairing body is not a pairing: {}",
            reply.to_payload()
        );
    }

    /// Every command the matchmaking path sends is answered by this handler
    /// rather than by the discovery switch, which a deployment must not need.
    #[test]
    fn the_matchmaking_path_needs_no_discovery_mode() {
        for command in [
            "CMD_JOIN_ONLINE_MODE",
            "CMD_GET_QUICKMATCHOPTION",
            "CMD_SET_QUICKMATCHOPTION",
            "CMD_START_MATCHING",
            "CMD_WATCH_MATCHING",
            "CMD_GET_MATCHID",
            "CMD_SEND_MATCHING_RESULT",
            "CMD_CANCEL_MATCHING",
            "CMD_GET_URGENT_ANNOUNCEMENT",
            "CMD_GET_MAINTENANCE_INFO",
            "CMD_CHECK_CHEAT",
            "CMD_GET_STEAM_REPAYMENT",
            "CMD_SEND_LOG",
        ] {
            assert!(MENU_COMMANDS.contains(&command), "{command} is not claimed");
            assert!(
                Pes2021MenuHandler::default()
                    .answer(&request(command))
                    .is_some(),
                "{command}"
            );
        }
    }

    /// Both contexts, on one connection, because that is how the client sends
    /// them.
    #[test]
    fn this_handler_serves_the_two_contexts_the_client_uses() {
        assert!(Pes2021MenuHandler::default().serves(Context::Menu));
        assert!(Pes2021MenuHandler::default().serves(Context::Account));
        assert!(!Pes2021MenuHandler::default().serves(Context::Gate));
    }
}
