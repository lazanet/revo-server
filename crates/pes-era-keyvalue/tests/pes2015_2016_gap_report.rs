//! Every command PES 2015's and PES 2016's clients define, held against what
//! this server answers it with, so a command nothing answers is found in one
//! pass.
//!
//! The vocabularies are `corpus/pes2015/reference/command-names.txt` and
//! `corpus/pes2016/reference/command-names.txt`, read out of the clients'
//! images (OBSERVED, static). Neither image has a command schema extracted, so
//! the reply fields are compared with PES 2017's schema, whose codecs they
//! share for all but a handful of names (`corpus/pes2015/reference/vocabulary-diff.txt`);
//! that comparison is INFERRED. `corpus/pes201{5,6}/reference/gap-report.txt` is
//! this test's output: `PES2015_GAP_WRITE=<dir> cargo test --test
//! pes2015_2016_gap_report -- --ignored write_the_reports` writes
//! `<dir>/pes2015.txt` and `<dir>/pes2016.txt`, and the guard compares.

use std::collections::BTreeSet;

use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_era_keyvalue::schema;
use pes_era_keyvalue::service::ContextHandler;
use pes_era_keyvalue::svrlist::{GateServer, ServerListReply};
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, Title};

const NAMES_15: &str = include_str!("../../../corpus/pes2015/reference/command-names.txt");
const NAMES_16: &str = include_str!("../../../corpus/pes2016/reference/command-names.txt");
const REPORT_15: &str = include_str!("../../../corpus/pes2015/reference/gap-report.txt");
const REPORT_16: &str = include_str!("../../../corpus/pes2016/reference/gap-report.txt");
const HTTP_KINDS: &str = include_str!("../../../corpus/pes2017/reference/http-urltypes.txt");
const PEER_COMMANDS: &str = include_str!("../../../corpus/pes2021/reference/peer-commands.txt");

/// Names the client carries and a PC client never sends: the PlayStation
/// login, the Xbox session, and the server-side spellings of the HTTP ranking
/// commands (the client sends the `_CLIENT` forms). INFERRED from the names.
const NOT_SENT: &[(&str, &str)] = &[
    ("CMD_AUTH_NPTICKET", "PlayStation Network login"),
    ("CMD_SET_XSESSION", "Xbox Live session"),
    (
        "CMD_GET_DIVISION_RANKING_BYID",
        "HTTP ranking, server spelling",
    ),
    (
        "CMD_GET_MYCLUB_RANKING_BYID",
        "HTTP ranking, server spelling",
    ),
    ("CMD_GET_RANKING_BYID", "HTTP ranking, server spelling"),
];

/// Names that read as the client's own markers, not commands.
const MARKERS: &[&str] = &["CMD_ERR", "CMD_LACK", "CMD_RES_NULL", "CMD_SENDFAILED"];

/// Relay records the room members exchange that the peer list may not carry.
const PEER_EXTRA: &[&str] = &[
    "CMD_DECIDE_TEAM_SELECT",
    "CMD_SYNC_MATCHPLAN_DATA",
    "CMD_COMPLETE_MATCH_MENU",
    "CMD_UPDATE_MATCH_MENU",
];

