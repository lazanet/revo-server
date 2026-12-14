//! Every command the client knows, and what to do with one nobody has mapped.
//!
//! The published reverse engineering enumerated the whole command set out of the
//! binary: **160 requests and 37 asynchronous pushes**, read from the two name
//! tables the client's command factory matches against. That is the universe, so
//! a command outside it is not a command this generation has.
//!
//! Most of them have no documented response. The decompile resolved the request
//! side broadly and the response side hardly at all, and there is no reference
//! server for this generation to probe. So the question this module answers is
//! what to send back for a command nobody has mapped, given that **not answering
//! is the one thing that must not happen**.
//!
//! # The rule, and why it is not "always succeed"
//!
//! It depends on whether the command changes anything.
//!
//! | Kind | Answer | Why |
//! |---|---|---|
//! | Read-only: `GET`, `CHECK`, `SEARCH` | `NOERR`, no fields | "Nothing here" is a legitimate state. An empty friend list is a real answer to a client asking for one |
//! | Everything else | `ERR_REFUSED` | Claiming success for a change that did not happen is a lie the client acts on |
//!
//! The second row is the important one. Answering `CMD_DEL_FRIEND` with success
//! removes the friend from the client's own list and nowhere else, so they come
//! back at the next login with nothing to explain it. A refusal shows the player
//! an error, which is true.
//!
//! # What this is not
//!
//! Implementation. A command answered from this table is answered by a rule
//! rather than from any knowledge of what it does, and
//! [`crate::service::Fidelity::Unmapped`] is what says so. The point is that a
//! client gets a defined answer to all 160 rather than to the 35 that have
//! handlers, and that the coverage report can tell the two apart.

use std::sync::OnceLock;

use pes_proto::KvMessage;

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::handshake::{self, Handshake};
use crate::service::{ContextHandler, Fidelity};
use pes_world::command::Message;
use pes_world::{Command, ConnId};

/// Which way a command travels.
///
/// **A watch travels both ways**, which the first version of this enum got
/// wrong. The published inventory lists the `CMD_WATCH_*` family as "Output",
/// meaning the server sends them, and that is true of the interesting half. It
/// is not the whole story: the client **sends the same name first** to arm the
/// watch, and the server answers it whenever the event happens, possibly many
/// times. That is exactly the parked-request model in `pes_runtime::parked`, and
/// the decompile's per-command table confirms it by listing a request field for
/// `CMD_WATCH_ROOMPLAYERLIST`.
///
/// So a watch is a name this server both receives and sends, and treating the
/// two as exclusive meant refusing a client that was arming one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Client asks, server answers once.
    Request,
    /// Client arms once, server answers whenever the event happens.
    Watch,
}

/// Whether answering a command with success would be a claim about state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Asks a question. Success with no fields means "nothing here".
    ReadOnly,
    /// Changes something. Success would be a claim, so an unmapped one is
    /// refused instead.
    Mutating,
}

/// Verbs that only ask.
///
/// Taken from the command names' second word, which is consistent across the
/// whole set: every command is `CMD_<VERB>_<SUBJECT>`.
const READ_ONLY_VERBS: &[&str] = &["GET", "CHECK", "SEARCH"];

/// Commands that change nothing despite their verb.
///
/// `CMD_DISCONNECT` is a client saying it is leaving. Refusing it as an unmapped
/// mutation is both wrong and visible: the recorded session acknowledges it, and on the
/// gate it answers with the server list. It reaches the catalog only when the
/// context ahead of it has nothing to add.
///
/// `CMD_SEND_HEARTBEAT` is a client saying it is still there. Its `SEND` verb
/// made it a mutation, so every context without an explicit entry for it
/// refused one - a retail PES 2013 got `ERR_REFUSED` to every heartbeat it
/// sent the ACCOUNT service while the MENU service answered the same command
/// with `NOERR` (observed). It carries nothing back and changes nothing here.
///
/// # Reports are not mutations
///
/// The heartbeat is one of a family, and [`effect_of`]'s verb rule cannot tell
/// them apart from the rest of `CMD_SEND_*`. The distinction that matters is not
/// the verb but whether the client will read back what it just told the server:
///
/// - `CMD_DEL_FRIEND` is a mutation. Success is a claim, the client stores it,
///   and the friend is back at the next login with nothing to explain it. That
///   is the case the refusal rule was written for, and those commands are now
///   routed to the World instead - see [`crate::bridge::BRIDGED`].
/// - `CMD_SEND_PCSPEC`, `CMD_SEND_P2PSTATUS`, `CMD_SEND_P2PFAILED`,
///   `CMD_SEND_ALIVE` and `CMD_SEND_NOTICE` are reports. The client is telling
///   the server something about itself and nothing is fed back for it to
///   observe. Acknowledging one is true: it did arrive. Refusing it is not more
///   honest, it just stops the client.
///
/// `CMD_SEND_ABNORMALEND` is the awkward one and is listed with them. It reports
/// a match that ended badly, which *is* a durable fact and ought to become a
/// `MatchAbandoned` event - the World models it. Until something routes it, the
/// fact is lost either way, and a refusal loses it while also stopping the
/// client. That is a gap in this server, not a claim to the client.
const ACKNOWLEDGED: &[&str] = &[
    "CMD_DISCONNECT",
    // Reports. See this constant's doc comment.
    "CMD_SEND_HEARTBEAT",
    "CMD_SEND_PCSPEC",
    "CMD_SEND_P2PSTATUS",
    "CMD_SEND_P2PFAILED",
    "CMD_SEND_ALIVE",
    "CMD_SEND_NOTICE",
    "CMD_SEND_ABNORMALEND",
    // A report: whether the player has a myPES account (`is_mypes_accounted`),
    // sent by PES 2013 after its menu login. Refused, it stops the client on
    // "An unexpected problem has occurred" (observed).
    "CMD_SET_MYPES",
    // The player choosing a home city's Open Community (`city_id`), the
    // first-time flow PES 2013 runs when CMD_GET_JOINEDCOMMULIST lists no
    // DEFAULT_COMMU record. With a World, `crate::pes2013_commu` answers it
    // ahead of this, keeps the city and reports it back in that list. Here it
    // is only the stateless lobby's answer, which keeps nothing: a refusal
    // would stop the client on "An unexpected problem has occurred"
    // (observed) before it reaches the lobby.
    "CMD_SET_DEFAULT_COMMU",
    // The match host's side assignment (`envlist=[{sideLeader,side,pid}]`),
    // sent right after the entry gate passes. Its reply has no consumer in the
    // client (FUN_00630620 builds it; nothing reads a field back), and a
    // refusal makes the client withdraw its entry and abandon the match
    // (observed). SEAM: the sides belong in the World's match state, where
    // the other player's client would learn them.
    "CMD_SET_GAMEMEMBERENV",
    // Queued by the match object together with CMD_SET_GAMEMEMBERENV
    // (0xb49ba0) and sent with no fields; only `result` is read. A refusal
    // sends the client's machine to CMD_SEND_ABNORMALEND (observed). SEAM:
    // like the member env, the World's match state is where it belongs.
    "CMD_SET_GAMEMEMBER",
    // What happens in a match, reported by the host as it happens: the teams
    // chosen, the sides, the phase, each goal, playing time, the saved game
    // plan. None of their replies has a field the client reads back, and a
    // refusal of the first of them, CMD_SET_GAMETEAM, made a two-client match
    // abandon at kickoff (observed). SEAM: route them to the World's match
    // state (Command::ReportGoal, ReportMatchState, ...), which is where match
    // results and statistics belong; for now they are acknowledged and lost.
    "CMD_SET_GAMETEAM",
    "CMD_SET_GAMESIDE",
    "CMD_CHANGE_GAMEPHASE",
    "CMD_ADD_SCORE",
    "CMD_SET_GAMEPLAYER_PLAYTIME",
    "CMD_SET_GAMEPLAN",
    // Sent by each player (with its own `pid`) when the post-match screens
    // close. Refused, both clients report CMD_SEND_ABNORMALEND and show "An
    // unexpected problem has occurred" at the end of a match that finished
    // normally (observed). The client's table names only ERR_DATABASE and
    // ERR_NOTINROOM for it and reads nothing back. The World ends the
    // player's part in the match as a side effect; see
    // `crate::pes2013_match`.
    "CMD_LEAVE_GAME",
    // The rest of the in-game event machine's reports (0x6460f0): fouls and
    // cards, the three ways a match ends early, and the reply a forfeit asks
    // for. Any reply but NOERR is fatal to the match. What the World keeps of
    // them goes as a side effect; see `crate::pes2013_match`.
    "CMD_ADD_FOUL",
    "CMD_SEND_GIVEUP",
    "CMD_SET_INJURYGAMEEND",
    "CMD_SET_FORFEITEDGAMEEND",
    "CMD_REQ_FORFEITEDGAME_REPLY",
    // The community commands this client actually sends (the rest of the
    // COMMU vocabulary is in its kind table and nowhere in its code; see
    // docs/pes2013-live-commands.md). Each reply is read for `result` only
    // (0x59a770 / 0x59a880). SET_COMMU_OPTION's description also reaches the
    // World's group comment, as a side effect.
    // SEAM: the current community (SET/RESET_CURRENT_COMMU) is kept by the
    // client, not here; the community's password and card visibility from
    // SET_COMMU_OPTION have no World field; SET_COMMU_MATCHINFO's six match
    // statistics are not recorded.
    "CMD_SET_CURRENT_COMMU",
    "CMD_RESET_CURRENT_COMMU",
    "CMD_JOIN_COMMU_MODE",
    "CMD_LEAVE_COMMU_MODE",
    "CMD_SET_COMMU_OPTION",
    "CMD_SET_COMMU_MATCHINFO",
    // Lobby and post-match commands whose replies are read for `result` only
    // (docs/pes2013-live-commands.md). With a World, the votes, the
    // evaluation and widget matching are answered ahead of this by
    // `crate::pes2013_teamrank`, which keeps and pairs them. SEAM: the rest
    // are not recorded: the quick-match start hope and the Konami id change.
    "CMD_SEND_NICE",
    "CMD_SEND_NICE_TEAMRANK",
    "CMD_SET_TEAMRANK_EVALUATION",
    "CMD_SET_TEAMDATALOADED",
    "CMD_SET_KONAMIID",
    "CMD_CANCEL_DECIDE_QUICKMATCH",
    "CMD_SEND_QUICK_GAMEBEGINNING_HOPE",
    "CMD_CANCEL_QUICK_GAMEBEGINNING_HOPE",
    "CMD_START_WIDGET_MATCHING",
    "CMD_CANCEL_WIDGET_MATCHING",
    // Competition league and invite-session commands read for `result` only
    // (docs/pes2013-live-commands.md). With a World, leaving and the team
    // are answered ahead of this by `crate::pes2013_compe`, which runs the
    // competitions. SEAM: no invite session is run.
    "CMD_JOIN_COMPLG_MODE",
    "CMD_LEAVE_COMPLG_MODE",
    "CMD_LEAVE_COMPLG",
    "CMD_SET_COMPLG_TEAM",
    "CMD_START_SESSION",
    "CMD_READY_START_SESSION",
    // Entering and leaving PES 2012's Final Highlights viewer, sent with no
    // fields. Each reader checks `result` against NOERR and reads no key; a
    // refusal falls to the generic dialog "An error has occurred." on the way
    // in and again on the way out (READ, senders 0x607c00 and 0x607e30;
    // OBSERVED; docs/pes2012-top-menu.md). PES 2013 never sends either.
    "CMD_JOIN_DIGEST",
    "CMD_LEAVE_DIGEST",
];

