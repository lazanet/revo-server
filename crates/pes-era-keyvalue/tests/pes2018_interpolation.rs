//! What PES 2018 is answered for every command in its schema, as the reply
//! fields and the type each is sent in. `PES2018_DUMP=<path> cargo test
//! --test pes2018_interpolation -- --ignored write_reply_shapes` writes the
//! table `docs/pes2018-interpolation.md` is built from.

use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2018_reply;
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_era_keyvalue::schema;
use pes_era_keyvalue::service::ContextHandler;
use pes_era_keyvalue::svrlist::{GateServer, ServerListReply};
use pes_era_keyvalue::Context;
use pes_proto::kv::KvValue;
use pes_proto::{KvMessage, Title};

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

fn tag(v: &KvValue) -> &'static str {
    match v {
        KvValue::Number(_) => "number",
        KvValue::Bool(_) => "bool",
        KvValue::Text(_) => "text",
        KvValue::List(_) => "list",
        KvValue::Record(_) => "record",
        KvValue::Array(_) => "array",
    }
}

#[test]
#[ignore = "writes the table: PES2018_DUMP=<path>"]
fn write_reply_shapes() {
    let title = match std::env::var("PES2018_TITLE").as_deref() {
        Ok("2017") => Title::Pes2017,
        Ok("2019") => Title::Pes2019,
        Ok("2021") => Title::Pes2021,
        _ => Title::Pes2018,
    };
    let p = profile(title, &config());
    let mut out = String::new();
    for command in schema::for_title(Title::Pes2018).unwrap().keys() {
        let m = request(command);
        if p.handler()
            .world_command(pes_world::ConnId(0), &m)
            .is_some()
        {
            out.push_str(&format!("{command}\tROUTED\n"));
            continue;
        }
        let reply = p.handler().answer(&m);
        let Some(reply) = reply else {
            out.push_str(&format!("{command}\tROUTED\n"));
            continue;
        };
        let reply = pes2018_reply::conform_for(Title::Pes2018, &reply);
        let fields: Vec<String> = reply
            .iter()
            .filter(|(k, _)| !["msg", "msgid", "rqid", "result", "svrtype", "client"].contains(k))
            .map(|(k, v)| format!("{k}:{}", tag(v)))
            .collect();
        out.push_str(&format!("{command}\tDIRECT\t{}\n", fields.join(",")));
    }
    std::fs::write(std::env::var("PES2018_DUMP").unwrap(), out).unwrap();
}

// ---------------------------------------------------------------------------
// The World-rendered replies, through a scripted session of three clients.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use pes_era_keyvalue::account::AccountStore;
use pes_era_keyvalue::pes2021::Pes2021Profile;
use pes_proto::kv::KvValue as V;
use pes_runtime::parked::Parked;
use pes_world::command::Effect;
use pes_world::ids::LobbyId;
use pes_world::{Command, ConnId, LobbyConfig, World};

fn steam_for(title: Title, pid: i64) -> u64 {
    let salt = pes_era_keyvalue::account::title_pid(title, "0").unwrap() as u64;
    0x0110_0001_0000_0000 | (pid as u64 ^ salt)
}

struct Client {
    profile: Pes2021Profile,
    parked: Parked,
    next_rqid: i64,
    pid: i64,
}

struct Session {
    title: Title,
    world: World,
    clients: HashMap<ConnId, Client>,
    config: Pes2021Config,
    /// Every reply a client was sent, as the wire carries it.
    wire: Vec<KvMessage>,
    /// The same replies before they are conformed.
    raw: Vec<KvMessage>,
}

impl Session {
    fn new(title: Title) -> Self {
        let world = World::new([LobbyConfig {
            id: LobbyId(1),
            name: "Lobby".into(),
            capacity: 100,
            max_rooms: 40,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title,
        }]);
        Self {
            title,
            world,
            clients: HashMap::new(),
            config: Pes2021Config {
                accounts: AccountStore::default(),
                ..Pes2021Config::default()
            },
            wire: Vec::new(),
            raw: Vec::new(),
        }
    }

