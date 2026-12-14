//! Every command a client's own binary defines, held against what this server
//! does with it, so the missing ones are found in one pass instead of one
//! error dialog at a time.
//!
//! Two parts:
//!
//! - A guard (`every_pes2013_http_kind_is_served_or_named_as_a_seam`): each
//!   PES 2013 HTTP command fetches a URL of its `urltype` (the client's command
//!   table, `corpus/pes2013/reference/command-kinds.txt`), and a kind the URL
//!   list does not name fails the command inside the client with "An
//!   unexpected problem has occurred" and nothing in this server's log. That
//!   is how Master League Online's rival rankings went missing (observed,
//!   2026-10-02). A kind is either served or listed below with its reason.
//! - The same guard for PES 2017 and PES 2021
//!   (`every_pes2017_http_kind_is_served_or_named_as_a_seam` and its 2021
//!   twin), from the kinds read out of each client's request constructors
//!   (`corpus/<title>/reference/http-urltypes.txt`).
//! - A report (`gap_report`, ignored; run with `--ignored --nocapture`): for
//!   PES 2013, 2017 and 2021, every command the client sends, classified by
//!   what answers it. `Unmapped` (answered from the command's name alone),
//!   `Partial` (a parser nobody read) and refusals are the work list. PES
//!   2017's and 2021's `CMD_WATCH_*` are `Push`: the client never sends one,
//!   it keeps standing watches the server pushes to, routed by `msgid`
//!   (`docs/pes2021-matching-sequence.md`), so what answers a request is not
//!   the question for them. Commands only a console client sends are
//!   `Console`, with the reason in [`CONSOLE_ONLY`].

use std::collections::BTreeMap;

use pes_era_keyvalue::account::{AccountProfile, ACCOUNT_COMMANDS};
use pes_era_keyvalue::envelope;
use pes_era_keyvalue::gate::{GateProfile, GATE_COMMANDS};
use pes_era_keyvalue::gateinfo::{PES2013_URL_KINDS, PES2021_URL_KINDS};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_era_keyvalue::player_settings::PlayerSettings;
use pes_era_keyvalue::schema;
use pes_era_keyvalue::service::{ContextHandler, Fidelity};
use pes_era_keyvalue::svrlist::{GateServer, ServerListReply};
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, Title};

const COMMAND_KINDS_2013: &str =
    include_str!("../../../corpus/pes2013/reference/command-kinds.txt");
const HTTP_KINDS_2017: &str = include_str!("../../../corpus/pes2017/reference/http-urltypes.txt");
const HTTP_KINDS_2021: &str = include_str!("../../../corpus/pes2021/reference/http-urltypes.txt");
const HTTP_KINDS_2018: &str = include_str!("../../../corpus/pes2018/reference/http-urltypes.txt");

/// PES 2017 and 2021 URL kinds not served yet, with the reason. Without a URL
/// the client fails that one command itself.
///
/// The Steam store is real money: `CMD_START_STEAM_STORE` and its two siblings
/// are built only by PES 2021's coin purchase (`Store@onlinesystem`, run by
/// `MenuOnlineMyClubPesPointPurchase`), and their readers have no closed
/// state: the command error table pairs them with `ERR_INVALID_TICKET` and
/// `ERR_DATABASE` only (`0x1428afbf0`, `0x1428add00`, `0x1428ac380`). READ.
/// PES 2017 builds the same `onlinesystem` commands (`CmdStartSteamStore` is
/// named at `0x3575361`); that only its coin purchase reaches them is
/// INFERRED.
///
/// The rest are never sent by a PC client. Each command object is created by
/// name from a registry (PES 2021 `0x1434e1d70` and on, PES 2017 `0x2097ed4`),
/// and no code names these: the registry entry is the only reference to
/// `CmdSendAuthorizationCode`, `CmdLoginTrial` and `CmdSendTrialId`, and
/// `CMD_GET_TRIAL_URLLIST` and `CMD_SEND_TRIAL_AUTHORIZATION_CODE_CLIENT` have
/// no command object at all. READ (static, every copy of each name and every
/// reference to each copy).
const STEAM_STORE: &str = "the Steam store, real money: reached only from the coin purchase, and its readers have no closed state (ERR_INVALID_TICKET, ERR_DATABASE)";
const NOT_ON_PC: &str = "never sent on PC: no code creates the command (its name is referenced by the command registry only)";

const PES2017_HTTP_SEAMS: &[(&str, &str)] = &[
    ("STEAM_STORE_START", STEAM_STORE),
    ("STEAM_STORE_STATE", STEAM_STORE),
    ("STEAM_STORE_END", STEAM_STORE),
    ("WEB_API", NOT_ON_PC),
];