/// PES 2013 commands whose every reply reader reads `result` alone, or
/// nothing at all, with the reader. With [`CatalogHandler::with_schema`] for
/// PES 2013 the catalog's acknowledgement of these is complete.
///
/// OBSERVED (static, `pes13-online.bin`, read 2026-10-02): each address is
/// the reply reader of one sender, and every sender of the command was found.
/// `0x589650` is the `result != "NOERR"` test. The in-game event machine
/// `0x6460f0` sends a report on its handle `+0x538` and in state 2 reads
/// `result` only (`0x647a85`): anything but NOERR sends
/// `CMD_SEND_ABNORMALEND` and abandons the match (`docs/pes2013-in-match.md`).
pub const PES2013_READ_FOR_RESULT_ALONE: &[(&str, &str)] = &[
    ("CMD_ADD_FOUL", "0x6460f0 state 2 (0x647a85)"),
    ("CMD_ADD_SCORE", "0x6460f0 state 2 (0x647a85)"),
    ("CMD_CHANGE_GAMEPHASE", "0x6460f0 state 2 (0x647a85)"),
    ("CMD_SET_GAMETEAM", "0x6460f0 state 2 (0x647a85)"),
    ("CMD_SET_GAMEPLAYER_PLAYTIME", "0x6460f0 state 2 (0x647a85)"),
    ("CMD_SEND_GIVEUP", "0x6460f0 state 2 (0x647a85)"),
    ("CMD_SET_INJURYGAMEEND", "0x6460f0 state 2 (0x647a85)"),
    ("CMD_SEND_ABNORMALEND", "0x6460f0 state 2 (0x647a85); after a failed report, state 4 (0x647b3c) reads nothing"),
    ("CMD_LEAVE_GAME", "0x6460f0 state 2 (0x647a85); entry scene poll 0x61c3a0 -> 0x61ba60 (0x61bb71)"),
    (
        "CMD_SET_FORFEITEDGAMEEND",
        "0x6460f0 state 2 (0x647a85); quick match 0x62e704; team rank 0x6a4224 and 0x6a1ca9",
    ),
    (
        "CMD_REQ_FORFEITEDGAME_REPLY",
        "0x6460f0 state 5 (0x647b6d); 0x6a1da0; 0x62e763 and 0x6a4283 read nothing",
    ),
    ("CMD_SET_GAMEMEMBERENV", "0x6460f0 state 2 (0x647a85); quick-match owner 0x6305b0 (0x6305c7)"),
    ("CMD_SET_GAMEMEMBER", "0x6460f0 state 2 (0x647a85); quick-match owner 0x6301b0 (0x6301c7)"),
    ("CMD_SET_COMMU_MATCHINFO", "0x6460f0 state 2 (0x647a85); post-match unit 0x689a90 (0x689c9c)"),
    ("CMD_SET_GAMESIDE", "entry scene poll 0x61be40 -> 0x61ba60 (0x61bb71)"),
    ("CMD_SET_TEAMDATALOADED", "entry scene poll 0x61bc20 -> 0x61ba60 (0x61bb71)"),
    ("CMD_CANCEL_DECIDE_QUICKMATCH", "0x62caf0 reads nothing"),
    ("CMD_SEND_QUICK_GAMEBEGINNING_HOPE", "0x62bc80 state 2 reads nothing"),
    ("CMD_CANCEL_QUICK_GAMEBEGINNING_HOPE", "0x62bd60 state 2 reads nothing"),
    ("CMD_SEND_P2PFAILED", "0x620820 (0x6208af) discards the result"),
    ("CMD_SEND_P2PSTATUS", "0x621e80 (0x621f0f) discards the result"),
    ("CMD_SEND_ALIVE", "handle +0x290 of 0x622b00 is never read"),
    (
        "CMD_SEND_NOTICE",
        "session module 0x5572b0 (result against NOERR, 0x589640; else the error 0x556ba0); room barrier 0x6a6dc0 reads nothing",
    ),
    ("CMD_SET_CURRENT_COMMU", "0x561620 -> 0x59a880"),
    ("CMD_RESET_CURRENT_COMMU", "0x561680 -> 0x59a880"),
    ("CMD_SET_COMMU_OPTION", "0x561750"),
    ("CMD_JOIN_COMMU_MODE", "0x57cef0 state 2 discards the result"),
    ("CMD_LEAVE_COMMU_MODE", "0x57d120 state 2 discards the result"),
    ("CMD_JOIN_COMPLG_MODE", "0x66d9f0 state 2 discards the result"),
    ("CMD_LEAVE_COMPLG_MODE", "0x683290 state 2 discards the result"),
    ("CMD_GET_COMPLG_PLAYOFF_PLAY_OK", "poll 0x5b1c90 reads nothing"),
    // Jobs whose slot 5 (0x589860) is the owning scene's only test of the
    // reply: `result` against NOERR.
    ("CMD_SET_MYPES", "job 0x66d7a0 reads nothing; slot 5 0x589860"),
    ("CMD_SET_KONAMIID", "job 0x649c90 keeps a refused `result` for its dialog (0x649bd0)"),
    ("CMD_CHECK_STRING", "job 0x64a870 reads nothing; the scene compares `result` with ERR_INVALIDLETTER (0x64a6d0)"),
    ("CMD_WATCHEND_LOBBY_MATCH_LIST", "job 0x686180 reads nothing; both outcomes of 0x57c100 leave the same way"),
];