    fn join(&mut self, pid: i64, name: &str) -> ConnId {
        let conn = ConnId(pid as u64);
        self.config
            .accounts
            .create_for(&steam_for(self.title, pid).to_string(), name);
        self.clients.insert(
            conn,
            Client {
                profile: profile(self.title, &self.config),
                parked: Parked::new(),
                next_rqid: 1,
                pid,
            },
        );
        self.world.apply(Command::Connected {
            conn,
            title: self.title,
        });
        let mut login = KvMessage::new();
        login.set_text("username", &format!("{:x}", steam_for(self.title, pid)));
        self.send(conn, "CMD_LOGIN", login);
        let mut select = KvMessage::new();
        select.set_num("player_id", 1);
        self.send(conn, "CMD_SET_CURRENTPLAYER", select);
        conn
    }

    fn send(&mut self, conn: ConnId, command: &str, mut request: KvMessage) -> Vec<KvMessage> {
        let client = self.clients.get_mut(&conn).expect("connected");
        let rqid = client.next_rqid;
        client.next_rqid += 1;
        request
            .set_text(envelope::MSG, command)
            .set_num(envelope::RQID, rqid)
            .set_text("svrtype", "MENU");
        client.parked.park(command, rqid);
        let handler = client.profile.handler();
        let mut mine = Vec::new();
        let mut direct = Vec::new();
        let mut outcome = pes_world::Outcome::default();
        if handler.world_command(conn, &request).is_none() {
            if let Some(mut reply) = handler.answer(&request) {
                reply.set_num(envelope::RQID, rqid);
                direct.push(reply);
            }
        }
        if let Some(effect) = handler.world_side_effect(conn, &request) {
            let o = self.world.apply(effect);
            outcome.effects.extend(o.effects);
        }
        if let Some(routed) = handler.world_command(conn, &request) {
            let o = self.world.apply(routed);
            outcome.effects.extend(o.effects);
        }
        let mut sent = Vec::new();
        for effect in &outcome.effects {
            let (targets, message) = match effect {
                Effect::Send { conn, message } => (vec![*conn], message),
                Effect::Broadcast { conns, message } => (conns.clone(), message),
                Effect::Disconnect { .. } => continue,
            };
            for target in targets {
                let Some(recipient) = self.clients.get(&target) else {
                    continue;
                };
                let handler = recipient.profile.handler();
                let correlation = handler.correlation(&recipient.parked, message);
                for mut reply in handler.render_world_for(target, message) {
                    reply.set_num(envelope::RQID, correlation);
                    sent.push((target, reply));
                }
            }
        }
        for (target, reply) in sent {
            self.raw.push(reply.clone());
            let on_wire = pes2018_reply::conform_for(self.title, &reply);
            if target == conn {
                mine.push(on_wire.clone());
            }
            self.wire.push(on_wire);
        }
        for reply in direct {
            self.raw.push(reply.clone());
            let on_wire = pes2018_reply::conform_for(self.title, &reply);
            self.wire.push(on_wire.clone());
            mine.push(on_wire);
        }
        mine
    }
}

/// A request for `command` with each field PES 2018's encoder writes filled
/// in from what the session has learned: ids come back from earlier replies.
fn filled(command: &str, pid: i64, known: &BTreeMap<String, i64>) -> KvMessage {
    let mut m = KvMessage::new();
    let sends = schema::for_title(Title::Pes2018)
        .and_then(|s| s.get(command))
        .map(|c| c.sends.clone())
        .unwrap_or_default();
    for field in sends {
        if ["msgid", "rqid", "svrtype", "client"].contains(&field.as_str()) {
            continue;
        }
        if field == "pid" || field == "target_pid" || field == "user_id" {
            m.set_num(&field, pid);
        } else if let Some(v) = known.get(&field) {
            m.set_num(&field, *v);
        } else if field.ends_with("_id")
            || field.ends_with("_num")
            || field.ends_with("_size")
            || field.ends_with("_level")
            || field.ends_with("_count")
            || field.starts_with("is_")
            || field == "max_players"
            || field == "mode"
        {
            m.set_num(&field, 1);
        } else {
            m.set_text(&field, "x");
        }
    }
    m
}