const PES2021_HTTP_SEAMS: &[(&str, &str)] = &[
    ("STEAM_STORE_START", STEAM_STORE),
    ("STEAM_STORE_STATE", STEAM_STORE),
    ("STEAM_STORE_END", STEAM_STORE),
    ("WEB_API", NOT_ON_PC),
    ("TRIAL_URL_LIST", NOT_ON_PC),
    ("TRIAL_LOGIN", NOT_ON_PC),
    ("TRIAL_WEB_API", NOT_ON_PC),
    ("TRIAL_SEND_ID", NOT_ON_PC),
];

/// PES 2018's HTTP seams are PES 2021's: its twenty-four HTTP commands include
/// the same Steam store trio, the web API and the four trial kinds
/// (`corpus/pes2018/reference/http-urltypes.txt`), and no PC code sends them.
const PES2018_HTTP_SEAMS: &[(&str, &str)] = PES2021_HTTP_SEAMS;

/// Commands in PES 2017's schema that only a console client sends, with the
/// reason. PES 2017 on PC authenticates with `CMD_AUTH_STEAM` (observed), so
/// these are refused as the catalog's unmapped mutations and nothing reaches
/// them.
const CONSOLE_ONLY: &[(&str, &str)] = &[
    (
        "CMD_AUTH_NPTICKET",
        "PlayStation Network ticket login (np_ticket, has_onlinepass)",
    ),
    (
        "CMD_SET_XSESSION",
        "Xbox Live session (xsession, xnkid_ab, xnkey_ab)",
    ),
];

/// PES 2017/2021 commands answered for the connection's admitted player only,
/// which the report has not got: it logs nobody in, so these are refused
/// here and answered for a client that has logged in.
const NEEDS_LOGIN: &[(&str, &str)] = &[(
    "CMD_JOIN_COMPLG",
    "crate::competition enters the connection's own player",
)];

/// `(command, urltype)` for every line of an `http-urltypes.txt`.
fn http_kinds(text: &str) -> Vec<(&str, &str)> {
    text.lines()
        .filter(|l| l.starts_with("CMD_"))
        .filter_map(|l| l.split_once(' '))
        .map(|(c, k)| (c.trim(), k.trim()))
        .collect()
}

fn check_http_kinds(title: Title, text: &str, seams: &[(&str, &str)]) {
    let schema = schema::for_title(title).unwrap();
    let kinds = http_kinds(text);
    let served: Vec<&str> = PES2021_URL_KINDS.iter().map(|(k, _)| *k).collect();
    let seams: Vec<&str> = seams.iter().map(|(k, _)| *k).collect();
    // Every HTTP command in the schema has its kind recorded, so a command
    // added to the schema cannot slip past this check.
    let unrecorded: Vec<&String> = schema
        .iter()
        .filter(|(name, c)| c.is_http() && !kinds.iter().any(|(k, _)| k == name))
        .map(|(name, _)| name)
        .collect();
    assert!(
        unrecorded.is_empty(),
        "{title:?}: HTTP commands with no recorded urltype: {unrecorded:?}"
    );
    let missing: Vec<String> = kinds
        .iter()
        .filter(|(_, k)| !served.contains(k) && !seams.contains(k))
        .map(|(c, k)| format!("{c} ({k})"))
        .collect();
    assert!(
        missing.is_empty(),
        "{title:?}: HTTP kinds with no URL and no stated seam: {missing:?}"
    );
    let stale: Vec<&&str> = seams.iter().filter(|k| served.contains(k)).collect();
    assert!(
        stale.is_empty(),
        "{title:?}: served kinds still listed as seams: {stale:?}"
    );
    let unused: Vec<&&str> = seams
        .iter()
        .filter(|s| !kinds.iter().any(|(_, k)| k == *s))
        .collect();
    assert!(
        unused.is_empty(),
        "{title:?}: seams for kinds the client does not have: {unused:?}"
    );
}

#[test]
fn every_pes2017_http_kind_is_served_or_named_as_a_seam() {
    check_http_kinds(Title::Pes2017, HTTP_KINDS_2017, PES2017_HTTP_SEAMS);
}

#[test]
fn every_pes2018_http_kind_is_served_or_named_as_a_seam() {
    check_http_kinds(Title::Pes2018, HTTP_KINDS_2018, PES2018_HTTP_SEAMS);
}