/// Whether [`CatalogHandler::answer`] acknowledges `command`: every watch,
/// and every request that only asks.
fn acknowledges(command: &str) -> bool {
    match direction_of(command) {
        Some(Direction::Watch) => true,
        Some(Direction::Request) => effect_of(command) == Effect::ReadOnly,
        None => false,
    }
}

/// Whether a command asks or changes.
///
/// Defaults to [`Effect::Mutating`] for a name that does not parse, which is the
/// cautious direction: a command this does not understand is refused rather than
/// answered with a success it cannot justify.
pub fn effect_of(command: &str) -> Effect {
    if ACKNOWLEDGED.contains(&command) {
        return Effect::ReadOnly;
    }
    match command
        .strip_prefix("CMD_")
        .and_then(|rest| rest.split('_').next())
    {
        Some(verb) if READ_ONLY_VERBS.contains(&verb) => Effect::ReadOnly,
        _ => Effect::Mutating,
    }
}

/// Every request the client can send.
///
/// # Where the names come from
///
/// This began as the PES 2021 decompile's set. It is now that set plus every
/// command name extracted from the PES 2013 client's own binary that was not
/// already in it - eighty-five of them, in
/// `corpus/pes2013/reference/command-requests.txt`.
///
/// **A name missing here is not inert.** [`direction_of`] returns `None` for it,
/// [`CatalogHandler::answer`] returns `None`, nothing else in the chain claims
/// it, and the service answers `ERR_REFUSED`. That is how `CMD_GET_SERVER_ENV`
/// stopped a retail PES 2013 dead at "An unexpected problem has occurred while
/// communicating with the PES2013 server": the command was implemented nowhere
/// *and* unknown here, so the seam that exists to give an unmapped command a
/// defined answer never ran. Ninety-six of the client's own names were in that
/// state. Forty-seven of them are reads, which now get the empty success this
/// module's rule prescribes instead of a refusal.
///
/// The rest are mutations, and they are still refused - deliberately, for the
/// reason [`Effect`] gives. Listing them changes nothing about their answer and
/// everything about whether this table can be trusted to say what the client
/// sends.
///
/// Sorted, so [`is_request`] can binary search.
pub const REQUESTS: &[&str] = &[
    "CMD_ACK_ML_MARKET_PRICE",
    "CMD_ADD_BLACKLIST",
    "CMD_ADD_COMPLG_RESULTS",
    "CMD_ADD_FOUL",
    "CMD_ADD_ML_EVENT_COMPE_TEST",
    "CMD_ADD_ML_MARKET_CHECKLIST",
    "CMD_ADD_SCORE",
    "CMD_APPLY_COMMU_MATCH",
    "CMD_APPLY_COMMU_VERSUSMATCH",
    "CMD_AUTH_GAMEID",
    "CMD_AUTH_NPTICKET",
    "CMD_BUY_ML_MARKET_GAMEPLAYER",
    "CMD_CANCEL_COMMU_MATCH",
    "CMD_CANCEL_DECIDE_QUICKMATCH",
    "CMD_CANCEL_QUICK_GAMEBEGINNING_HOPE",
    "CMD_CANCEL_STARTQUICKMATCH",
    "CMD_CANCEL_STARTQUICKMATCH_NTL",
    "CMD_CANCEL_WIDGET_MATCHING",
    "CMD_CHANGE_GAMEPHASE",
    "CMD_CHANGE_ROOMNAME",
    "CMD_CHECK_CHEAT",
    "CMD_CHECK_STRING",
    "CMD_CHECK_STUN",
    "CMD_COMMON_HTTP",
    "CMD_COMMON_REQWATCH",
    "CMD_COMMON_SENDRECV",
    "CMD_COMMON_WATCH",
    "CMD_CONNECT_SVR",
    "CMD_CREATEJOIN_ROOM",
    "CMD_CREATE_COMMU",
    "CMD_CREATE_COMMU_LEAGUE",
    "CMD_CREATE_COMPLG",
    "CMD_CREATE_ML_MYTEAM",
    "CMD_CREATE_PLAYER",
    "CMD_DECIDE_ML_MYTEAM_PLAYER",
    "CMD_DELETE_ML_MARKET_CHECKLIST",
    "CMD_DELETE_ML_MYTEAM",
    "CMD_DEL_BLACKLIST",
    "CMD_DEL_COMMU",
    "CMD_DEL_COMMU_LEAGUEMEMBER",
    "CMD_DEL_COMMU_MEMBER",
    "CMD_DEL_FRIEND",
    "CMD_DEL_FRIENDREQ",
    "CMD_DEL_INVITATION",
    "CMD_DEL_PLAYER",
    "CMD_DEL_SENDSHORTMAIL",
    "CMD_DEL_SHORTMAIL",
    "CMD_DISCONNECT",
    "CMD_DOWNLOAD_AD",
    "CMD_END_COMMU_LEAGUE",
    "CMD_END_COMPLG_WATCHING",
    "CMD_ENTRY_COMMU_LEAGUECELL",
    "CMD_ENTRY_GAME",
    "CMD_EXTEND_ML_MARKET_GAMEPLAYER",
    "CMD_GET_AVATAR",
    "CMD_GET_AVATAR_HTTP",
    "CMD_GET_BEGINNERRATING",
    "CMD_GET_BLACKLIST",
    "CMD_GET_BLOCKLIST",
    "CMD_GET_COMMUSEASONRESULT",
    "CMD_GET_COMMU_ASSISTRANKING",
    "CMD_GET_COMMU_CARD",
    "CMD_GET_COMMU_CARDLIST",
    "CMD_GET_COMMU_COMPERANKING",
    "CMD_GET_COMMU_COMPERESULT",
    "CMD_GET_COMMU_COMPETEAMINFO",
    "CMD_GET_COMMU_CONTRIBUTIONLIST",
    "CMD_GET_COMMU_CONTRIBUTIONRANKING",
    "CMD_GET_COMMU_CONTRIBUTIONRESULT",
    "CMD_GET_COMMU_GAMEINFO",
    "CMD_GET_COMMU_GOALRANKING",
    "CMD_GET_COMMU_INDUCEMENT",
    "CMD_GET_COMMU_INFO",
    "CMD_GET_COMMU_LEAGUEENTRYCELLINFO",
    "CMD_GET_COMMU_LEAGUELIST",
    "CMD_GET_COMMU_LEAGUE_MEMBER_COUNT",
    "CMD_GET_COMMU_MATCH_RANK",
    "CMD_GET_COMMU_MEMBERLIST",
    "CMD_GET_COMMU_MEMBERRANKING",
    "CMD_GET_COMMU_MEMBERSRESULTS",
    "CMD_GET_COMMU_MEMBERSRESULTSLIST_VS",
    "CMD_GET_COMMU_MEMBERSRESULTS_VS",
    "CMD_GET_COMMU_OVERALLRANKING",
    "CMD_GET_COMMU_PASTLEAGUELIST",
    "CMD_GET_COMMU_PASTLEAGUERESULT",
    "CMD_GET_COMMU_PLAYEREVALUATIONRANKING",
    "CMD_GET_COMMU_REMOVAL",
    "CMD_GET_COMMU_SEASONINFO",
    "CMD_GET_COMMU_SEASONRESULTLIST",
    "CMD_GET_COMMU_TEAM",
    "CMD_GET_COMMU_TEAMCOMPLETEINFO",
    "CMD_GET_COMMU_TEAMLIST",
    "CMD_GET_COMMU_TEAMRANKING",
    "CMD_GET_COMMU_TEAMRANK_TOP100",
    "CMD_GET_COMMU_TEAMRESULTS",
    "CMD_GET_COMMU_TEAMRESULTS_VS",
    "CMD_GET_COMMU_TOTALOVERALLRANKING",
    "CMD_GET_COMMU_TOTALRESULT",
    "CMD_GET_COMPLETEDWINTEAMLIST",
    "CMD_GET_COMPLG_ASSISTRANKING",
    "CMD_GET_COMPLG_COMMENDATION_DATA",
    "CMD_GET_COMPLG_DIGESTLIST",
    "CMD_GET_COMPLG_GOALRANKING",
    "CMD_GET_COMPLG_INFO",
    "CMD_GET_COMPLG_KIND_LIST",
    "CMD_GET_COMPLG_LIST",
    "CMD_GET_COMPLG_MATCH_START_TIME",
    "CMD_GET_COMPLG_MYENTRY_COMPEID",
    "CMD_GET_COMPLG_MYRESULTS",
    "CMD_GET_COMPLG_PLAYOFF_MATCH",
    "CMD_GET_COMPLG_PLAYOFF_MATCH_NTL",
    "CMD_GET_COMPLG_PLAYOFF_PLAY_OK",
    "CMD_GET_COMPLG_PLAYOFF_RESULTS",
    "CMD_GET_COMPLG_PRE_RESULTS",
    "CMD_GET_COMPLG_TEAMRANKING",
    "CMD_GET_COMPLG_TEAM_DATA",
    "CMD_GET_COMPLG_TITLEHOLDER",
    "CMD_GET_COMPLG_TOURNAMENT",
    "CMD_GET_DIVISIONUPDATE",
    "CMD_GET_EULA",
    "CMD_GET_FD_GAMERESULTS",
    "CMD_GET_FRIENDLIST",
    "CMD_GET_FRIENDREQ",
    "CMD_GET_FRIEND_PES_INFO",
    "CMD_GET_GAMEADDPOINT",
    "CMD_GET_GAMEPLAN",
    "CMD_GET_GAMERESULTS",
    "CMD_GET_HTTP",
    "CMD_GET_INFORMATIONLIST",
    "CMD_GET_INVITEHISTORY",
    "CMD_GET_IPANDPORT",
    "CMD_GET_IPANDPORT_NTL",
    "CMD_GET_JOINEDCOMMULIST",
    "CMD_GET_KONAMIID",
    "CMD_GET_LASTLOGINMATCHESRESULT",
    "CMD_GET_LEGENDS_RANKING_BYID",
    "CMD_GET_LOBBYINFO",
    "CMD_GET_LOBBYLIST",
    "CMD_GET_MATCHID",
    "CMD_GET_MATCHREJECTLIST",
    "CMD_GET_ML_COMPE_GAMEPLAYERLIST",
    "CMD_GET_ML_COMPE_PRIZE",
    "CMD_GET_ML_DIVISION",
    "CMD_GET_ML_DIVISIONRANKING",
    "CMD_GET_ML_DIVISIONRANKING_BYID",
    "CMD_GET_ML_EVENTLIST",
    "CMD_GET_ML_GAMERESULTS",
    "CMD_GET_ML_MARKET_CHECKLIST",
    "CMD_GET_ML_MARKET_ENV",
    "CMD_GET_ML_MARKET_GAINRANKING",
    "CMD_GET_ML_MARKET_GAMEPLAYERHISTORY",
    "CMD_GET_ML_MARKET_POPULARRANKING",
    "CMD_GET_ML_MARKET_PRICERANKING",
    "CMD_GET_ML_MATCHEXPENSE",
    "CMD_GET_ML_MATCHINCOME_INFO",
    "CMD_GET_ML_MATCHRECORD",
    "CMD_GET_ML_MYRANKING",
    "CMD_GET_ML_MYTEAM",
    "CMD_GET_ML_MYTEAM_EVENTLIST",
    "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST",
    "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST_OLD",
    "CMD_GET_ML_MYTEAM_HISTORY",
    "CMD_GET_ML_MYTEAM_PLAYER_RATING",
    "CMD_GET_ML_NEWS_LIST",
    "CMD_GET_ML_PLAYERPARAMSIZE",
    "CMD_GET_ML_RANKING",
    "CMD_GET_ML_RANKING_BYID",
    "CMD_GET_ML_REGULAREVENTLIST",
    "CMD_GET_ML_RIVAL_RANK",
    "CMD_GET_ML_RIVAL_RANK_BONUS",
    "CMD_GET_ML_RIVAL_RANK_LAST",
    "CMD_GET_ML_RIVAL_RANK_STATUS",
    "CMD_GET_ML_TEAM_TYPE_REVISION",
    "CMD_GET_ML_TRADEHISTORY",
    "CMD_GET_ML_TRADE_PLAYER",
    "CMD_GET_MYCOMMUINFO",
    "CMD_GET_MYPLATFORMID",
    "CMD_GET_NICKNAME_COMPE",
    "CMD_GET_NORMALEND_RATE",
    "CMD_GET_PLAYERINFO",
    "CMD_GET_PLAYERLIST",
    "CMD_GET_PLAYERNUMBERS",
    "CMD_GET_PRETOPINFOLIST",
    "CMD_GET_PRIVATEINFO",
    "CMD_GET_QUICKMATCHNUMBERS",
    "CMD_GET_QUICKMATCHOPTION",
    "CMD_GET_RANKING",
    "CMD_GET_SENDSHORTMAIL",
    "CMD_GET_SENDSHORTMAILLIST",
    "CMD_GET_SERVER_ENV",
    "CMD_GET_SHORTMAIL",
    "CMD_GET_SHORTMAILLIST",
    "CMD_GET_SVRLIST",
    "CMD_GET_SVRTIME",
    "CMD_GET_SVRVERSION",
    "CMD_GET_TOPINFOLIST",
    "CMD_GET_TOPMENU_INFO",
    "CMD_GET_UNLOCKEDNICKNAMELIST",
    "CMD_GET_UNLOCKEDWINCOMPLETELIST",
    "CMD_GET_URLLIST",
    "CMD_GET_WEEKLYRANKINGDATELIST",
    "CMD_GET_WIDGET_PLAYEDUSERLIST",
    "CMD_JOIN_BLOCK",
    "CMD_JOIN_COMMU",
    "CMD_JOIN_COMMU_LEAGUE",
    "CMD_JOIN_COMMU_MODE",
    "CMD_JOIN_COMMU_VERSUS",
    "CMD_JOIN_COMPLG",
    "CMD_JOIN_COMPLG_MODE",
    "CMD_JOIN_DIGEST",
    "CMD_JOIN_INVITEDSESSION",
    "CMD_JOIN_LOBBY",
    "CMD_JOIN_ML_MODE",
    "CMD_JOIN_ROOM",
    "CMD_JOIN_SESSION",
    "CMD_KICK_ROOMMEMBER",
    "CMD_LEAVE_COMMU_LEAGUE",
    "CMD_LEAVE_COMMU_MODE",
    "CMD_LEAVE_COMMU_VERSUS",
    "CMD_LEAVE_COMPLG",
    "CMD_LEAVE_COMPLG_MODE",
    // PES 2012's (it is in PES 2013's name table too but never sent there).
    "CMD_LEAVE_DIGEST",
    "CMD_LEAVE_GAME",
    "CMD_LEAVE_LOBBY",
    "CMD_LEAVE_ML_MODE",
    "CMD_LEAVE_QUICKMATCH",
    "CMD_LEAVE_ROOM",
    "CMD_LOGIN",
    "CMD_QUIT_COMPLG",
    "CMD_READY_START_SESSION",
    "CMD_REC_STATISTIC",
    "CMD_REG_SVRLIST",
    "CMD_REPLY_COMMU_MATCH",
    "CMD_REPLY_COMMU_VERSUSMATCH",
    "CMD_REPLY_FRIENDREQ",
    "CMD_REQWATCH_COMPLG_PLAYERNUM",
    "CMD_REQWATCH_ML_MARKET_PRICE",
    "CMD_REQWATCH_NETWORK_PLAYERNUM",
    "CMD_REQWATCH_QUICK_PLAYERNUM",
    "CMD_REQ_FORFEITEDGAME_REPLY",
    "CMD_RESET_CURRENT_COMMU",
    "CMD_RESET_ML_MYTEAM",
    "CMD_RETRY_AUTOMATCH",
    "CMD_SEARCH_COMMU",
    "CMD_SEARCH_COMMU_BYRANKING",
    "CMD_SEARCH_ML",
    "CMD_SEARCH_ML_ALL",
    "CMD_SEARCH_ML_LEAGUE",
    "CMD_SEARCH_ML_NATIONAL",
    "CMD_SEARCH_PLAYER",
    "CMD_SELL_ML_MARKET_GAMEPLAYER",
    "CMD_SEND_ABNORMALEND",
    "CMD_SEND_ALIVE",
    "CMD_SEND_DISCON_PLAYER",
    "CMD_SEND_DISCON_SETPLAYER",
    "CMD_SEND_FRIENDREQ",
    "CMD_SEND_GIVEUP",
    "CMD_SEND_HEARTBEAT",
    "CMD_SEND_INVITATION",
    "CMD_SEND_IPANDPORT",
    "CMD_SEND_IPANDPORT_NTL",
    "CMD_SEND_ML_GAMEPLAYERS",
    "CMD_SEND_NICE",
    "CMD_SEND_NICE_TEAMRANK",
    "CMD_SEND_NOTICE",
    "CMD_SEND_OFFEROWNER",
    "CMD_SEND_P2PFAILED",
    "CMD_SEND_P2PSTATUS",
    "CMD_SEND_PCSPEC",
    "CMD_SEND_PSID",
    "CMD_SEND_QUICK_GAMEBEGINNING_HOPE",
    "CMD_SEND_ROOMP2PDATA",
    "CMD_SEND_ROOMP2PDATABYPID",
    "CMD_SEND_SHORTMAIL",
    "CMD_SEND_STRING",
    "CMD_SEND_TEXTCHAT",
    "CMD_SET_AVATAR",
    "CMD_SET_CHATENABLE",
    "CMD_SET_COMMU_LEAGUE_OPTION",
    "CMD_SET_COMMU_MATCHINFO",
    "CMD_SET_COMMU_OPTION",
    "CMD_SET_COMMU_TEAM",
    "CMD_SET_COMPLG_GAMEDATA",
    "CMD_SET_COMPLG_TEAM",
    "CMD_SET_CURRENTPLAYER",
    "CMD_SET_CURRENT_COMMU",
    "CMD_SET_DEFAULT_COMMU",
    "CMD_SET_DLC_CHECK_RES",
    "CMD_SET_DUMMYSVR_REPLY",
    "CMD_SET_FDPROFILE",
    "CMD_SET_FORFEITEDGAMEEND",
    "CMD_SET_GAMEEND",
    "CMD_SET_GAMEENV",
    "CMD_SET_GAMEMEMBER",
    "CMD_SET_GAMEMEMBERENV",
    "CMD_SET_GAMEPLAN",
    "CMD_SET_GAMEPLAYER_PLAYTIME",
    "CMD_SET_GAMESIDE",
    "CMD_SET_GAMETEAM",
    "CMD_SET_GUEST",
    "CMD_SET_INJURYGAMEEND",
    "CMD_SET_KONAMIID",
    "CMD_SET_LANGUAGE",
    "CMD_SET_MATCHREJECTPID",
    "CMD_SET_ML_MYTEAM_BASE",
    "CMD_SET_ML_MYTEAM_NAME",
    "CMD_SET_ML_MYTEAM_PLAYER_RATING",
    "CMD_SET_ML_MYTEAM_TYPE",
    "CMD_SET_ML_MYTEAM_UNIFORMNUMBER",
    "CMD_SET_ML_NEWS_COMMENT",
    "CMD_SET_ML_NEWS_COMMENT_BUY",
    "CMD_SET_ML_NEWS_COMMENT_COMPE_CHAMP",
    "CMD_SET_ML_NEWS_COMMENT_RIVAL_RANK_CHAMP",
    "CMD_SET_ML_NEWS_COMMENT_SELL",
    "CMD_SET_ML_NEWS_COMMENT_TEAM_CREATE",
    "CMD_SET_ML_NEWS_COMMENT_TEAM_RESET",
    "CMD_SET_MYPES",
    "CMD_SET_NICKNAME",
    "CMD_SET_PLAYERPROFILE",
    "CMD_SET_QUICKMATCHOPTION",
    "CMD_SET_READINFORMATION",
    "CMD_SET_TEAMDATALOADED",
    "CMD_SET_TEAMRANK_EVALUATION",
    "CMD_SET_TRACKRECORD",
    "CMD_SET_XNADDR",
    "CMD_SET_XSESSION",
    "CMD_SET_XUID",
    "CMD_START_COMPLG_WATCHING",
    "CMD_START_QUICKMATCH",
    "CMD_START_QUICKMATCH_NTL",
    "CMD_START_SESSION",
    "CMD_START_WIDGET_MATCHING",
    "CMD_UPDATE_COMBINATION",
    "CMD_UPDATE_INGAMETIME",
    "CMD_UPDATE_ROOMSTATE",
    "CMD_UPDATE_ROOMSTATE_SESSION",
    "CMD_WITHDRAW_COMMU",
];

