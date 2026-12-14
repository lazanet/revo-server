//! Every command PES 2014's client defines, held against what this server
//! answers it with, so a command nothing answers is found in one pass.
//!
//! The vocabulary is `corpus/pes2014/reference/command-names.txt` (names read
//! out of the client's image); the shapes are `command-schema.txt` (192 of
//! them, READ from the client's generated codecs).
//! `corpus/pes2014/reference/gap-report.txt` is this test's output:
//! `PES2014_GAP_WRITE=<path> cargo test --test pes2014_gap_report -- --ignored
//! write_the_report` regenerates it, and the guard compares.

use std::collections::BTreeSet;

use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_era_keyvalue::schema;
use pes_era_keyvalue::service::ContextHandler;
use pes_era_keyvalue::svrlist::{GateServer, ServerListReply};
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, Title};

const NAMES: &str = include_str!("../../../corpus/pes2014/reference/command-names.txt");
const REPORT: &str = include_str!("../../../corpus/pes2014/reference/gap-report.txt");
const PEER_COMMANDS: &str = include_str!("../../../corpus/pes2021/reference/peer-commands.txt");

/// Names whose platform the schema does not say but whose spelling does: a
/// console login and a console session. INFERRED from the names; a PC client
/// authenticates and plays without them.
const CONSOLE: &[(&str, &str)] = &[
    (
        "CMD_AUTH_NPTICKET",
        "PlayStation Network login; INFERRED from the name",
    ),
    (
        "CMD_SET_XSESSION",
        "Xbox Live session; INFERRED from the name",
    ),
    (
        "CMD_SET_XNADDR",
        "Xbox network address; INFERRED from the name",
    ),
    (
        "CMD_SEND_PSID",
        "PlayStation identity; INFERRED from the name",
    ),
];

fn names() -> Vec<&'static str> {
    NAMES
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("CMD_") || l.starts_with("MSG_"))
        .collect()
}

/// The records members exchange on the game relay, which PES 2014 shares with
/// PES 2021 (the same `CMD_*` names beside the same relay library).
fn peer_commands() -> BTreeSet<&'static str> {
    PEER_COMMANDS
        .split(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
        .filter(|w| w.starts_with("CMD_") && w.len() > 4)
        .collect()
}

/// Whether the schema's encoder writes no `svrtype`: a record on the game
/// relay between members (READ: every server command's encoder writes it, and
/// the relay records of PES 2021 do not).
fn is_relay_record(command: &str) -> bool {
    schema::for_title(Title::Pes2014)
        .and_then(|s| s.get(command))
        .is_some_and(|c| !c.is_http() && !c.sends.iter().any(|f| f == "svrtype"))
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
        ("myclub", &h.first.second.second.first),
        ("ml", &h.first.second.second.second),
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
    evidence: &'static str,
    verdict: String,
}

fn distance(reply: &BTreeSet<String>, reads: &BTreeSet<String>) -> usize {
    reply.symmetric_difference(reads).count()
}

/// Which siblings' request the PES 2014 schema's `sends` equals (without the
/// envelope's `msgid`, which PES 2017's encoder lacks).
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
    let Some(mine) = sends(Title::Pes2014) else {
        return "no schema";
    };
    match (
        sends(Title::Pes2017).map(|s| s == mine),
        sends(Title::Pes2021).map(|s| s == mine),
    ) {
        (Some(true), Some(true)) => "2017=2021",
        (Some(true), _) => "2017",
        (_, Some(true)) => "2021",
        (None, None) => "2014 only",
        _ => "differs",
    }
}