fn learn(known: &mut BTreeMap<String, i64>, reply: &KvMessage) {
    for (k, v) in reply.iter() {
        if let V::Number(n) = v {
            if k.ends_with("_id") && *n > 0 {
                known.insert(k.to_string(), *n);
            }
        }
        if let V::List(items) = v {
            for i in items {
                learn(known, i);
            }
        }
    }
}

/// The scripted run: every command whose handler routes to the World, asked by
/// the first client, after a room, a second member and a clan exist.
fn run_session(title: Title) -> Session {
    let mut s = Session::new(title);
    let a = s.join(1001, "alice");
    let b = s.join(1002, "bob");
    let c = s.join(1003, "carol");
    let mut known: BTreeMap<String, i64> = BTreeMap::new();
    let order: Vec<&str> = vec![
        "CMD_JOIN_LOBBY",
        "CMD_GET_LOBBYLIST",
        "CMD_GET_LOBBYINFO",
        "CMD_REQWATCHL_ROOMLIST",
        "CMD_CREATEJOIN_ROOM",
        "CMD_REQWATCHL_ROOMPLAYERLIST_NTL",
        "CMD_JOIN_ROOM_NTL",
        "CMD_SEND_TEXTCHAT",
        "CMD_SET_ROOM_OPTION",
        "CMD_GET_ENTRY_GAME",
        "CMD_ENTRY_GAME",
        "CMD_GET_IPANDPORT_NTL",
        "CMD_CREATE_CLAN",
        "CMD_INVITE_CLAN",
        "CMD_ENTRY_CLAN",
        "CMD_FOLLOW_USER",
    ];
    let routed: Vec<String> = schema::for_title(Title::Pes2018)
        .unwrap()
        .keys()
        .filter(|c| {
            let m = request(c);
            profile(title, &s.config)
                .handler()
                .world_command(a, &m)
                .is_some()
        })
        .cloned()
        .collect();
    let mut all: Vec<String> = order.iter().map(|c| c.to_string()).collect();
    for c in routed {
        if !all.contains(&c) {
            all.push(c);
        }
    }
    for command in all {
        for conn in [a, b, c] {
            let pid = s.clients[&conn].pid;
            let req = filled(&command, pid, &known);
            for reply in s.send(conn, &command, req) {
                learn(&mut known, &reply);
            }
        }
    }
    s
}

/// Two clients that only search: the pairing push and what follows.
fn run_matching(title: Title) -> Session {
    let mut s = Session::new(title);
    let a = s.join(2001, "dana");
    let b = s.join(2002, "erin");
    let known = BTreeMap::new();
    for command in [
        "CMD_START_MATCHING",
        "CMD_SEND_IPANDPORT_NTL",
        "CMD_GET_MATCHID",
        "CMD_GET_IPANDPORT_NTL",
        "CMD_CANCEL_MATCHING",
    ] {
        for conn in [a, b] {
            let pid = s.clients[&conn].pid;
            let req = filled(command, pid, &known);
            s.send(conn, command, req);
        }
    }
    s
}

fn names_in(m: &KvMessage, out: &mut BTreeSet<String>) {
    for (k, v) in m.iter() {
        out.insert(k.to_string());
        match v {
            V::Record(r) => names_in(r, out),
            V::List(l) => l.iter().for_each(|r| names_in(r, out)),
            _ => {}
        }
    }
}