/// Every watch the client can arm.
///
/// Received when the client arms one, and sent whenever the event happens.
/// Arming is answered today; **nothing fires one yet**, because that needs the
/// parked-request machinery in `pes_runtime::parked` wired to a stateful
/// key-value service, which is the next piece of this era.
///
/// Three prefixes, not one. `CMD_WATCH_` arms, `CMD_WATCHEND_` disarms, and
/// `CMD_REQWATCHL_` arms a list watch - the PES 2013 generation's own spelling,
/// which parses as a mutation under [`effect_of`]'s verb rule and would have
/// been refused. A client that cannot arm its watches does not proceed at all,
/// which is the same reasoning [`Direction::Watch`] already rests on.
///
/// Sorted.
pub const WATCHES: &[&str] = &[
    "CMD_REQWATCHL_BLOCKPLAYERLIST",
    "CMD_REQWATCHL_COMMU_COMPEMEMBERLIST",
    "CMD_REQWATCHL_COMMU_MATCHLIST",
    "CMD_REQWATCHL_COMMU_PLAYABLEMATCHLIST",
    "CMD_REQWATCHL_COMMU_PLAYABLEVERSUSMATCHLIST",
    "CMD_REQWATCHL_COMMU_ROOMLIST",
    "CMD_REQWATCHL_COMPLG_MATCHLIST",
    "CMD_REQWATCHL_LOBBY_MATCH_LIST",
    "CMD_REQWATCHL_ROOMLIST",
    "CMD_REQWATCHL_ROOMPLAYERLIST",
    "CMD_REQWATCHL_ROOMPLAYERLIST_NTL",
    "CMD_REQWATCHL_ROOMPLAYERLIST_SESSION",
    "CMD_WATCHEND_LOBBY_MATCH_LIST",
    "CMD_WATCH_ABNORMALEND",
    "CMD_WATCH_ALIVE",
    "CMD_WATCH_ALLREADYTOGAME",
    "CMD_WATCH_BLOCK_PLAYERLIST",
    "CMD_WATCH_COMMU_MATCH",
    "CMD_WATCH_COMMU_MATCHLIST",
    "CMD_WATCH_COMMU_MATCH_WAITING",
    "CMD_WATCH_COMMU_MEMBERLIST",
    "CMD_WATCH_COMMU_PLAYABLEMATCHLIST",
    "CMD_WATCH_COMMU_VERSUSMATCH_WAITING",
    "CMD_WATCH_COMPLG_ABORT",
    "CMD_WATCH_COMPLG_END",
    "CMD_WATCH_COMPLG_END_MATCH",
    "CMD_WATCH_COMPLG_GAMEDATA",
    "CMD_WATCH_COMPLG_MATCHLIST",
    "CMD_WATCH_COMPLG_MATCHNOTICE",
    "CMD_WATCH_COMPLG_MATCH_START",
    "CMD_WATCH_COMPLG_MATCH_START_TIME",
    "CMD_WATCH_DECIDE_GAMEENV",
    "CMD_WATCH_DECIDE_GAMEPLAYER",
    "CMD_WATCH_DECIDE_GAMEPLAYERENV",
    "CMD_WATCH_DISCON_PLAYERENV",
    "CMD_WATCH_DISCON_PLAYERMATCH",
    "CMD_WATCH_EMERGENCY",
    "CMD_WATCH_ENTRY_GAME",
    "CMD_WATCH_FORCELEAVEROOM",
    "CMD_WATCH_FORFEITEDGAMEEND",
    "CMD_WATCH_FRIENDLIST",
    "CMD_WATCH_FRIENDREQ",
    "CMD_WATCH_GAMEADDPOINT",
    "CMD_WATCH_GIVEUP",
    "CMD_WATCH_INJURYGAMEEND",
    "CMD_WATCH_INVITATION",
    "CMD_WATCH_IPANDPORT",
    "CMD_WATCH_IPANDPORT_NTL",
    "CMD_WATCH_KICKENTRYMEMBER",
    "CMD_WATCH_MAINTETIME",
    "CMD_WATCH_MATCHING_CONDITION",
    "CMD_WATCH_NOTICE",
    "CMD_WATCH_OWNGOALGAMEEND",
    "CMD_WATCH_READY_START_SESSION",
    "CMD_WATCH_ROOMLIST",
    "CMD_WATCH_ROOMPLAYERLIST",
    "CMD_WATCH_ROOMSTATE",
    "CMD_WATCH_SERVERMATCHEND",
    "CMD_WATCH_SHORTMAIL",
    "CMD_WATCH_START_SESSION",
    "CMD_WATCH_TEXTCHAT",
    "CMD_WATCH_UPDATE_GAMERECORD",
    "CMD_WATCH_WIDGET_MATCHING_RES",
];

