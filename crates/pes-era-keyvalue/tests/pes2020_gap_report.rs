//! Every command PES 2020's client defines, held against what this server
//! answers it with, so a command nothing answers is found in one pass.
//!
//! The vocabulary is `corpus/pes2020/reference/command-names.txt` (443 names
//! read out of the client's image); the shapes are `command-schema.txt`
//! (392 of them). `corpus/pes2020/reference/gap-report.txt` is this test's
//! output: `PES2020_GAP_WRITE=<path> cargo test --test pes2020_gap_report
//! -- --ignored write_the_report` regenerates it, and the guard compares.

use std::collections::BTreeSet;

use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_era_keyvalue::schema;
use pes_era_keyvalue::service::ContextHandler;
use pes_era_keyvalue::svrlist::{GateServer, ServerListReply};
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, Title};

const NAMES: &str = include_str!("../../../corpus/pes2020/reference/command-names.txt");
const REPORT: &str = include_str!("../../../corpus/pes2020/reference/gap-report.txt");
const HTTP_KINDS: &str = include_str!("../../../corpus/pes2020/reference/http-urltypes.txt");
const PEER_COMMANDS: &str = include_str!("../../../corpus/pes2021/reference/peer-commands.txt");

/// Names that are in the client's image and travel by no request/reply path
/// this server answers, with the reason. READ means the schema or the image
/// says so; INFERRED means it follows from the name and a sibling title.
const CONSOLE: &[(&str, &str)] = &[
    (
        "CMD_AUTH_NPTICKET",
        "PlayStation Network login; a PC client authenticates with CMD_AUTH_STEAM",
    ),
    ("CMD_SET_XSESSION", "Xbox Live session; console only"),
    (
        "CMD_GET_ONLINE_ID",
        "the platform online id (the PlayStation field `online_id` of every player record); INFERRED from the name",
    ),
    (
        "CMD_GET_ONLINE_ID_CLIENT",
        "the platform online id, client form; INFERRED from the name",
    ),
    (
        "CMD_GET_COOP_ROOM_PLATFORM_SESSION",
        "a console platform session for a co-op room; INFERRED from the name and `xsession_info`/`psn_user_id` beside it",
    ),
    (
        "CMD_SET_COOP_ROOM_PLATFORM_SESSION",
        "a console platform session for a co-op room; INFERRED from the name",
    ),
];

/// Names with no encoder or decoder class in the image (the extractor found
/// none) that read as the client's own result markers and header sizes, not
/// commands: nothing sends them to a server. INFERRED from the names and from
/// there being no class for them; `MSG_*` are lengths.
/// Relay records PES 2020 shares with PES 2021's peer set but that file does
/// not list. INFERRED from the names (team select, match plan and kick
/// notices between room members; the random-selection trade is a co-op room
/// exchange); none has a request class in the image.
const PEER_EXTRA: &[&str] = &[
    "CMD_DECIDE_TEAM_SELECT",
    "CMD_SYNC_MATCHPLAN_DATA",
    "CMD_SEND_KICK_REQUEST",
    "CMD_RESULT_RANDOMSELECTION_LOTTERY",
    "CMD_RESULT_RANDOMSELECTION_TRADE",
    "CMD_SYNC_RANDOMSELECTION_TRADE",
];

/// Names the client carries but never sends on PC: the trial build's commands
/// and the client's own statistics labels (`CMD_LATENCY_*`,
/// `CMD_DEQUEUE_HZ_RATE_*`, `CMD_ACTIVE_CURSOR`, matched by prefix below).
const NOT_SENT: &[&str] = &[
    "CMD_SET_TRIAL_MATCH_DATA",
    "CMD_SEND_TRIAL_AUTHORIZATION_CODE",
];

const MARKERS: &[&str] = &["CMD_ERR", "CMD_LACK", "CMD_RES_NULL", "CMD_SENDFAILED"];

fn names() -> Vec<&'static str> {
    NAMES
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("CMD_") || l.starts_with("MSG_"))
        .collect()
}

fn http_commands() -> BTreeSet<&'static str> {
    HTTP_KINDS
        .lines()
        .filter(|l| l.starts_with("CMD_"))
        .filter_map(|l| l.split_whitespace().next())
        .collect()
}

/// The records members exchange on the game relay, which PES 2020 shares with
/// PES 2021 (the same `CMD_*` names beside the same relay library).
fn peer_commands() -> BTreeSet<&'static str> {
    PEER_COMMANDS
        .split(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
        .filter(|w| w.starts_with("CMD_") && w.len() > 4)
        .collect()
}

fn config() -> Pes2021Config {
    Pes2021Config {
        server_list: Some(ServerListReply::new(vec![GateServer::new(
            Context::Gate,
            "GATE",
            "127.0.0.1",
            10000,
        )])),
        ..Pes2021Config::default()
    }
}

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command)
        .set_num(envelope::RQID, 7)
        .set_text("svrtype", "MENU")
        .set_text("client", "NETCLIENT")
        .set_num("pid", 1);
    m
}