#[test]
fn every_pes2021_http_kind_is_served_or_named_as_a_seam() {
    check_http_kinds(Title::Pes2021, HTTP_KINDS_2021, PES2021_HTTP_SEAMS);
}

/// PES 2013 URL kinds not served yet, each a seam named in the code that
/// would serve it. Without a URL the client fails that one command itself.
const PES2013_HTTP_SEAMS: &[(&str, &str)] = &[
    (
        "ML_RANKING_BYID",
        "pes2013_ml::http_document: reader not read",
    ),
    (
        "ML_MARKET_PLAYER_PARAM_SIZE",
        "pes2013_ml::http_document: reader not read",
    ),
    (
        "AVATAR",
        "pes2013_settings: answered on the key-value connection only",
    ),
    (
        "RSS",
        "the legends ranking (CMD_GET_LEGENDS_RANKING_BYID) is not served",
    ),
];

/// PES 2013 commands the client's table names but its code never sends.
/// OBSERVED (re-read 2026-10-02 in `pes13-online.bin`, every NUL-delimited
/// copy of each name and every 4-byte reference to each copy): no builder,
/// reply reader or comparison names any of them. The only references are the
/// shared command-kind table (`0x15e07c8`..`0x15e1250`, read by name lookup
/// `0x5af9e0`) and, for some, the (command, error) dialog table
/// (`0x1415db0`..`0x14174fc`), which `0x55b2e0` searches with the name of a
/// reply that has already arrived. See `docs/pes2013-live-commands.md`.
/// Refusing them is harmless, so the report lists them apart from the
/// refusals that are work.
const PES2013_NOT_SENT: &[&str] = &[
    "CMD_APPLY_COMMU_MATCH",
    "CMD_APPLY_COMMU_VERSUSMATCH",
    "CMD_CANCEL_COMMU_MATCH",
    "CMD_CANCEL_COMMU_VERSUSMATCH",
    "CMD_CREATE_COMMU_LEAGUE",
    "CMD_DEL_COMMU_LEAGUEMEMBER",
    "CMD_END_COMMU_LEAGUE",
    "CMD_ENTRY_COMMU_LEAGUECELL",
    "CMD_GET_COMMU_RANKING",
    "CMD_JOIN_COMMU_LEAGUE",
    "CMD_JOIN_COMMU_VERSUS",
    "CMD_LEAVE_COMMU_LEAGUE",
    "CMD_LEAVE_COMMU_VERSUS",
    "CMD_REPLY_COMMU_MATCH",
    "CMD_REPLY_COMMU_VERSUSMATCH",
    "CMD_SET_COMMU_LEAGUE_OPTION",
    "CMD_SET_COMMU_TEAM",
    // Console and other platforms' identity: kind table (and error table)
    // only. PES 2021 sends CMD_SEND_PSID; this client does not.
    "CMD_AUTH_NPTICKET",
    "CMD_SEND_PSID",
    "CMD_SET_XNADDR",
    "CMD_SET_XSESSION",
    // The non-NTL quick match and the room features PC never used. The string
    // CMD_CANCEL_STARTQUICKMATCH is also compared, by the quick-match jobs at
    // 0x10e844f and 0x10ee64c, as the name of a message that arrived; nothing
    // builds it.
    "CMD_CANCEL_STARTQUICKMATCH",
    "CMD_RETRY_AUTOMATCH",
    "CMD_SEND_IPANDPORT",
    "CMD_SEND_ROOMP2PDATA",
    "CMD_SEND_ROOMP2PDATABYPID",
    "CMD_SET_CHATENABLE",
    "CMD_SET_READINFORMATION",
    "CMD_SET_TRACKRECORD",
    "CMD_SET_DLC_CHECK_RES",
    "CMD_REQWATCH_NETWORK_PLAYERNUM",
    "CMD_REQWATCH_QUICK_PLAYERNUM",
    // Absent from the session module's 19-name table (0x5567c0) as well.
    "CMD_UPDATE_ROOMSTATE_SESSION",
    // Competition administration and digests.
    "CMD_ADD_COMPLG_RESULTS",
    "CMD_CREATE_COMPLG",
    "CMD_QUIT_COMPLG",
    "CMD_JOIN_DIGEST",
    "CMD_LEAVE_DIGEST",
    // Master League Online. The bare CMD_SET_ML_NEWS_COMMENT is never sent;
    // the six CMD_SET_ML_NEWS_COMMENT_<kind> commands are (builder 0x68c560).
    "CMD_ACK_ML_MARKET_PRICE",
    "CMD_DECIDE_ML_MYTEAM_PLAYER",
    "CMD_DELETE_ML_MYTEAM",
    "CMD_SET_ML_MYTEAM_TYPE",
    "CMD_SET_ML_NEWS_COMMENT",
    "CMD_REQWATCH_ML_MARKET_PRICE",
    // Re-read 2026-10-02 for the commands the catalog answered from their
    // name alone, by the same test: every copy of the name (NUL-delimited or
    // not, with or without its `CMD_` prefix, and in UTF-16) and every 4-byte
    // reference to each copy. The only references are the kind table and the
    // dialog table (`0x1415c00`..`0x1417600`); `0x916077`, against
    // CMD_SEARCH_ML_ALL, is the middle of `mov [ebp-0x10],eax; jmp`.
    // Communities: the league, team, card-list and ranking-search vocabulary
    // and the room and match lists (docs/pes2013-live-commands.md, sec. 3).
    "CMD_GET_COMMU_ASSISTRANKING",
    "CMD_GET_COMMU_CARDLIST",
    "CMD_GET_COMMU_COMPERANKING",
    "CMD_GET_COMMU_COMPERESULT",
    "CMD_GET_COMMU_GOALRANKING",
    "CMD_GET_COMMU_LEAGUEENTRYCELLINFO",
    "CMD_GET_COMMU_LEAGUELIST",
    "CMD_GET_COMMU_LEAGUE_MEMBER_COUNT",
    "CMD_GET_COMMU_MEMBERRANKING",
    "CMD_GET_COMMU_PASTLEAGUELIST",
    "CMD_GET_COMMU_PASTLEAGUERESULT",
    "CMD_GET_COMMU_TEAM",
    "CMD_GET_COMMU_TEAMLIST",
    "CMD_GET_COMMU_TEAMRANKING",
    "CMD_GET_COMMU_TEAMRESULTS",
    "CMD_SEARCH_COMMU_BYRANKING",
    "CMD_REQWATCHL_COMMU_COMPEMEMBERLIST",
    "CMD_REQWATCHL_COMMU_MATCHLIST",
    "CMD_REQWATCHL_COMMU_PLAYABLEMATCHLIST",
    "CMD_REQWATCHL_COMMU_PLAYABLEVERSUSMATCHLIST",
    "CMD_REQWATCHL_COMMU_ROOMLIST",
    // The room's player list is asked for as CMD_REQWATCHL_ROOMPLAYERLIST_NTL
    // (and _SESSION); the bare name has no builder.
    "CMD_REQWATCHL_ROOMPLAYERLIST",
    // Competitions: the playoff is asked for as
    // CMD_GET_COMPLG_PLAYOFF_MATCH_NTL; digests are never joined.
    "CMD_GET_COMPLG_DIGESTLIST",
    "CMD_GET_COMPLG_PLAYOFF_MATCH",
    // The division notice (parser 0x554320 has no caller either; see
    // docs/pes2013-live-commands.md, Divisions), friend requests, and the
    // weekly ranking dates.
    "CMD_GET_DIVISIONUPDATE",
    "CMD_GET_FRIENDREQ",
    "CMD_GET_WEEKLYRANKINGDATELIST",
    // Master League Online's histories, events, divisions and search
    // (docs/pes2013-live-commands.md, Master League sec. 0).
    "CMD_GET_ML_COMPE_GAMEPLAYERLIST",
    "CMD_GET_ML_DIVISION",
    "CMD_GET_ML_DIVISIONUPDATE",
    "CMD_GET_ML_GAMERESULTS",
    "CMD_GET_ML_MARKET_ENV",
    "CMD_GET_ML_MYTEAM_EVENTLIST",
    "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST_OLD",
    "CMD_GET_ML_MYTEAM_HISTORY",
    "CMD_GET_ML_REGULAREVENTLIST",
    "CMD_GET_ML_TEAM_TYPE_REVISION",
    "CMD_GET_ML_TRADEHISTORY",
    "CMD_SEARCH_ML",
    "CMD_SEARCH_ML_ALL",
    "CMD_SEARCH_ML_LEAGUE",
    "CMD_SEARCH_ML_NATIONAL",
];