pub fn is_request(command: &str) -> bool {
    REQUESTS.binary_search(&command).is_ok()
}

pub fn is_watch(command: &str) -> bool {
    WATCHES.binary_search(&command).is_ok()
}

/// Whether a client can send this name at all.
///
/// True for a request and for arming a watch, which is the distinction that
/// matters to a server deciding whether to answer something.
pub fn is_inbound(command: &str) -> bool {
    is_request(command) || is_watch(command)
}

/// Which way a command travels, or `None` for a name outside the client's set.
pub fn direction_of(command: &str) -> Option<Direction> {
    if is_watch(command) {
        Some(Direction::Watch)
    } else if is_request(command) {
        Some(Direction::Request)
    } else {
        None
    }
}

/// Answers any request in the catalog by the rule in this module's docs.
///
/// Meant as the last link of a [`crate::service::Chain`], after the handlers that
/// actually implement something. A command reaching here is one nobody has
/// mapped, and it gets a defined answer rather than a refusal that says only
/// "unimplemented".
#[derive(Debug, Clone, Default)]
pub struct CatalogHandler {
    context: Option<Context>,
    /// The login handshake, which every context runs. See [`crate::handshake`].
    ///
    /// Here rather than in a handler of its own because it is the one thing all
    /// six services have in common, and the catalog is already the link every
    /// chain ends with. Its commands are not in [`REQUESTS`]: that table comes
    /// from a decompile that did not know about them, and they were reaching the
    /// unimplemented branch until a capture showed what they were.
    handshake: Handshake,
    /// Whether a World sits behind this chain.
    ///
    /// Only then is [`crate::handshake::REQ_AUTH`] routed rather than answered
    /// here. A stateless deployment has nothing to route to, and routing there
    /// would leave the request unanswered.
    world: bool,
    /// Where this era's handshake login gets its profile list. See
    /// [`crate::bridge::ProfileStore`].
    profiles: Option<std::sync::Arc<dyn crate::bridge::ProfileStore>>,
    /// Where this connection's reported versions are kept once the handshake
    /// has seen them. See [`crate::handshake::ClientVersions`].
    versions: Option<handshake::SharedVersions>,
    /// What the handshake's `hash` is checked against. `None` accepts every
    /// login, as this era did before; see [`crate::konami_login`].
    konami: Option<crate::konami_login::KonamiLogins>,
    /// The title whose command schema says what each reply is read for. See
    /// [`CatalogHandler::with_schema`].
    schema: Option<pes_proto::Title>,
}