#[test]
#[ignore = "writes the table: PES2018_SCENARIO=<path>"]
fn write_scenario_report() {
    let mut s = run_session(Title::Pes2018);
    let m = run_matching(Title::Pes2018);
    s.wire.extend(m.wire);
    s.raw.extend(m.raw);
    let types = schema::parse(DECODER_TYPES);
    let mut before: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for m in &s.raw {
        let Some(command) = m.command() else { continue };
        let Some(c) = types.get(command) else {
            continue;
        };
        if c.reads.iter().all(|(n, _)| ENV.contains(&n.as_str())) {
            continue;
        }
        let mut fields = Vec::new();
        walk(m, &mut fields);
        for (name, got) in fields {
            if ENV.contains(&name.as_str()) || name == "\u{1}answers" {
                continue;
            }
            let wanted: BTreeSet<&str> = c
                .reads
                .iter()
                .filter(|(n, _)| *n == name)
                .filter_map(|(_, t)| t.as_deref())
                .collect();
            let note = if wanted.is_empty() {
                format!("{name} unread")
            } else if wanted.len() == 1 {
                let w = *wanted.iter().next().unwrap();
                if got != "record" && !["record", "mixed"].contains(&w) && got != w {
                    format!("{name} {got}->{w}")
                } else {
                    continue;
                }
            } else {
                continue;
            };
            before.entry(command.to_string()).or_default().insert(note);
        }
    }
    let mut b = String::new();
    for (c, notes) in &before {
        b.push_str(&format!(
            "{c}\t{}\n",
            notes.iter().cloned().collect::<Vec<_>>().join("; ")
        ));
    }
    std::fs::write(
        format!("{}.before", std::env::var("PES2018_SCENARIO").unwrap()),
        b,
    )
    .unwrap();
    let schema18 = schema::for_title(Title::Pes2018).unwrap();
    let everywhere: BTreeSet<String> = schema18
        .values()
        .flat_map(|c| c.reads.iter().map(|(n, _)| n.clone()))
        .collect();
    let mut seen: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for m in &s.wire {
        let Some(command) = m.command() else { continue };
        *count.entry(command.to_string()).or_default() += 1;
        let mut names = BTreeSet::new();
        names_in(m, &mut names);
        let reads: BTreeSet<&str> = schema18
            .get(command)
            .map(|c| c.reads.iter().map(|(n, _)| n.as_str()).collect())
            .unwrap_or_default();
        for n in names {
            if !reads.contains(n.as_str()) && !ENV.contains(&n.as_str()) && n != "\u{1}answers" {
                let tag = if everywhere.contains(&n) {
                    "OTHER"
                } else {
                    "NOWHERE"
                };
                seen.entry(command.to_string())
                    .or_default()
                    .insert(format!("{n}({tag})"));
            }
        }
    }
    let mut out = String::new();
    for (c, n) in &count {
        let extra = seen
            .get(c)
            .map(|s| s.iter().cloned().collect::<Vec<_>>().join(","))
            .unwrap_or_default();
        out.push_str(&format!("{c}\t{n}\t{extra}\n"));
    }
    let path = std::env::var("PES2018_SCENARIO").unwrap();
    std::fs::write(&path, out).unwrap();
    let mut samples = String::new();
    let mut last: BTreeMap<String, String> = BTreeMap::new();
    for m in &s.wire {
        if let Some(c) = m.command() {
            let p = m.to_payload();
            if last.get(c).is_none_or(|old| old.len() < p.len()) {
                last.insert(c.to_string(), p);
            }
        }
    }
    for (c, p) in last {
        samples.push_str(&format!("{c}\t{p}\n"));
    }
    std::fs::write(format!("{path}.samples"), samples).unwrap();
    let all: String = s
        .wire
        .iter()
        .filter(|m| m.command().is_some_and(|c| c.contains("MATCHING")))
        .map(|m| format!("{}\n", m.to_payload()))
        .collect();
    std::fs::write(format!("{path}.matching"), all).unwrap();
}

const ENV: &[&str] = &["msg", "msgid", "rqid", "result", "svrtype", "client"];

// ---------------------------------------------------------------------------
// Guards.

const DECODER_TYPES: &str = include_str!("../../../corpus/pes2018/reference/decoder-types.txt");