/// PES 2013 commands the client can build but, read statically, never reaches
/// on PC, with the evidence. INFERRED, unlike [`PES2013_NOT_SENT`]: a builder
/// exists, and what keeps it from running is a reading of the code that
/// calls it.
const PES2013_UNREACHABLE: &[(&str, &str)] = &[
    (
        "CMD_GET_COMMU_MEMBERSRESULTS",
        "builder 0x563000 has no rel32 call or jump and no pointer to it in the image; the name's \
         only code reference is inside it (0x563064). The live head-to-head is the HTTP \
         CMD_GET_COMMU_MEMBERSRESULTS_VS (crate::pes2013_commu_stats)",
    ),
    (
        "CMD_GET_GAMEADDPOINT",
        "sent only by the post-match unit 0x689a90 from state 3, which its own update never sets \
         (0 -> 1 -> 0x1869e); no write of 2, 3 or 7 to its state (+0xb4) was found. The result \
         arrives as the CMD_WATCH_GAMEADDPOINT push (docs/pes2013-in-match.md)",
    ),
    (
        "CMD_GET_FRIEND_PES_INFO",
        "the session module's slot-4 builder 0x557d80, its poll 0x556e80 and parser 0x5598f0 have no \
         rel32 call or jump and no pointer to any of them; the name is used only by the slot-name \
         table 0x5567c0 that names every slot object as it is created",
    ),
    (
        "CMD_GET_AVATAR",
        "no builder: besides the kind and dialog tables its only reference is the one-entry table \
         0x153e3e8 that the network layer's message splitter (0xca94c0, via 0xca9450) searches. The \
         avatar is fetched as CMD_GET_AVATAR_HTTP",
    ),
    (
    "CMD_JOIN_INVITEDSESSION",
    "builder 0x557fe0 runs only from 0x539050, on a type-10 (invitation) record in the event \
     object 0x19ecc08; nothing on PC writes one (docs/pes2013-live-commands.md, Reachability on PC)",
)];