impl CatalogHandler {
    /// A catalog for one context.
    ///
    /// The context is only reported; the catalog answers every request whatever
    /// context it arrives on, because the published work does not say which
    /// context most commands belong to and guessing would refuse traffic that
    /// should have been answered.
    pub fn for_context(context: Context) -> Self {
        Self {
            context: Some(context),
            handshake: Handshake::default(),
            world: false,
            profiles: None,
            versions: None,
            konami: None,
            schema: None,
        }
    }

    /// Judge this catalog's answers against the reply decoders of `title`'s
    /// own binary ([`crate::schema`]).
    ///
    /// A command the catalog acknowledges whose decoder reads `result` and
    /// nothing else is then answered completely: there is no other field for
    /// the client to miss. For PES 2021 that is read from each decoder; the
    /// ones this catalog is the last answer for are the match reports
    /// `CMD_ADD_FOUL` (`0x141d25410`), `CMD_ADD_SCORE` (`0x141d26b50`),
    /// `CMD_CHANGE_GAMEPHASE` (`0x141d28900`), `CMD_SET_GAMETEAM`
    /// (`0x141d79550`), and `CMD_SEND_ABNORMALEND` (`0x141d65f80`),
    /// `CMD_SEND_ALIVE` (`0x141d66ee0`) and `CMD_SEND_NOTICE` (`0x141d6d440`).
    /// PES 2017's are its codec blocks (`corpus/pes2017/reference/command-schema.txt`),
    /// which add `CMD_SET_MYPES`, `CMD_CANCEL_DECIDE_QUICKMATCH`,
    /// `CMD_JOIN_COMPLG_MODE`, `CMD_LEAVE_COMPLG_MODE` and `CMD_SET_COMPLG_TEAM`.
    /// PES 2013 has no schema of that kind; its readers were read one by one
    /// and are listed in [`PES2013_READ_FOR_RESULT_ALONE`].
    /// A refused command is not judged here: a refusal is not the answer the
    /// decoder is waiting for, whatever it reads.
    pub fn with_schema(mut self, title: pes_proto::Title) -> Self {
        self.schema = Some(title);
        self
    }

    /// Whether `command` is answered completely by this catalog's bare
    /// acknowledgement. See [`Self::with_schema`].
    fn acknowledged_completely(&self, command: &str) -> bool {
        let Some(title) = self.schema else {
            return false;
        };
        if title == pes_proto::Title::Pes2013 {
            return acknowledges(command)
                && PES2013_READ_FOR_RESULT_ALONE
                    .iter()
                    .any(|(c, _)| *c == command);
        }
        if !is_request(command) || effect_of(command) != Effect::ReadOnly {
            return false;
        }
        crate::schema::for_title(title)
            .and_then(|s| s.get(command))
            .is_some_and(|c| !c.is_http() && c.reads_result_only())
    }

    /// Check each handshake login against the Konami ID check before it. See
    /// [`crate::konami_login`].
    pub fn with_konami_logins(mut self, logins: crate::konami_login::KonamiLogins) -> Self {
        self.konami = Some(logins);
        self
    }

    /// Route this era's login to the World rather than answering it here.
    ///
    /// Set by the profile that has a World, because the catalog itself cannot
    /// see what is chained in front of it.
    pub fn with_world(mut self) -> Self {
        self.world = true;
        self
    }

    /// Read the account's profiles from this store rather than inventing one.
    pub fn with_profiles(mut self, store: std::sync::Arc<dyn crate::bridge::ProfileStore>) -> Self {
        self.profiles = Some(store);
        self
    }

    /// Remember what the client says it is running, for this connection.
    pub fn with_versions(mut self, versions: handshake::SharedVersions) -> Self {
        self.versions = Some(versions);
        self
    }

    /// Answer the handshake with this configuration instead of the default.
    pub fn with_handshake(mut self, handshake: Handshake) -> Self {
        self.handshake = handshake;
        self
    }
}

impl ContextHandler for CatalogHandler {
    fn context(&self) -> Context {
        self.context.unwrap_or(Context::Lobby)
    }

