//! PES 2017's competition replies, held against the field names and types its
//! own decoders read.
//!
//! READ: `corpus/pes2017/reference/command-schema.txt` lists, per command, the
//! keys the client's decoder compares and, where the extractor recovered it,
//! the type it reads one as (`text`, `nested`). A key the decoder has no name
//! for is dead weight, and a `text` key sent as a number or a `nested` key sent
//! as a scalar faults inside the client (OBSERVED for `CMD_GET_COMPLG_MYRESULTS`
//! after a cup match). These tests send each competition command a PES 2017
//! client issues through the service and fail on either, so a gap shows here
//! and not after a four-minute client run.

use std::collections::{BTreeMap, BTreeSet};

use pes_era_keyvalue::pes2013_compe::{self, Offer};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config, Pes2021Profile};
use pes_era_keyvalue::schema;
use pes_proto::{KvMessage, KvValue, Title};

const ALICE: u64 = 76561198101724527;

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("msg", command)
        .set_num("rqid", 4)
        .set_text("svrtype", "MENU");
    m
}

fn entered() -> Pes2021Profile {
    pes2013_compe::configure(vec![Offer {
        compe: 12,
        name: "Test Cup",
        capacity: 2,
        window: Some((0, i64::MAX / 2)),
    }]);
    let p = profile(Title::Pes2017, &Pes2021Config::default());
    let mut login = request("CMD_LOGIN");
    login.set_text("username", &format!("{ALICE:x}"));
    assert_eq!(p.answer(&login).text("result"), Some("NOERR"));
    let mut join = request("CMD_JOIN_COMPLG");
    join.set_num("compe_id", 12).set_text("is_entry", "YES");
    assert_eq!(p.answer(&join).text("result"), Some("NOERR"));
    p
}

/// Every key in `message`, nested records and list entries included, with the
/// value that sits under it.
fn keys<'a>(message: &'a KvMessage, out: &mut Vec<(&'a str, &'a KvValue)>) {
    for (name, value) in message.iter() {
        out.push((name, value));
        match value {
            KvValue::Record(inner) => keys(inner, out),
            KvValue::List(entries) => entries.iter().for_each(|e| keys(e, out)),
            _ => {}
        }
    }
}

/// Reply keys that belong to the envelope and are read by every decoder.
const ENVELOPE: &[&str] = &["msg", "msgid", "rqid"];

fn audit(command: &str, extra: impl FnOnce(&mut KvMessage)) -> Vec<String> {
    let schema = schema::for_title(Title::Pes2017).expect("PES 2017's schema");
    let known: BTreeMap<&str, Option<&str>> = schema[command]
        .reads
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_deref()))
        .collect();
    let p = entered();
    let mut r = request(command);
    r.set_num("compe_id", 12).set_num("pid", 1);
    extra(&mut r);
    let reply = p.answer(&r);
    assert_eq!(reply.text("result"), Some("NOERR"), "{command}");
    let mut found = Vec::new();
    keys(&reply, &mut found);
    let mut problems = BTreeSet::new();
    for (name, value) in found {
        if ENVELOPE.contains(&name) {
            continue;
        }
        match known.get(name) {
            None => {
                problems.insert(format!(
                    "{command}: sends {name}, which the client has no name for"
                ));
            }
            Some(Some("text")) if !matches!(value, KvValue::Text(_)) => {
                problems.insert(format!("{command}: {name} is read as text"));
            }
            Some(Some("nested")) if !matches!(value, KvValue::Record(_) | KvValue::List(_)) => {
                problems.insert(format!("{command}: {name} is read as a nested document"));
            }
            _ => {}
        }
    }
    problems.into_iter().collect()
}

#[test]
fn every_competition_reply_uses_only_names_and_types_the_client_reads() {
    let mut problems = Vec::new();
    problems.extend(audit("CMD_GET_COMPLG_LIST", |r| {
        r.set_text("compe_list_kind", "ALL")
            .set_text("compe_kind", "ALL")
            .set_text("compe_mode", "ALL");
    }));
    for command in [
        "CMD_GET_COMPLG_INFO",
        "CMD_GET_COMPLG_MYENTRY_COMPEID",
        "CMD_GET_COMPLG_TEAMRANKING",
        "CMD_GET_COMPLG_PRE_RESULTS",
        "CMD_GET_COMPLG_MYRESULTS",
        "CMD_GET_COMPLG_TOURNAMENT",
        "CMD_GET_COMPLG_PLAYOFF_MATCH_NTL",
        "CMD_GET_COMPLG_PLAYOFF_RESULTS",
        "CMD_GET_COMPLG_TEAM_DATA",
        "CMD_REQWATCH_COMPLG_PLAYERNUM",
    ] {
        problems.extend(audit(command, |_| {}));
    }
    assert!(problems.is_empty(), "{problems:#?}");
}