/// `(section, command, urltype)` for every entry of the client's command table.
fn pes2013_commands() -> Vec<(String, String, Option<String>)> {
    let mut out = Vec::new();
    let mut section = String::new();
    for line in COMMAND_KINDS_2013.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix('[') {
            section = rest.split(']').next().unwrap_or("").to_string();
        } else if t.starts_with("CMD_") || t.starts_with("MSG_") {
            out.push((section.clone(), t.to_string(), None));
        } else if let Some(kind) = t.strip_prefix("urltype=\"") {
            if let Some(last) = out.last_mut() {
                last.2 = Some(kind.trim_end_matches('"').to_string());
            }
        }
    }
    out
}

#[test]
fn every_pes2013_http_kind_is_served_or_named_as_a_seam() {
    let served: Vec<&str> = PES2013_URL_KINDS.iter().map(|(k, _)| *k).collect();
    let seams: Vec<&str> = PES2013_HTTP_SEAMS.iter().map(|(k, _)| *k).collect();
    let mut missing = Vec::new();
    let mut stale = Vec::new();
    for (_, command, kind) in pes2013_commands() {
        let Some(kind) = kind else { continue };
        if !served.contains(&kind.as_str()) && !seams.contains(&kind.as_str()) {
            missing.push(format!("{command} ({kind})"));
        }
        if served.contains(&kind.as_str()) && seams.contains(&kind.as_str()) {
            stale.push(kind);
        }
    }
    assert!(
        missing.is_empty(),
        "HTTP kinds with no URL and no stated seam: {missing:?}"
    );
    assert!(
        stale.is_empty(),
        "served kinds still listed as seams: {stale:?}"
    );
}

#[test]
fn every_command_named_as_not_sent_is_in_the_clients_table() {
    let table: Vec<String> = pes2013_commands().into_iter().map(|(_, c, _)| c).collect();
    for name in PES2013_NOT_SENT
        .iter()
        .chain(PES2013_UNREACHABLE.iter().map(|(c, _)| c))
    {
        assert!(
            table.iter().any(|c| c == name),
            "{name} is not in the client's command table"
        );
    }
    for (name, _) in PES2013_UNREACHABLE {
        assert!(
            !PES2013_NOT_SENT.contains(name),
            "{name} is listed both as not sent and as unreachable"
        );
    }
}

fn request(command: &str, http_kind: Option<&str>) -> KvMessage {
    request_in(command, http_kind, "MENU")
}

fn request_in(command: &str, http_kind: Option<&str>, svrtype: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command)
        .set_num(envelope::RQID, 7)
        .set_text("svrtype", svrtype)
        .set_text("client", "NETCLIENT")
        .set_num("pid", 1);
    if let Some(kind) = http_kind {
        m.set_text("urltype", kind);
    }
    // The arguments a request cannot be answered without, as the client's
    // builders send them: a room to join (`room_id`, `is_invited`, `password`,
    // builder near 0x6241a3) and a player to trade (`gameplayer_id`, market
    // machine 0x6933d0). Without them a handler's refusal is the report's, not
    // the server's.
    match command {
        "CMD_JOIN_ROOM" => {
            m.set_num("room_id", 1)
                .set_text("is_invited", "NO")
                .set_text("password", "");
        }
        "CMD_BUY_ML_MARKET_GAMEPLAYER"
        | "CMD_SELL_ML_MARKET_GAMEPLAYER"
        | "CMD_EXTEND_ML_MARKET_GAMEPLAYER" => {
            m.set_num("gameplayer_id", 1);
        }
        _ => {}
    }
    m
}