    fn commands(&self) -> &'static [&'static str] {
        REQUESTS
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        // The handshake's two frames are recorded from a recorded session, so
        // every field is known and sent. That is the strongest evidence this
        // crate has for anything.
        if Handshake::handles(command) {
            return Some(Fidelity::Full);
        }
        if self.acknowledged_completely(command) {
            return Some(Fidelity::Complete);
        }
        is_inbound(command).then_some(Fidelity::Unmapped)
    }

    fn follow_up(&self, request: &KvMessage, _reply: &KvMessage) -> Vec<KvMessage> {
        // Whether this is the account's first login is a fact about the account,
        // not a deployment-wide setting: it is true exactly when the account
        // owns no profile yet. See `Handshake::follow_up_for`.
        let first = self.profiles.as_ref().map(|store| {
            let name = request.text("uname").unwrap_or("player");
            let id = crate::bridge::stable_id(name);
            store.profiles_of(pes_world::ids::UserId(id)).is_empty()
        });
        self.handshake.follow_up_for(request, first)
    }

    /// Whether anything here reaches the World.
    ///
    /// True because [`crate::handshake::REQ_AUTH`] does. This era logs in with
    /// the handshake and never sends `CMD_LOGIN`, so if the handshake answers it
    /// alone the World never learns the connection has an account, and the
    /// `CMD_SET_CURRENTPLAYER` the client sends next is refused with
    /// `NoSuchSlot`. That is exactly what a retail PES 2013 did.
    fn routes_to_world(&self) -> bool {
        self.world
    }

    /// The handshake's second half is the era's login.
    ///
    /// The name is the one the client sent. With [`Self::with_konami_logins`]
    /// it has to come with a `hash` proving the client passed the Konami ID
    /// check under that name, over this connection's challenge; a login that
    /// does not is refused rather than dropped, because the client is waiting
    /// on an answer either way. See [`crate::konami_login`].
    fn world_command(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if !self.world || request.command()? != handshake::REQ_AUTH {
            return None;
        }
        // The one place this generation says what it is running, and it has to
        // be taken here rather than in `follow_up`: with a World wired the
        // handshake is routed, so the local reply path never runs.
        if let (Some(slot), Some(found)) = (
            self.versions.as_ref(),
            handshake::ClientVersions::of(request),
        ) {
            tracing::info!(
                client_dlc = %found.dlc,
                client_patch = %found.patch,
                client_ver = %found.ver,
                "the client reports its versions",
            );
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
        }
        let name = request.text("uname").unwrap_or("player");
        let bound = self.konami.as_ref().is_none_or(|logins| {
            logins.admits_handshake(
                name,
                self.handshake.issued_challenge(),
                request.text("hash"),
            )
        });
        // `ConnId(0)` is `handle_directly` asking whether this is routed, not a
        // login; claiming an account for it would claim one nobody logged in to.
        if !bound
            || (conn != ConnId(0) && !crate::bridge::claim_account(self.profiles.as_ref(), name))
        {
            tracing::warn!(uname = name, bound, "handshake login refused");
            return Some(Command::RefuseLogin { conn });
        }
        let id = crate::bridge::stable_id(name);
        Some(Command::Authenticated {
            conn,
            account: pes_world::model::Account {
                id: pes_world::ids::UserId(id),
                display_name: pes_world::model::Name::new(name),
                external_id: None,
                relay: pes_world::model::RelayPolicy::Direct,
            },
            profiles: crate::bridge::profiles_for_login(self.profiles.as_ref(), id, name),
        })
    }

    /// Both frames the handshake answers `MSG_REQAUTH` with.
    ///
    /// They come from here rather than from [`Self::answer`] and
    /// [`Self::follow_up`] because the request is routed to the World, and a
    /// routed request is not answered directly. The pair is what a reference
    /// server sends: an acknowledgement under the request's own name, then
    /// `MSG_AUTHRESULT` carrying `first_login`.
    fn render_world(&self, message: &Message) -> Vec<KvMessage> {
        if !self.world {
            return Vec::new();
        }
        let code = match message {
            Message::LoggedIn { .. } => ResultCode::NoErr,
            // Chosen: nothing records how a server of this era refused a
            // handshake, because the only one captured never did. `ERR_REFUSED`
            // is this era's general refusal, on both frames so neither leaves
            // the client waiting.
            Message::Rejected {
                operation: pes_world::command::Operation::Authenticate,
                ..
            } => ResultCode::Refused,
            _ => return Vec::new(),
        };
        let mut ack = KvMessage::new();
        ack.set_text(envelope::MSG, handshake::REQ_AUTH);
        ack.set_text(envelope::RESULT, code.as_str());
        let mut result = KvMessage::new();
        result.set_text(envelope::MSG, handshake::AUTH_RESULT);
        result.set_text(envelope::RESULT, code.as_str());
        if code == ResultCode::NoErr {
            result.set_text(handshake::FIRST_LOGIN, "NO");
        }
        vec![ack, result]
    }

    /// Both frames carry the `MSG_REQAUTH` the login answers, not zero.
    ///
    /// [`crate::bridge`] maps `LoggedIn` to `CMD_LOGIN`, which this era never
    /// sent, so nothing was parked under that name and the reply went out
    /// unsolicited. The recorded session carries the request's own `rqid` on both
    /// frames.
    fn correlation(
        &self,
        parked: &pes_runtime::Parked,
        message: &Message,
    ) -> pes_runtime::Correlation {
        match message {
            Message::LoggedIn { .. }
            | Message::Rejected {
                operation: pes_world::command::Operation::Authenticate,
                ..
            } if self.world => parked
                .get(handshake::REQ_AUTH)
                .unwrap_or(pes_runtime::UNCORRELATED),
            _ => pes_runtime::UNCORRELATED,
        }
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        if self.world && command == handshake::REQ_AUTH {
            return None;
        }
        if let Some(reply) = self.handshake.answer(request) {
            return Some(reply);
        }
        let result = match direction_of(command)? {
            // Arming a watch is acknowledged. Nothing fires one yet, so this is
            // an acknowledgement the server cannot currently follow through on;
            // refusing instead would be worse, because a client that cannot arm
            // its watches does not proceed at all.
            Direction::Watch => ResultCode::NoErr,
            Direction::Request => match effect_of(command) {
                Effect::ReadOnly => ResultCode::NoErr,
                Effect::Mutating if discovery_mode() => {
                    // Loud, because this is the lie the table above exists to
                    // avoid, told on purpose and only while mapping a client.
                    tracing::warn!(
                        %command,
                        "discovery mode: acknowledging a mutating command nothing implements",
                    );
                    ResultCode::NoErr
                }
                Effect::Mutating => ResultCode::Refused,
            },
        };
        let mut reply = envelope::reply_to(request, result);
        write_empty_watched_list(request, &mut reply);
        Some(reply)
    }
}

/// The list a `CMD_REQWATCHL_*` names in its own request, sent empty.
///
/// A list watch's request says what its answer is called: a retail PES 2013
/// sends `CMD_REQWATCHL_BLOCKPLAYERLIST` with
/// `listnum_name="blockplayer_list_num",list_name="blockplayer_list"` (observed),
/// the same names the client's own table at 0x15e12b8 holds for it. The
/// client's list handler (the REQWATCHL handle's slot 6, 0x12fd870) takes the
/// list from a message carrying the command's own `msg`, so the reply has to
/// carry it: answered with `result` alone, the client stopped on "An
/// unexpected problem has occurred" straight after entering a block (observed).
///
/// The reply also names its `list_type`; see the comment where it is set.
///
/// **Seam**: empty, because nothing here tracks who is in a block or which
/// rooms are open for a watch to report; the count is zero and the list `[]`.
fn write_empty_watched_list(request: &KvMessage, reply: &mut KvMessage) {
    let Some(command) = request.command() else {
        return;
    };
    if !command.starts_with("CMD_REQWATCHL_") {
        return;
    }
    if let Some(count) = request.text("listnum_name").filter(|n| !n.is_empty()) {
        reply.set_num(count, 0);
    }
    if let Some(list) = request.text("list_name").filter(|n| !n.is_empty()) {
        reply.set_list(list, Vec::new());
    }
    // Required. The list handler at 0x12fd870 reads `result`, then the count
    // under the request's `listnum_name`, then `list_type`, and fails the
    // watch with ServerResultErr when either of the last two is missing
    // (read statically; observed live as CMD_REQWATCHL_BLOCKPLAYERLIST /
    // ServerResultErr, then "An unexpected problem has occurred"). The only
    // value it compares against is "DEL", which removes the listed entries;
    // anything else adds them. **Chosen**: "ADD", the reading of "not DEL".
    reply.set_text("list_type", "ADD");
}