/// The type table names exactly the fields the schema does, command by
/// command, so a regenerated schema without a regenerated table is caught.
#[test]
fn the_decoder_types_cover_the_schema_exactly() {
    let types = schema::parse(DECODER_TYPES);
    let schema18 = schema::for_title(Title::Pes2018).unwrap();
    assert_eq!(types.len(), schema18.len());
    for (command, c) in schema18 {
        let names = |s: &schema::CommandSchema| -> Vec<String> {
            s.reads.iter().map(|(n, _)| n.clone()).collect()
        };
        assert_eq!(
            names(&types[command]),
            names(c),
            "{command}: decoder-types.txt is out of step with command-schema.txt"
        );
        assert!(
            types[command].reads.iter().all(|(_, t)| t.is_some()),
            "{command}: a field without a type"
        );
    }
}

fn kind(v: &KvValue) -> &'static str {
    match v {
        KvValue::Number(_) | KvValue::Bool(_) => "number",
        KvValue::Text(_) => "text",
        KvValue::Array(_) => "int-array",
        KvValue::List(_) | KvValue::Record(_) => "record",
    }
}

fn walk(m: &KvMessage, out: &mut Vec<(String, &'static str)>) {
    for (k, v) in m.iter() {
        out.push((k.to_string(), kind(v)));
        match v {
            KvValue::Record(r) => walk(r, out),
            KvValue::List(l) => l.iter().for_each(|r| walk(r, out)),
            _ => {}
        }
    }
}

/// Every reply of the scripted sessions, as the wire carries it, holds only
/// fields its command's decoder reads, and holds each scalar in the type the
/// decoder reads it as. A name two branches of one command read as different
/// types is skipped: the table cannot say which branch a value belongs to.
#[test]
fn every_reply_on_the_wire_matches_its_decoder() {
    let types = schema::parse(DECODER_TYPES);
    let mut wire = run_session(Title::Pes2018).wire;
    wire.extend(run_matching(Title::Pes2018).wire);
    assert!(
        wire.len() > 100,
        "the sessions produced {} replies",
        wire.len()
    );
    let mut problems = Vec::new();
    for m in &wire {
        let Some(command) = m.command() else { continue };
        let Some(c) = types.get(command) else {
            continue;
        };
        let non_envelope = c.reads.iter().any(|(n, _)| !ENV.contains(&n.as_str()));
        let mut fields = Vec::new();
        walk(m, &mut fields);
        for (name, got) in fields {
            if ENV.contains(&name.as_str()) || name == "\u{1}answers" {
                continue;
            }
            let wanted: Vec<&str> = c
                .reads
                .iter()
                .filter(|(n, _)| *n == name)
                .filter_map(|(_, t)| t.as_deref())
                .collect();
            if wanted.is_empty() {
                if non_envelope {
                    problems.push(format!("{command}: {name} is not read"));
                }
                continue;
            }
            let distinct: BTreeSet<&&str> = wanted.iter().collect();
            if distinct.len() == 1
                && !["record", "mixed"].contains(&wanted[0])
                && got != "record"
                && got != wanted[0]
            {
                problems.push(format!("{command}: {name} is {got}, read as {}", wanted[0]));
            }
        }
    }
    problems.sort();
    problems.dedup();
    assert!(problems.is_empty(), "{problems:#?}");
}

fn wire_of(title: Title, command: &str) -> Vec<KvMessage> {
    let mut s = run_session(title);
    s.wire.extend(run_matching(title).wire);
    s.wire
        .into_iter()
        .filter(|m| m.command() == Some(command))
        .collect()
}

/// PES 2018's room-member decoder reads `name`, `xuid_one` and a
/// `psn_user_id` record on the member itself (READ, its schema and the
/// decoder at 0x1419bed50); the `pname` record and `is_deleted` are PES
/// 2019's and PES 2021's.
#[test]
fn a_room_member_is_named_the_way_pes_2018_reads_it() {
    let lists = wire_of(Title::Pes2018, "CMD_REQWATCHL_ROOMPLAYERLIST_NTL");
    let members: Vec<&KvMessage> = lists
        .iter()
        .filter_map(|m| m.list("list_data"))
        .flatten()
        .filter(|e| e.get("host_addr").is_some())
        .collect();
    assert!(!members.is_empty(), "the session lists room members");
    for member in members {
        assert!(member.text("name").is_some());
        assert!(member.get("pname").is_none());
        let mut names = BTreeSet::new();
        names_in(member, &mut names);
        assert!(!names.contains("is_deleted"), "{names:?}");
    }
}

/// PES 2018 reads a room's owner as a record of `name` and platform ids,
/// without PES 2021's `is_deleted` (READ, 0x1419ac730).
#[test]
fn a_room_owner_has_no_is_deleted() {
    let mut names = BTreeSet::new();
    for m in wire_of(Title::Pes2018, "CMD_REQWATCHL_ROOMLIST") {
        names_in(&m, &mut names);
    }
    assert!(names.contains("owner_pname"), "{names:?}");
    assert!(!names.contains("is_deleted"));
    assert!(!names.contains("exSubstitution"));
}

/// The paired players are named as text, as PES 2018's decoder at 0x141a6e990
/// reads `pname`.
#[test]
fn a_paired_player_is_named_as_text() {
    let pushes = wire_of(Title::Pes2018, "CMD_WATCH_MATCHING");
    let members: Vec<&KvMessage> = pushes
        .iter()
        .filter_map(|m| m.list("member"))
        .flatten()
        .collect();
    assert_eq!(members.len(), 4, "two searchers, each told both");
    for member in members {
        assert!(member.text("pname").is_some_and(|n| !n.is_empty()));
    }
}

/// `CMD_SET_CURRENTPLAYER`, `CMD_GET_SERVER_ENV`: the fields the handlers
/// carry for PES 2017 and PES 2021 that PES 2018's decoders do not read are
/// not sent.
#[test]
fn fields_the_decoders_do_not_read_are_not_sent() {
    let p = profile(Title::Pes2018, &config());
    for (command, unread) in [
        (
            "CMD_SET_CURRENTPLAYER",
            &["current_player_id", "player_id", "playerid"][..],
        ),
        (
            "CMD_GET_SERVER_ENV",
            &[
                "lobby_ping_good",
                "lobby_ping_normal",
                "quick_ping_good",
                "quick_ping_normal",
                "konamiid_api_retry_sec",
            ][..],
        ),
    ] {
        let reply = p.handler().answer(&request(command)).expect("answered");
        let sent: Vec<&str> = reply.iter().map(|(k, _)| k).collect();
        assert!(
            unread.iter().any(|f| sent.contains(f)),
            "{command}: the handler no longer sends what this test guards"
        );
        let wire = pes2018_reply::conform_for(Title::Pes2018, &reply);
        for field in unread {
            assert!(wire.get(field).is_none(), "{command} still sends {field}");
        }
    }
}

/// PES 2019 keeps the audited conversions and no pruning: its own decoders
/// have not been read.
#[test]
fn pes_2019_replies_are_not_pruned() {
    let mut reply = KvMessage::new();
    reply
        .set_text("msg", "CMD_SET_CURRENTPLAYER")
        .set_text("result", "NOERR")
        .set_num("current_player_id", 1);
    let wire = pes2018_reply::conform_for(Title::Pes2019, &reply);
    assert_eq!(wire.num("current_player_id"), Some(1));
}

/// A number in a field PES 2018 reads as text, which no audited decoder
/// lists, is converted by the derived table.
#[test]
fn the_derived_table_converts_a_scalar_the_audit_did_not_list() {
    let mut reply = KvMessage::new();
    reply
        .set_text("msg", "CMD_GET_LOBBYINFO")
        .set_text("result", "NOERR")
        .set_num("has_info", 0)
        .set_text("title", "t");
    let wire = pes2018_reply::conform_for(Title::Pes2018, &reply);
    assert_eq!(wire.text("has_info"), Some("0"));
}