/// What answers one command.
fn classify<H: ContextHandler>(
    handler: &H,
    answer: impl Fn(&KvMessage) -> KvMessage,
    command: &str,
) -> String {
    classify_in(handler, answer, command, "MENU")
}

fn classify_in<H: ContextHandler>(
    handler: &H,
    answer: impl Fn(&KvMessage) -> KvMessage,
    command: &str,
    svrtype: &str,
) -> String {
    let m = request_in(command, None, svrtype);
    if handler.world_command(pes_world::ConnId(0), &m).is_some() {
        return "World".into();
    }
    let reply = answer(&m);
    if reply.text(envelope::RESULT) == Some("ERR_REFUSED") {
        return "Refused".into();
    }
    match handler.fidelity(command) {
        Some(Fidelity::Complete) => "Complete",
        Some(Fidelity::Full) => "Full",
        Some(Fidelity::Partial) => "Partial",
        Some(Fidelity::Unmapped) | None => "Unmapped",
    }
    .into()
}

fn print(title: &str, rows: &[(String, String)]) {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, class) in rows {
        *counts.entry(class.as_str()).or_default() += 1;
    }
    println!("\n== {title}: {} commands {counts:?}", rows.len());
    for (command, class) in rows {
        let settled = matches!(
            class.as_str(),
            "Full"
                | "Complete"
                | "World"
                | "Not sent by the client"
                | "Unreachable on PC"
                | "HTTP served"
                | "Push"
                | "Console"
                | "Needs login"
        );
        if !settled {
            println!("{title}\t{class}\t{command}");
        }
    }
}