fn rows() -> Vec<Row> {
    let cfg = config();
    let p14 = profile(Title::Pes2014, &cfg);
    let p17 = profile(Title::Pes2017, &cfg);
    let p21 = profile(Title::Pes2021, &cfg);
    let schema14 = schema::for_title(Title::Pes2014);
    let peers = peer_commands();
    let mut out = Vec::new();
    for command in names() {
        let request_shape = request_match(command);
        let in_schema = schema14.is_some_and(|s| s.contains_key(command));
        let evidence = if in_schema {
            "READ fields"
        } else {
            "NAME only"
        };
        let side = |source: &'static str, verdict: &str| Row {
            command,
            handler: "-",
            source,
            request: request_shape,
            evidence,
            verdict: verdict.to_string(),
        };
        if let Some((_, why)) = CONSOLE.iter().find(|(c, _)| *c == command) {
            out.push(side("console", &format!("CONSOLE, not sent on PC: {why}")));
            continue;
        }
        if peers.contains(command) || is_relay_record(command) {
            out.push(side(
                "peer",
                "PEER: a record on the game relay, not a server command",
            ));
            continue;
        }
        if schema14
            .and_then(|s| s.get(command))
            .is_some_and(|c| c.is_http())
        {
            out.push(side("http", "HTTP: the asset service, a query string"));
            continue;
        }
        let m = request(command);
        let handler = handler_of(Title::Pes2014, command);
        let (h17, h21) = (
            handler_of(Title::Pes2017, command),
            handler_of(Title::Pes2021, command),
        );
        // The wire pruning of a 2014 reply, so a field the decoder does not
        // read is not counted as sent.
        let r14 = pes_era_keyvalue::pes2018_reply::conform_for(Title::Pes2014, &p14.answer(&m));
        let (r17, r21) = (p17.answer(&m), p21.answer(&m));
        let answered_directly = claimed_by(Title::Pes2014, command).1;
        let refused = handler == "none";
        let (k14, k17, k21) = (keys(&r14), keys(&r17), keys(&r21));
        let push = pes_era_keyvalue::pes2014_pushes::PUSHES
            .iter()
            .find(|(c, _)| *c == command);
        let untriggered = pes_era_keyvalue::pes2014_pushes::UNTRIGGERED
            .iter()
            .find(|(c, _)| *c == command);
        let source = if refused {
            "none"
        } else if push.is_some() {
            "push"
        } else if matches!(handler, "catalog" | "schema") {
            "catalog"
        } else if handler == h17 && handler != h21 {
            "2017"
        } else if handler == h21 && handler != h17 {
            "2021"
        } else if handler == h17 && handler == h21 {
            if !answered_directly {
                "shared"
            } else if k14 == k17 && k14 != k21 {
                "2017"
            } else if k14 == k21 && k14 != k17 {
                "2021"
            } else {
                "shared"
            }
        } else {
            "2014"
        };
        let reads: Option<BTreeSet<String>> = schema14.and_then(|s| s.get(command)).map(|c| {
            c.reads
                .iter()
                .map(|(n, _)| n.clone())
                .filter(|n| !ENVELOPE.contains(&n.as_str()))
                .collect()
        });
        let only_acknowledged = matches!(handler, "catalog" | "schema");
        let verdict = if refused {
            "UNANSWERED".to_string()
        } else if let Some((_, trigger)) = push {
            format!("PUSH: sent when {trigger}")
        } else if let Some((_, missing)) = untriggered {
            format!("OPEN: {missing}")
        } else if only_acknowledged && !in_schema {
            "OPEN: the name has no decoder in the image, acknowledged NOERR (SEAM)".to_string()
        } else if only_acknowledged && reads.as_ref().is_some_and(|r| !r.is_empty()) {
            format!(
                "OPEN: acknowledged only; the decoder reads {} fields",
                reads.as_ref().map_or(0, |r| r.len())
            )
        } else if !answered_directly {
            format!("ROUTED: {handler} renders it from the World")
        } else if let Some(reads) = reads {
            let extra: Vec<&String> = k14.difference(&reads).collect();
            let better = match distance(&k17, &reads).cmp(&distance(&k21, &reads)) {
                std::cmp::Ordering::Less => "2017 closer",
                std::cmp::Ordering::Greater => "2021 closer",
                std::cmp::Ordering::Equal => "tie",
            };
            if extra.is_empty() && reads.is_empty() {
                "MATCH (result only)".to_string()
            } else if extra.is_empty() {
                format!(
                    "MATCH ({} of {} read fields; {better})",
                    k14.len(),
                    reads.len()
                )
            } else {
                format!("EXTRA fields {extra:?} ({better})")
            }
        } else {
            "ANSWERED: the name has no decoder in the image (SEAM)".to_string()
        };
        out.push(Row {
            command,
            handler,
            source,
            request: request_shape,
            evidence,
            verdict,
        });
    }
    out
}

fn render(rows: &[Row]) -> String {
    let mut s = String::from(
        "# PES 2014 gap report: every name in command-names.txt held against the chain a pes2014 listener\n\
         # runs. Generated by crates/pes-era-keyvalue/tests/pes2014_gap_report.rs; do not edit by hand.\n\
         # handler: the first handler of the chain that claims the command, asked with a bare request (pid 1, no\n\
         #   login), so a command that needs a logged-in player shows the refusal of the handler that owns it.\n\
         # source: whose reply shape the answer has: 2017, 2021, shared (both alike), 2014 (neither), catalog (the\n\
         #   catalog's or the schema's acknowledgement), push (a server push, sent on a World message), http, peer, console, none. Routed commands are rendered from\n\
         #   the World by the handler named.\n\
         # request: which siblings' request fields PES 2014's schema `sends` equals (msgid ignored).\n\
         # evidence: READ fields = the field lists come from the client's generated codec for the command; NAME only =\n\
         #   the image holds the name and no codec class. Values are INFERRED from the sibling whose shape matches.\n\
         # verdict: the reply's fields against PES 2014's schema `reads` (corpus/pes2014/reference/command-schema.txt).\n\
         # command\thandler\tsource\trequest\tevidence\tverdict\n",
    );
    for r in rows {
        s.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\n",
            r.command, r.handler, r.source, r.request, r.evidence, r.verdict
        ));
    }
    s
}

#[test]
#[ignore = "writes the report: PES2014_GAP_WRITE=<path>"]
fn write_the_report() {
    let text = render(&rows());
    let path = std::env::var("PES2014_GAP_WRITE").expect("PES2014_GAP_WRITE");
    std::fs::write(path, text).unwrap();
}

#[test]
fn the_committed_report_is_current() {
    assert_eq!(
        REPORT,
        render(&rows()),
        "regenerate corpus/pes2014/reference/gap-report.txt"
    );
}

#[test]
fn every_name_is_in_the_report_once() {
    let rows = rows();
    assert_eq!(rows.len(), names().len());
    let distinct: BTreeSet<&str> = rows.iter().map(|r| r.command).collect();
    assert_eq!(distinct.len(), rows.len());
}

/// A command PES 2014's client sends that nothing answers fails here; a
/// command that is not the server's (a relay record, a console-only command)
/// is classified above and never reaches this check.
#[test]
fn no_pes2014_command_is_answered_by_nothing() {
    let unanswered: Vec<&str> = rows()
        .iter()
        .filter(|r| r.verdict == "UNANSWERED")
        .map(|r| r.command)
        .collect();
    assert!(unanswered.is_empty(), "answered by nothing: {unanswered:?}");
}