const ENVELOPE: &[&str] = &["msg", "msgid", "rqid", "result", "svrtype", "client"];

fn keys(m: &KvMessage) -> BTreeSet<String> {
    m.iter()
        .map(|(k, _)| k.to_string())
        .filter(|k| !ENVELOPE.contains(&k.as_str()))
        .collect()
}

/// The handler of the title's chain that claims `command`, in chain order.
fn handler_of(title: Title, command: &str) -> &'static str {
    claimed_by(title, command).0
}

/// The claiming handler and whether it answers a bare request itself, as
/// opposed to routing it to the World.
fn claimed_by(title: Title, command: &str) -> (&'static str, bool) {
    let p = profile(title, &config());
    let h = p.handler();
    let m = request(command);
    // A handler claims a command by its table, by answering it, or by routing
    // it to the World. A bare request reaches the World handlers without a
    // session, so the table is what says they own it.
    let claims = |x: &dyn ContextHandler| {
        x.fidelity(command).is_some()
            || x.world_command(pes_world::ConnId(0), &m).is_some()
            || x.answer(&m).is_some()
    };
    let rest = &h.second;
    let tail = &rest.second;
    let inner = &tail.second;
    let acct = &inner.second.second;
    let order: Vec<(&'static str, &dyn ContextHandler)> = vec![
        ("features", &h.first.first),
        ("competitions", &h.first.second.first),
        ("myclub", &h.first.second.second),
        ("world", &rest.first),
        ("coop", &tail.first.first),
        ("clans", &tail.first.second.first),
        ("social", &tail.first.second.second.first),
        ("divisions", &tail.first.second.second.second),
        ("rooms", &inner.first.first),
        ("news", &inner.first.second),
        ("gate", &inner.second.first),
        ("account", &acct.first),
        ("menu2021", &acct.second.first),
        ("competition", &acct.second.second.first.first),
        ("settings", &acct.second.second.first.second.first),
        ("competition-entry", &acct.second.second.first.second.second),
        ("menu-generic", &acct.second.second.second.first),
        ("catalog", &acct.second.second.second.second.first),
        ("schema", &acct.second.second.second.second.second),
    ];
    order
        .into_iter()
        .find(|(_, x)| claims(*x))
        .map_or(("none", false), |(n, x)| (n, x.answer(&m).is_some()))
}

struct Row {
    command: &'static str,
    handler: &'static str,
    source: &'static str,
    request: &'static str,
    verdict: String,
}

fn distance(reply: &BTreeSet<String>, reads: &BTreeSet<String>) -> usize {
    reply.symmetric_difference(reads).count()
}

/// Which sibling's request the PES 2020 schema's `sends` equals (without the
/// envelope's `msgid`, which PES 2019's encoder lacks).
fn request_match(command: &str) -> &'static str {
    let sends = |title| {
        schema::for_title(title)
            .and_then(|s| s.get(command))
            .map(|c| {
                c.sends
                    .iter()
                    .filter(|f| f.as_str() != "msgid")
                    .cloned()
                    .collect::<BTreeSet<String>>()
            })
    };
    let Some(mine) = sends(Title::Pes2020) else {
        return "no schema";
    };
    match (
        sends(Title::Pes2019).map(|s| s == mine),
        sends(Title::Pes2021).map(|s| s == mine),
    ) {
        (Some(true), Some(true)) => "2019=2021",
        (Some(true), _) => "2019",
        (_, Some(true)) => "2021",
        (None, None) => "2020 only",
        _ => "differs",
    }
}