#[test]
#[ignore = "a report, not a check: cargo test --test gap_report -- --ignored --nocapture"]
fn gap_report() {
    // PES 2013: what the client sends (the table's SENDRECV and REQWATCH
    // sections; WATCH entries are the server's own pushes).
    let p13 = LobbyProfile::menu_and_rooms_with_profiles(
        Title::Pes2013,
        MenuHandler::default().with_player_settings(PlayerSettings::default()),
        None,
    );
    // The per-player handlers (Master League, settings, communities) refuse a
    // request from a connection that has not selected a player, as they should;
    // a live client always has, so the report selects one first.
    let mut select = request("CMD_SET_CURRENTPLAYER", None);
    select.set_num("pid", 1);
    p13.handler().world_command(pes_world::ConnId(0), &select);
    p13.handler()
        .world_side_effect(pes_world::ConnId(0), &select);
    p13.handler().render_world_for(
        pes_world::ConnId(0),
        &pes_world::command::Message::ProfileSelected {
            profile: pes_world::ids::ProfileId(1),
            name: pes_world::model::Name::new("p"),
            detail: None,
        },
    );
    // The market is inside Master League Online, which a client enters with a
    // club; the command table lists the trades before the club's creation.
    p13.answer(&request("CMD_CREATE_ML_MYTEAM", None));
    // The account context answers what the client sends before it reaches the
    // menu (`CMD_SET_LANGUAGE`, observed on a live PES 2013 run with
    // `svrtype="ACCOUNT"`; two of its three builders, at 0x62762e and
    // 0x633714, name that context), so a refusal from the menu is checked
    // there too.
    let account = AccountProfile::new(Title::Pes2013);
    // The gate phase's commands go to the gate: every builder tags
    // `svrtype="GATE"` as a literal (OBSERVED: 0x5909d1, 0x590b7e, 0x590c31,
    // 0x590d4e and the login scene's second CMD_GET_URLLIST at 0x54a38f,
    // 0x593a66, 0x59473b). A deployment's gate serves its server list.
    let gate =
        GateProfile::new(Title::Pes2013).serving(ServerListReply::new(vec![GateServer::new(
            Context::Gate,
            "GATE",
            "127.0.0.1",
            10000,
        )]));
    let served: Vec<&str> = PES2013_URL_KINDS.iter().map(|(k, _)| *k).collect();
    let mut rows = Vec::new();
    for (section, command, kind) in pes2013_commands() {
        let class = match (&section[..], kind) {
            (_, Some(kind)) => {
                if served.contains(&kind.as_str()) {
                    "HTTP served".to_string()
                } else {
                    format!("HTTP no URL ({kind})")
                }
            }
            ("CMD_COMMON_WATCH", _) => continue,
            _ if PES2013_NOT_SENT.contains(&command.as_str()) => {
                "Not sent by the client".to_string()
            }
            _ if PES2013_UNREACHABLE.iter().any(|(c, _)| c == &command) => {
                "Unreachable on PC".to_string()
            }
            _ if GATE_COMMANDS.contains(&command.as_str()) => {
                classify_in(gate.handler(), |m| gate.answer(m), &command, "GATE")
            }
            _ => match classify(p13.handler(), |m| p13.answer(m), &command) {
                // `CMD_GET_PRIVATEINFO` too: its builder (0x63171e) names
                // `svrtype="ACCOUNT"` as a literal.
                class
                    if (class == "Refused" || command == "CMD_GET_PRIVATEINFO")
                        && ACCOUNT_COMMANDS.contains(&command.as_str()) =>
                {
                    classify_in(
                        account.handler(),
                        |m| account.answer(m),
                        &command,
                        "ACCOUNT",
                    )
                }
                class => class,
            },
        };
        rows.push((command, class));
    }
    print("PES 2013", &rows);

    // PES 2017 and 2021: the schema read out of each binary, and each HTTP
    // command's kind, against the one URL list both titles are sent. The
    // profile is a deployment's: the gate serves its server list, which every
    // client of these titles asks for first.
    let served: Vec<&str> = PES2021_URL_KINDS.iter().map(|(k, _)| *k).collect();
    for (title, kinds, seams) in [
        (Title::Pes2017, HTTP_KINDS_2017, PES2017_HTTP_SEAMS),
        (Title::Pes2021, HTTP_KINDS_2021, PES2021_HTTP_SEAMS),
    ] {
        let kinds = http_kinds(kinds);
        // A kind no PC code sends is not work left; it is listed apart, as
        // PES 2013's unsent commands are.
        let unsent = |k: &str| seams.iter().any(|(s, why)| *s == k && *why == NOT_ON_PC);
        let config = Pes2021Config {
            server_list: Some(ServerListReply::new(vec![GateServer::new(
                Context::Gate,
                "GATE",
                "127.0.0.1",
                10000,
            )])),
            ..Pes2021Config::default()
        };
        let p = profile(title, &config);
        let mut rows = Vec::new();
        for (name, command) in schema::for_title(title).unwrap() {
            let class = if command.is_http() {
                match kinds.iter().find(|(c, _)| c == name) {
                    Some((_, k)) if served.contains(k) => "HTTP served".to_string(),
                    Some((_, k)) if unsent(k) => "Not sent by the client".to_string(),
                    Some((_, k)) => format!("HTTP no URL ({k})"),
                    None => "HTTP kind unrecorded".to_string(),
                }
            } else if name.starts_with("CMD_WATCH_") {
                "Push".to_string()
            } else if CONSOLE_ONLY.iter().any(|(c, _)| c == name) {
                "Console".to_string()
            } else {
                let class = classify(p.handler(), |m| p.answer(m), name);
                if class == "Refused" && NEEDS_LOGIN.iter().any(|(c, _)| c == name) {
                    "Needs login".to_string()
                } else {
                    class
                }
            };
            rows.push((name.clone(), class));
        }
        print(&format!("{title:?}"), &rows);
    }
}

/// PES 2010, held against `corpus/pes2010/reference/message-table.txt` (every
/// command the client builds, read from `pes2010.exe`).
mod pes2010 {
    use super::*;

    const TABLE: &str = include_str!("../../../corpus/pes2010/reference/message-table.txt");

    /// Commands the client builds and a server may answer with nothing but its
    /// own envelope: the client does not read a body from them.
    const ENVELOPE_ONLY: &[&str] = &["CMD_DISCONNECT", "CMD_REG_SVRLIST", "CMD_SEND_ABNORMALEND"];

    /// What the client sends, once each: the `send` rows of the table.
    fn sent() -> Vec<String> {
        let mut out: Vec<String> = TABLE
            .lines()
            .filter_map(|l| l.strip_prefix("send "))
            .filter_map(|l| l.split_whitespace().next())
            .map(str::to_string)
            .collect();
        out.sort();
        out.dedup();
        out
    }