/// Whether to acknowledge mutating commands nobody has mapped.
///
/// Off by default, and the table above says why. It exists because finding the
/// next command a real client sends costs a full boot-and-drive of the game:
/// refusing one stops the client at an error dialog, so a refusal per cycle
/// maps one command per four minutes. With this on, a client runs until it
/// needs data rather than an acknowledgement, and the log names every command
/// it sent on the way. Nothing a player would run should have it set.
pub(crate) fn discovery_mode() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PES_DISCOVERY").is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The request names its list, and the reply carries it under that name.
    #[test]
    fn a_list_watch_is_answered_with_the_list_its_request_names() {
        let mut request = KvMessage::new();
        request
            .set_num(envelope::RQID, 25)
            .set_text(envelope::MSG, "CMD_REQWATCHL_BLOCKPLAYERLIST")
            .set_text("listnum_name", "blockplayer_list_num")
            .set_text("list_name", "blockplayer_list")
            .set_text("listid_name", "pid")
            .set_num("list_max", 100);
        let reply = CatalogHandler::for_context(Context::Menu)
            .answer(&request)
            .expect("answered");
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
        assert_eq!(reply.num("blockplayer_list_num"), Some(0));
        assert_eq!(reply.list("blockplayer_list").map(<[_]>::len), Some(0));
        assert!(
            reply.text("list_type").is_some(),
            "the list handler requires list_type"
        );
    }

    /// Every command name in the client's string pool is one this table knows.
    ///
    /// **This reads the scan, not the schema.** The earlier version of this
    /// check read `command-requests.txt`, which attributes a name to the state
    /// machine that pushes it and therefore omits any name whose machine the
    /// extractor could not resolve. That file has 174 names and the image has
    /// 373, so the check was passing against a list missing more than half the
    /// set - including `CMD_SET_PLAYERPROFILE`, which a retail client
    /// demonstrably sends. A missing name was invisible to the check rather
    /// than caught by it.
    ///
    /// A name this table does not know is refused whatever the command means,
    /// which is how `CMD_GET_SERVER_ENV` stopped a client dead, so completeness
    /// here is worth more than precision.
    #[test]
    fn every_command_name_in_the_client_is_known_here() {
        let names = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/pes2013/reference/command-names.txt"
        ));
        let mut checked = 0;
        for line in names.lines() {
            let name = line.trim();
            // `MSG_` names are the handshake's, answered by `crate::handshake`
            // ahead of this table rather than through it.
            if name.is_empty() || name.starts_with('#') || !name.starts_with("CMD_") {
                continue;
            }
            checked += 1;
            assert!(is_inbound(name), "{name} is in the client and unknown here");
        }
        assert!(checked > 300, "the scanned name list is not being read");
    }

    #[test]
    fn the_catalog_is_the_size_the_decompile_reports() {
        // 160 requests and 37 watches from the PES 2021 decompile this table
        // started as, then the names the PES 2013 client's own command table
        // added, then the rest of its string pool once the scan showed that
        // table was itself half the set. Absent here a command falls through
        // unanswered and the service refuses it; see this table's doc comment.
        // Then PES 2012's CMD_LEAVE_DIGEST.
        assert_eq!(REQUESTS.len(), 337);
        assert_eq!(WATCHES.len(), 63);
    }

    /// The tripwire that matters: every command name read out of the PES 2013
    /// client is one this catalog knows. A name it does not know is refused,
    /// whatever the command means, so this is the difference between a client
    /// that walks past a feature it has no data for and one that stops at an
    /// error dialog.
    #[test]
    fn every_command_the_pes2013_client_can_send_is_in_the_catalog() {
        let table = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/pes2013/reference/command-requests.txt"
        ));
        let mut checked = 0;
        for line in table.lines() {
            let Some(name) = line.split('\t').next() else {
                continue;
            };
            if !name.starts_with("CMD_") && !name.starts_with("MSG_") {
                continue;
            }
            // MSG_ names are the handshake's, which `crate::handshake` answers
            // ahead of this table rather than through it.
            if name.starts_with("MSG_") {
                continue;
            }
            checked += 1;
            assert!(
                is_inbound(name),
                "{name} is read from the client and unknown here"
            );
        }
        assert!(
            checked > 150,
            "the extracted command table is not being read"
        );
    }

    #[test]
    fn both_tables_are_sorted_for_binary_search() {
        for table in [REQUESTS, WATCHES] {
            for pair in table.windows(2) {
                assert!(pair[0] < pair[1], "out of order at {}", pair[0]);
            }
        }
    }

    /// A name outside the client's own set is neither.
    #[test]
    fn a_name_outside_the_clients_set_has_no_direction() {
        assert_eq!(direction_of("CMD_NOT_A_REAL_COMMAND"), None);
        assert!(!is_inbound("CMD_NOT_A_REAL_COMMAND"));
    }

    /// A watch is a name this server both receives and sends, so a client
    /// arming one must be answered. Treating the two directions as exclusive is
    /// what this test exists to stop.
    #[test]
    fn arming_a_watch_is_something_a_client_can_do() {
        for c in WATCHES {
            assert_eq!(direction_of(c), Some(Direction::Watch), "{c}");
            assert!(is_inbound(c), "{c} is armed by the client");
        }
        for c in REQUESTS {
            assert!(is_inbound(c), "{c}");
        }
    }

    /// And arming one is acknowledged, because a client that cannot arm its
    /// watches does not proceed at all.
    #[test]
    fn arming_a_watch_is_acknowledged() {
        let handler = CatalogHandler::default();
        let mut request = KvMessage::new();
        request.set_text(envelope::MSG, WATCHES[0]);
        let reply = handler.answer(&request).expect("answered");
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
    }

    /// The rule this module exists for. Asking is answered; changing is refused.
    #[test]
    fn a_question_is_answered_and_a_change_is_refused() {
        assert_eq!(effect_of("CMD_GET_FRIENDLIST"), Effect::ReadOnly);
        assert_eq!(effect_of("CMD_CHECK_STRING"), Effect::ReadOnly);
        assert_eq!(effect_of("CMD_SEARCH_PLAYER"), Effect::ReadOnly);
        assert_eq!(effect_of("CMD_DEL_FRIEND"), Effect::Mutating);
        assert_eq!(effect_of("CMD_SET_ML_MYTEAM_NAME"), Effect::Mutating);
        assert_eq!(effect_of("CMD_SEND_TEXTCHAT"), Effect::Mutating);
    }

    /// Because claiming success for a change that did not happen is a lie the
    /// client acts on: the friend disappears locally and is back at next login.
    #[test]
    fn deleting_a_friend_is_refused_rather_than_falsely_confirmed() {
        let handler = CatalogHandler::default();
        let mut request = KvMessage::new();
        request.set_text(envelope::MSG, "CMD_DEL_FRIEND");
        let reply = handler.answer(&request).expect("answered, not dropped");
        assert_eq!(reply.text(envelope::RESULT), Some("ERR_REFUSED"));
    }

    /// And an empty list is a real answer to a client asking for one.
    #[test]
    fn asking_for_a_list_gets_an_empty_success() {
        let handler = CatalogHandler::default();
        let mut request = KvMessage::new();
        request.set_text(envelope::MSG, "CMD_GET_FRIENDLIST");
        let reply = handler.answer(&request).expect("answered");
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
    }

    /// An unrecognised verb is refused rather than succeeding, which is the
    /// cautious direction for a rule that keys on a name.
    #[test]
    fn a_name_that_does_not_parse_is_treated_as_a_change() {
        assert_eq!(effect_of("NOT_A_COMMAND"), Effect::Mutating);
        assert_eq!(effect_of("CMD_"), Effect::Mutating);
    }

    /// Everything the catalog answers is marked as answered by a rule, so a
    /// coverage report can tell it from a command with a real handler.
    #[test]
    fn a_catalog_answer_is_never_counted_as_settled() {
        let handler = CatalogHandler::default();
        assert_eq!(
            handler.fidelity("CMD_GET_FRIENDLIST"),
            Some(Fidelity::Unmapped)
        );
        assert!(handler.settled().is_empty(), "a rule is not knowledge");
        assert_eq!(handler.fidelity("CMD_NOT_A_REAL_COMMAND"), None);
    }

    /// With a title's schema, an acknowledgement is complete exactly where
    /// the decoder reads `result` alone and the catalog does acknowledge.
    #[test]
    fn a_schema_settles_only_acknowledgements_read_for_result_alone() {
        let handler = CatalogHandler::default().with_schema(pes_proto::Title::Pes2021);
        assert_eq!(handler.fidelity("CMD_ADD_FOUL"), Some(Fidelity::Complete));
        assert_eq!(handler.fidelity("CMD_SEND_ALIVE"), Some(Fidelity::Complete));
        // Read for more than `result`.
        assert_eq!(
            handler.fidelity("CMD_GET_LOBBYINFO"),
            Some(Fidelity::Unmapped)
        );
        // Refused here, so its decoder never sees an acknowledgement.
        assert_eq!(
            handler.fidelity("CMD_SET_MATCHREJECTPID"),
            Some(Fidelity::Unmapped)
        );
        assert_eq!(
            CatalogHandler::default().fidelity("CMD_ADD_FOUL"),
            Some(Fidelity::Unmapped)
        );
        let p13 = CatalogHandler::default().with_schema(pes_proto::Title::Pes2013);
        assert_eq!(
            p13.fidelity("CMD_SET_GAMEMEMBERENV"),
            Some(Fidelity::Complete)
        );
        assert_eq!(
            p13.fidelity("CMD_GET_COMMU_INDUCEMENT"),
            Some(Fidelity::Unmapped)
        );
    }

    /// Every PES 2013 command listed as read for `result` alone is one the
    /// catalog acknowledges, so the list never claims a refusal is complete.
    #[test]
    fn every_pes2013_result_only_command_is_acknowledged() {
        for (command, _) in PES2013_READ_FOR_RESULT_ALONE {
            assert!(acknowledges(command), "{command}");
        }
    }

    #[test]
    fn pes2012s_highlights_viewer_is_entered_and_left() {
        for command in ["CMD_JOIN_DIGEST", "CMD_LEAVE_DIGEST"] {
            assert!(acknowledges(command), "{command}");
        }
    }

    /// A name the client does not have is not answered at all here; it falls to
    /// the service's own unimplemented seam, which names it in the log.
    #[test]
    fn a_name_outside_the_set_is_left_to_the_seam() {
        let handler = CatalogHandler::default();
        let mut request = KvMessage::new();
        request.set_text(envelope::MSG, "CMD_GET_SOMETHING_INVENTED");
        assert!(handler.answer(&request).is_none());
    }
}