fn rows() -> Vec<Row> {
    let cfg = config();
    let p18 = profile(Title::Pes2020, &cfg);
    let p17 = profile(Title::Pes2019, &cfg);
    let p21 = profile(Title::Pes2021, &cfg);
    let schema18 = schema::for_title(Title::Pes2020);
    let http = http_commands();
    let peers = peer_commands();
    let mut out = Vec::new();
    for command in names() {
        let request_shape = request_match(command);
        let side = |source: &'static str, verdict: &str| Row {
            command,
            handler: "-",
            source,
            request: request_shape,
            verdict: verdict.to_string(),
        };
        if command.starts_with("MSG_") || MARKERS.contains(&command) {
            out.push(side(
                "internal",
                "NOT A COMMAND: a client-side marker or header size",
            ));
            continue;
        }
        if let Some((_, why)) = CONSOLE.iter().find(|(c, _)| *c == command) {
            out.push(side("console", &format!("CONSOLE, not sent on PC: {why}")));
            continue;
        }
        if NOT_SENT.contains(&command)
            || command.starts_with("CMD_LATENCY_")
            || command.starts_with("CMD_DEQUEUE_HZ_RATE_")
            || command == "CMD_ACTIVE_CURSOR"
        {
            out.push(side("not sent", "NOT SENT on PC: see NOT_SENT in the test"));
            continue;
        }
        if peers.contains(command) || PEER_EXTRA.contains(&command) {
            out.push(side(
                "peer",
                "PEER: a record on the game relay, not a server command (corpus/pes2021/reference/peer-commands.txt)",
            ));
            continue;
        }
        if http.contains(command) {
            out.push(side(
                "http",
                "HTTP: the asset service, MessagePack, PES 2021's paths",
            ));
            continue;
        }
        let m = request(command);
        let handler = handler_of(Title::Pes2020, command);
        let (h17, h21) = (
            handler_of(Title::Pes2019, command),
            handler_of(Title::Pes2021, command),
        );
        let (r18, r17, r21) = (p18.answer(&m), p17.answer(&m), p21.answer(&m));
        let answered_directly = claimed_by(Title::Pes2020, command).1;
        let refused = handler == "none";
        let (k18, k17, k21) = (keys(&r18), keys(&r17), keys(&r21));
        let source = if refused {
            "none"
        } else if matches!(handler, "catalog" | "schema") {
            "catalog"
        } else if handler == h17 && handler != h21 {
            "2019"
        } else if handler == h21 && handler != h17 {
            "2021"
        } else if handler == h17 && handler == h21 {
            // Both siblings run the same handler, which may still reply
            // differently by title; the reply fields say which it follows.
            if !answered_directly {
                "shared"
            } else if k18 == k17 && k18 != k21 {
                "2019"
            } else if k18 == k21 && k18 != k17 {
                "2021"
            } else {
                "shared"
            }
        } else {
            "2020"
        };
        let reads: Option<BTreeSet<String>> = schema18.and_then(|s| s.get(command)).map(|c| {
            c.reads
                .iter()
                .map(|(n, _)| n.clone())
                .filter(|n| !ENVELOPE.contains(&n.as_str()))
                .collect()
        });
        let verdict = if refused {
            "UNANSWERED".to_string()
        } else if !answered_directly {
            format!("ROUTED: {handler} renders it from the World")
        } else if let Some(reads) = reads {
            let extra: Vec<&String> = k18.difference(&reads).collect();
            let better = match distance(&k17, &reads).cmp(&distance(&k21, &reads)) {
                std::cmp::Ordering::Less => "2019 closer",
                std::cmp::Ordering::Greater => "2021 closer",
                std::cmp::Ordering::Equal => "tie",
            };
            if extra.is_empty() && reads.is_empty() {
                "MATCH (result only)".to_string()
            } else if extra.is_empty() {
                format!(
                    "MATCH ({} of {} read fields; {better})",
                    k18.len(),
                    reads.len()
                )
            } else {
                format!("EXTRA fields {extra:?} ({better})")
            }
        } else {
            "NO SCHEMA".to_string()
        };
        out.push(Row {
            command,
            handler,
            source,
            request: request_shape,
            verdict,
        });
    }
    out
}

fn render(rows: &[Row]) -> String {
    let mut s = String::from(
        "# PES 2020 gap report: every name in command-names.txt held against the chain a pes2020 listener\n\
         # runs. Generated by crates/pes-era-keyvalue/tests/pes2020_gap_report.rs; do not edit by hand.\n\
         # handler: the first handler of the chain that claims the command, asked with a bare request (pid 1, no\n\
         #   login), so a command that needs a logged-in player shows the refusal of the handler that owns it.\n\
         # source: whose reply shape the answer has: 2019, 2021, shared (both alike), 2020 (neither), world (rendered\n\
         #   from the World), catalog (the catalog's or the schema's acknowledgement), http, peer, console, internal, none.\n\
         # request: which sibling's (PES 2019's or PES 2021's) request fields PES 2020's schema `sends` equals (msgid ignored).\n\
         # verdict: the reply's fields against PES 2020's schema `reads` (corpus/pes2020/reference/command-schema.txt).\n\
         # command\thandler\tsource\trequest\tverdict\n",
    );
    for r in rows {
        s.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\n",
            r.command, r.handler, r.source, r.request, r.verdict
        ));
    }
    s
}

#[test]
#[ignore = "writes the report: PES2020_GAP_WRITE=<path>"]
fn write_the_report() {
    let text = render(&rows());
    let path = std::env::var("PES2020_GAP_WRITE").expect("PES2020_GAP_WRITE");
    std::fs::write(path, text).unwrap();
}

#[test]
fn the_committed_report_is_current() {
    assert_eq!(
        REPORT,
        render(&rows()),
        "regenerate corpus/pes2020/reference/gap-report.txt"
    );
}

#[test]
fn every_name_is_in_the_report_once() {
    let rows = rows();
    assert_eq!(rows.len(), 443);
    let distinct: BTreeSet<&str> = rows.iter().map(|r| r.command).collect();
    assert_eq!(distinct.len(), rows.len());
}

/// A command PES 2020's client sends that nothing answers fails here; a
/// command that is not the server's (a relay record, a console-only command, a
/// marker) is classified above and never reaches this check.
#[test]
fn no_pes2020_command_is_answered_by_nothing() {
    let unanswered: Vec<&str> = rows()
        .iter()
        .filter(|r| r.verdict == "UNANSWERED")
        .map(|r| r.command)
        .collect();
    assert!(unanswered.is_empty(), "answered by nothing: {unanswered:?}");
}