    fn profile() -> LobbyProfile {
        LobbyProfile::menu_and_rooms_with_profiles(
            Title::Pes2010,
            MenuHandler::default().with_player_settings(PlayerSettings::default()),
            None,
        )
    }

    /// The gate and the account context answer the commands sent before the
    /// menu is reached.
    fn class_of(command: &str, lobby: &LobbyProfile) -> String {
        if GATE_COMMANDS.contains(&command) {
            let gate = GateProfile::new(Title::Pes2010).serving(ServerListReply::new(vec![
                GateServer::new(Context::Gate, "GATE", "127.0.0.1", 28010),
            ]));
            return classify_in(gate.handler(), |m| gate.answer(m), command, "GATE");
        }
        let class = classify(lobby.handler(), |m| lobby.answer(m), command);
        if class == "Refused" && ACCOUNT_COMMANDS.contains(&command) {
            let account = AccountProfile::new(Title::Pes2010);
            return classify_in(account.handler(), |m| account.answer(m), command, "ACCOUNT");
        }
        class
    }

    #[test]
    fn the_table_names_commands() {
        assert!(sent().len() > 150, "{} commands", sent().len());
    }

    /// Commands the client builds that this server refuses (`ERR_REFUSED`,
    /// the catalog's answer for a mutation nothing maps), each a seam with its
    /// reason. A client refused gets a code and shows its own dialog; a command
    /// answered with nothing would leave it waiting.
    const REFUSED_SEAMS: &[(&str, &str)] = &[
        ("CMD_APPLY_COMMU_MATCH", COMMUNITIES),
        ("CMD_CANCEL_COMMU_MATCH", COMMUNITIES),
        ("CMD_CREATE_COMMU_LEAGUE", COMMUNITIES),
        ("CMD_DEL_COMMU_LEAGUEMEMBER", COMMUNITIES),
        ("CMD_END_COMMU_LEAGUE", COMMUNITIES),
        ("CMD_ENTRY_COMMU_LEAGUECELL", COMMUNITIES),
        ("CMD_JOIN_COMMU_LEAGUE", COMMUNITIES),
        ("CMD_LEAVE_COMMU_LEAGUE", COMMUNITIES),
        ("CMD_REPLY_COMMU_MATCH", COMMUNITIES),
        ("CMD_SET_COMMU_TEAM", COMMUNITIES),
        (
            "CMD_SET_FDPROFILE",
            "the friendly-division lobby's profile (player_name, selfreport_level, position_want); that lobby \
             (svrtype FDLOBBY) is not served",
        ),
        (
            "CMD_START_QUICKMATCH",
            "the non-NTL quick-match job's start message (builder 0x7c3806); a PC run's search went out as \
             MSG_QUICK_REQ_MATCHING_START (OBSERVED) and this command was never sent",
        ),
    ];

    const COMMUNITIES: &str = "communities and community leagues: not implemented for PES 2010";

    /// A command the client sends and this server refuses is a named seam.
    #[test]
    fn every_refused_pes2010_command_is_a_named_seam_and_no_seam_is_stale() {
        let lobby = profile();
        let refused: Vec<String> = sent()
            .into_iter()
            .filter(|c| !ENVELOPE_ONLY.contains(&c.as_str()))
            .filter(|c| class_of(c, &lobby) == "Refused")
            .collect();
        let unnamed: Vec<&String> = refused
            .iter()
            .filter(|c| !REFUSED_SEAMS.iter().any(|(n, _)| n == c))
            .collect();
        assert!(
            unnamed.is_empty(),
            "PES 2010 commands refused with no stated seam: {unnamed:?}"
        );
        let stale: Vec<&str> = REFUSED_SEAMS
            .iter()
            .map(|(n, _)| *n)
            .filter(|n| !refused.iter().any(|c| c == n))
            .collect();
        assert!(
            stale.is_empty(),
            "seams for commands no longer refused: {stale:?}"
        );
        let unknown: Vec<&str> = REFUSED_SEAMS
            .iter()
            .map(|(n, _)| *n)
            .filter(|n| !sent().iter().any(|c| c == n))
            .collect();
        assert!(
            unknown.is_empty(),
            "seams for commands the client does not send: {unknown:?}"
        );
    }

    #[test]
    #[ignore = "a report, not a check: cargo test --test gap_report pes2010 -- --ignored --nocapture"]
    fn gap_report() {
        let lobby = profile();
        let rows: Vec<(String, String)> = sent()
            .into_iter()
            .map(|c| (class_of(&c, &lobby), c))
            .map(|(a, b)| (b, a))
            .collect();
        print("PES 2010", &rows);
    }
}