fn names(text: &'static str) -> Vec<&'static str> {
    text.lines()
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

/// The handler of the title's chain that claims `command`, in chain order, and
/// whether it answers a bare request itself rather than routing it to the
/// World.
fn claimed_by(title: Title, command: &str) -> (&'static str, bool) {
    let p = profile(title, &config());
    let h = p.handler();
    let m = request(command);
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
    verdict: String,
}

fn rows(title: Title, text: &'static str) -> Vec<Row> {
    let p = profile(title, &config());
    let own = schema::for_title(title);
    let http = http_commands();
    let peers = peer_commands();
    let mut out = Vec::new();
    for command in names(text) {
        let side = |verdict: &str| Row {
            command,
            handler: "-",
            verdict: verdict.to_string(),
        };
        if command.starts_with("MSG_") || MARKERS.contains(&command) {
            out.push(side("NOT A COMMAND: a client-side marker or header size"));
            continue;
        }
        if let Some((_, why)) = NOT_SENT.iter().find(|(c, _)| *c == command) {
            out.push(side(&format!("NOT SENT on PC: {why}")));
            continue;
        }
        if peers.contains(command) || PEER_EXTRA.contains(&command) {
            out.push(side(
                "PEER: a record on the game relay, not a server command",
            ));
            continue;
        }
        if http.contains(command) {
            out.push(side("HTTP: the asset service"));
            continue;
        }
        let m = request(command);
        let (handler, direct) = claimed_by(title, command);
        let reply = keys(&p.answer(&m));
        let reads: Option<BTreeSet<String>> = own.and_then(|s| s.get(command)).map(|c| {
            c.reads
                .iter()
                .map(|(n, _)| n.clone())
                .filter(|n| !ENVELOPE.contains(&n.as_str()))
                .collect()
        });
        let verdict = if handler == "none" {
            "UNANSWERED".to_string()
        } else if !direct {
            format!("ROUTED: {handler} renders it from the World")
        } else if let Some(reads) = reads {
            let extra: Vec<&String> = reply.difference(&reads).collect();
            if extra.is_empty() && reads.is_empty() {
                "MATCH (result only)".to_string()
            } else if extra.is_empty() {
                format!("MATCH ({} of {} read fields)", reply.len(), reads.len())
            } else {
                format!("EXTRA fields {extra:?}")
            }
        } else if matches!(handler, "catalog" | "schema") {
            "ACKNOWLEDGED: the name has no decoder in the image, the catalog's bare answer (SEAM)"
                .to_string()
        } else {
            "NO SCHEMA".to_string()
        };
        out.push(Row {
            command,
            handler,
            verdict,
        });
    }
    out
}

fn render(title: &str, rows: &[Row]) -> String {
    let lower = title.to_lowercase().replace(' ', "");
    let mut s = format!(
        "# {title} gap report: every name in command-names.txt held against the chain a {lower} listener\n\
         # runs (PES 2017's handlers on {title}'s wire). Generated by\n\
         # crates/pes-era-keyvalue/tests/pes2015_2016_gap_report.rs; do not edit by hand.\n\
         # handler: the first handler of the chain that claims the command, asked with a bare request (pid 1, no\n\
         #   login), so a command that needs a logged-in player shows the refusal of the handler that owns it.\n\
         # verdict: the reply's fields against {title}'s own schema `reads` (corpus/{lower}/reference/command-schema.txt).\n\
         # command\thandler\tverdict\n"
    );
    for r in rows {
        s.push_str(&format!("{}\t{}\t{}\n", r.command, r.handler, r.verdict));
    }
    s
}

fn both() -> [(Title, &'static str, &'static str, &'static str); 2] {
    [
        (Title::Pes2015, "PES 2015", NAMES_15, REPORT_15),
        (Title::Pes2016, "PES 2016", NAMES_16, REPORT_16),
    ]
}

#[test]
#[ignore = "writes the reports: PES2015_GAP_WRITE=<dir>"]
fn write_the_reports() {
    let dir = std::env::var("PES2015_GAP_WRITE").expect("PES2015_GAP_WRITE");
    for (title, label, names, _) in both() {
        let file = format!("{dir}/{}.txt", label.to_lowercase().replace(' ', ""));
        std::fs::write(file, render(label, &rows(title, names))).unwrap();
    }
}

#[test]
fn the_committed_reports_are_current() {
    for (title, label, names, report) in both() {
        assert_eq!(
            report,
            render(label, &rows(title, names)),
            "regenerate corpus/{}/reference/gap-report.txt",
            label.to_lowercase().replace(' ', "")
        );
    }
}

#[test]
fn every_name_is_in_the_report_once() {
    for (title, _, names_text, _) in both() {
        let rows = rows(title, names_text);
        let distinct: BTreeSet<&str> = rows.iter().map(|r| r.command).collect();
        assert_eq!(distinct.len(), rows.len());
    }
}

#[test]
fn no_pes2015_or_pes2016_command_is_answered_by_nothing() {
    for (title, label, names, _) in both() {
        let unanswered: Vec<&str> = rows(title, names)
            .iter()
            .filter(|r| r.verdict == "UNANSWERED")
            .map(|r| r.command)
            .collect();
        assert!(
            unanswered.is_empty(),
            "{label}: answered by nothing: {unanswered:?}"
        );
    }
}
