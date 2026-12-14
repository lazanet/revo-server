//! Our replies measured against a recorded session's.
//!
//! `corpus/seam/captured-kv-session.json` records a PES 2013 session: request payload in, reply
//! payload out, for every command the server's own sequence checks would let
//! through. This test replays each request through our profiles and compares
//! field names.
//!
//! # What this is evidence of, and what it is not
//!
//! A field in the recorded session is not proof the client requires it. What
//! makes it worth measuring against is that real PES 2013 clients worked with
//! it, which no amount of reading a decompile establishes. A field we send that it does not
//! is a question; a field it sends that we do not is a gap.
//!
//! # Why field names and not bytes
//!
//! Values are per-session: player ids, timestamps, generated names. The names
//! and the shape of each value - scalar, list of records, nested record - are
//! what a client's parser reads, and they are what this holds us to.

use std::collections::BTreeSet;

use pes_era_keyvalue::account::AccountProfile;
use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::lists;
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::svrlist::{GateServer, ServerListReply};
use pes_era_keyvalue::ContextHandler as _;
use pes_era_keyvalue::{Context, GateProfile};
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::{PacketBuf, Parsed, TitleProfile};

#[path = "support/mod.rs"]
mod support;

struct Record {
    service: String,
    command: String,
    request: String,
    reply: String,
    accepted: bool,
}

fn records() -> Option<Vec<Record>> {
    let session = support::capture("seam/captured-kv-session.json")?;
    let parsed: serde_json::Value = serde_json::from_str(&session).expect("valid corpus");
    Some(
        parsed
            .as_array()
            .expect("an array")
            .iter()
            .map(|r| Record {
                service: r["service"].as_str().unwrap_or_default().to_string(),
                command: r["command"].as_str().unwrap_or_default().to_string(),
                request: r["request_payload"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                reply: r["reply_payload"].as_str().unwrap_or_default().to_string(),
                accepted: r["accepted"].as_bool().unwrap_or(false),
            })
            .collect(),
    )
}

fn context_of(service: &str) -> Option<Context> {
    match service {
        "GATE" => Some(Context::Gate),
        "ACCOUNT" => Some(Context::Account),
        "MENU" => Some(Context::Menu),
        "LOBBY" => Some(Context::Lobby),
        "FDLOBBY" => Some(Context::FdLobby),
        "VDPCHAT" => Some(Context::Chat),
        _ => None,
    }
}

/// What our stack does with one request: answered with these field names,
/// routed to the World, or not recognised at all.
enum Ours {
    /// The union of every frame the command produced. A union because one
    /// command draws several frames in this era - the handshake acknowledges
    /// under its own name and then answers under another - and the captured
    /// server records each frame as its own row.
    Answered(BTreeSet<String>),
    Routed,
    Unhandled,
}

fn ask(service: &str, request: &str) -> Ours {
    let cipher = LoginCipher::pes2013().expect("cipher");
    let message = KvMessage::parse_payload(request);
    let body = envelope::encode_body(&cipher, &message).expect("encodable");
    let packet = Packet::new(ENVELOPE_ID, 1, body);

    let mut out = PacketBuf::new();
    let answered = match service {
        // Configured with the same six services the recorded session was
        // running, so the server list is a real comparison and not a
        // refusal compared against a list.
        "GATE" => GateProfile::new(Title::Pes2013)
            .serving(recorded_session_list())
            .handle_directly(&packet, &mut out),
        "ACCOUNT" => AccountProfile::new(Title::Pes2013).handle_directly(&packet, &mut out),
        _ => LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default())
            .handle_directly(&packet, &mut out),
    };
    if !answered {
        let profile = LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default());
        return match profile.parse(pes_world::ConnId(1), &packet) {
            Parsed::Command(_) => Ours::Routed,
            _ => Ours::Unhandled,
        };
    }
    let mut names = BTreeSet::new();
    for (_, frame) in out.iter() {
        let decoded = envelope::decode_body(&cipher, frame).expect("our own reply decodes");
        names.extend(decoded.iter().map(|(k, _)| k.to_string()));
    }
    if names.is_empty() {
        return Ours::Unhandled;
    }
    Ours::Answered(names)
}

/// The six services the recorded session was serving, in its order.
fn recorded_session_list() -> ServerListReply {
    let mut list = ServerListReply::default();
    for (context, name, port) in [
        (Context::Gate, "Gate", 28017),
        (Context::FdLobby, "FdLobby", 28011),
        (Context::Lobby, "Lobby", 28012),
        (Context::Menu, "Menu", 28013),
        (Context::Account, "Account", 28014),
        (Context::Chat, "VdpChat", 28015),
    ] {
        list.entries
            .push(GateServer::new(context, name, "192.0.2.2", port));
    }
    list
}

fn field_names(payload: &str) -> BTreeSet<String> {
    KvMessage::parse_payload(payload)
        .iter()
        .map(|(k, _)| k.to_string())
        .collect()
}

/// The gap, printed as a report. Run with `--nocapture` to read it.
///
/// Compared per (service, command) against the union of every frame the
/// recorded session carried for it, because both sides answer some commands with
/// more than one frame and pairing them up individually would compare a
/// challenge against an acknowledgement.
///
/// # Two rows that will not close
///
/// A command answered by the World is reported as routed rather than compared:
/// its reply is rendered from domain state, which needs a live session the
/// harness does not stand up. Ten rows are that, four of them `MSG_REQAUTH`,
/// which moved there when this era's login started reaching the World.
/// `the_login_this_era_routes_still_answers_what_the_recorded_session_did`
/// compares that one against the same corpus by rendering it directly.
///
/// One row over-reports. The capture recorded a connection's frames against
/// whatever request was outstanding on it, so pushes caused by a *second*
/// connection joining the block are filed under the first connection's
/// `MSG_REQBLOCKPLAYERLIST`. Those fields belong to `CMD_WATCH_ROOMSTATE` and
/// `CMD_WATCH_ENTRY_GAME`, both of which this server sends. The obvious rule for
/// excluding them - a differing `msg` with `rqid` zero - would also drop the
/// pushes a request really does cause, such as `CMD_SET_GAMEENV`'s, so the row is
/// left standing and named here instead of filtered away by a rule that hides
/// real gaps.
///
/// # What this does not check
///
/// Field order. `KvMessage` holds its fields in a sorted map, so our payloads
/// come out in key order and the recorded session's do not. Nothing establishes
/// that the client cares - a key-value parser normally does not - and it is
/// recorded here as an assumption rather than left implicit.
/// Reply fields the PES 2013 client reads that belong to one command alone.
///
/// The recorded session shows what was sent; the client's own binary shows what
/// it *reads*. Where the two differ by this server
/// sending a name the client reads and the recorded session never sent, that is
/// not a divergence to fix but the point of having read the client at all.
///
/// Only the commands whose reply block in `command-schema.txt` is theirs alone
/// count here. Forty-six of the seventy-two blocks in that file are shared
/// between commands - one parser serving many messages - so those blocks are a
/// superset and would excuse any field at all.
fn read_from_the_client_for(command: &str) -> BTreeSet<String> {
    let schema = include_str!("../../../corpus/pes2013/reference/command-schema.txt");
    let (mut current, mut in_reply) = ("", false);
    let mut out = BTreeSet::new();
    for line in schema.lines() {
        if !line.starts_with(' ') && !line.is_empty() {
            current = line.trim();
            in_reply = false;
        } else if line.trim() == "reply:" {
            in_reply = current == command;
        } else if line.trim().starts_with("request") || line.trim().starts_with("reply (") {
            in_reply = false;
        } else if in_reply {
            if let Some(name) = line.split_whitespace().next() {
                out.insert(name.to_string());
            }
        }
    }
    out
}

#[test]
fn our_replies_are_measured_against_the_recorded_session() {
    let Some(all_records) = records() else { return };

    // Grouped first, so a command probed several times is one comparison.
    let mut wanted: std::collections::BTreeMap<(String, String), BTreeSet<String>> =
        Default::default();
    let mut requests: std::collections::BTreeMap<(String, String), String> = Default::default();
    for record in all_records {
        if !record.accepted || record.reply.is_empty() || record.command.starts_with('<') {
            continue;
        }
        if context_of(&record.service).is_none() || record.request.is_empty() {
            continue;
        }
        let key = (record.service.clone(), record.command.clone());
        wanted
            .entry(key.clone())
            .or_default()
            .extend(field_names(&record.reply));
        requests.entry(key).or_insert(record.request);
    }

    let mut compared = 0;
    let mut identical = 0;
    let mut divergent = Vec::new();
    let mut missing_total = 0;
    let mut lines = Vec::new();

    for ((service, command), theirs) in &wanted {
        if READ_FROM_THE_CLIENT.contains(&command.as_str()) {
            divergent.push((service.clone(), command.clone()));
            continue;
        }
        let request = &requests[&(service.clone(), command.clone())];
        match ask(service, request) {
            Ours::Answered(ours) => {
                compared += 1;
                let missing: Vec<&String> = theirs.difference(&ours).collect();
                // A field this server sends that the recorded session did not,
                // and that the client's own table says it reads for this
                // command, is an improvement on the recorded session rather
                // than a difference from it. See `read_from_the_client_for`.
                let read = read_from_the_client_for(command);
                let over: Vec<&String> = ours
                    .difference(theirs)
                    .filter(|f| read.contains(*f))
                    .collect();
                let extra: Vec<&String> = ours
                    .difference(theirs)
                    .filter(|f| !read.contains(*f))
                    .collect();
                if !over.is_empty() {
                    println!("{service:>8} {command:<32} beyond the recorded session {over:?}");
                }
                if missing.is_empty() && extra.is_empty() {
                    identical += 1;
                } else {
                    missing_total += missing.len();
                    lines.push(format!(
                        "{service:>8} {command:<32} missing {missing:?} extra {extra:?}"
                    ));
                }
            }
            Ours::Routed => lines.push(format!("{service:>8} {command:<32} routed to the World")),
            Ours::Unhandled => lines.push(format!("{service:>8} {command:<32} NOT RECOGNISED")),
        }
    }

    for line in &lines {
        println!("{line}");
    }
    println!("compared {compared}, identical {identical}, missing fields {missing_total}");
    println!("not compared, the client having overruled the recorded session: {divergent:?}");
    assert!(compared > 0, "the corpus produced nothing to compare");
    assert!(
        !divergent.is_empty(),
        "the excluded commands are not in the corpus any more"
    );
    // A floor, not a target. It moves up as commands are mapped; it must never
    // move down, which is what makes this a regression test rather than a report.
    // It has dropped twice, 33 to 31 to 29, each time because a command moved
    // onto the excluded list: agreeing with the recorded session on those is now
    // a failure, not a pass, so counting them either way would measure the wrong
    // thing. A drop for any other reason is a regression.
    //
    // This scores the stateless account service. A World-backed deployment
    // routes four of these to the World instead, which is a different chain
    // and not what the recorded session is evidence about. See
    // `AccountProfile::with_profiles`.
    assert!(
        identical >= 29,
        "only {identical} commands matched the recorded session exactly"
    );
}

/// The commands where the recorded session is not evidence, because the client
/// itself has been read and says otherwise.
///
/// Not on the shape of their lists. The recorded session carries `ilist=[{...}]`
/// and `entrygame=[{...}]`, and that shape is the only one the client's record
/// builder (`FUN_00ce4610`) parses: every key must be followed by `=`, so a
/// `name[i].field=` key fails the parse of the whole reply. This project once
/// read `ilist[` and `entrygame[` in the client's string pool as proof of
/// indexed keys and "corrected" the recorded session's shape; those are the
/// paths the client's getters build to index into a list, and the correction
/// cost a real client its `CMD_GET_PLAYERINFO` reply.
///
/// They stay excluded for their field and list names, which were read from the
/// client and differ from the recorded session's: the client has no
/// `block_player_list`, `block_player_num` or `list` anywhere in its image, and
/// no `present`. `the_lists_the_client_was_read_for` guards them instead.
///
/// Each check below replays the recorded session's own request and asserts a
/// nested literal under the client's name, and no indexed key.
#[test]
fn the_lists_the_client_was_read_for() {
    let mut reply = KvMessage::new();
    pes_era_keyvalue::gateinfo::GateInfo::default()
        .with_information(vec![pes_era_keyvalue::gateinfo::InformationItem::new(
            1, 1788302759, "Test", "Hello",
        )])
        .write_information(&mut reply);
    let payload = reply.to_payload();
    assert!(payload.contains("ilist=[{"), "{payload}");
    assert!(payload.contains("mes_subject=\"Test\""), "{payload}");
    assert!(
        !payload.contains("ilist["),
        "never an indexed key: {payload}"
    );
    assert!(
        !payload.contains("present"),
        "a field the client has no name for: {payload}"
    );

    for frames in [lists::BLOCK_PLAYER_LIST, lists::ROOM_MEMBER_LIST] {
        let mut entry = KvMessage::new();
        entry.set_num("pid", 7);
        let mut request = KvMessage::new();
        request.set_text(envelope::MSG, frames.request);
        let data = frames.frames(&request, vec![entry]).remove(1).to_payload();
        assert!(
            data.contains(&format!("{}=[{{pid=7}}]", frames.entries)),
            "{data}"
        );
        assert!(!data.contains(&format!("{}[", frames.entries)), "{data}");
    }

    // `CMD_ENTRY_GAME` itself is not asked here: PES 2013 routes it to the
    // World, and the roster reaches the client as the `CMD_WATCH_ENTRY_GAME`
    // push its handler reads (see `pes2013_lists::entry_game`).
    let Some(all_records) = records() else { return };
    {
        let (service, command, list) = ("LOBBY", "CMD_WATCH_ENTRY_GAME", "entrygame");
        let request = all_records
            .iter()
            .find(|r| r.service == service && r.command == command && r.accepted)
            .map(|r| r.request.clone())
            .unwrap_or_else(|| panic!("{command} is not in the corpus"));
        let Ours::Answered(fields) = ask(service, &request) else {
            panic!("{command} was not answered");
        };
        assert!(
            fields.contains(list),
            "{command} must send a nested {list}: {fields:?}"
        );
        assert!(
            !fields.iter().any(|f| f.starts_with(&format!("{list}["))),
            "{command} must not send indexed keys: {fields:?}",
        );
    }
}

const READ_FROM_THE_CLIENT: [&str; 5] = [
    "CMD_GET_INFORMATIONLIST",
    "CMD_ENTRY_GAME",
    "CMD_WATCH_ENTRY_GAME",
    "MSG_REQBLOCKPLAYERLIST",
    "MSG_REQRMEMBERLIST",
];

/// `MSG_REQAUTH` is routed to the World, so the report above cannot compare it.
/// It is still answered, and with the recorded session's own two frames.
#[test]
fn the_login_this_era_routes_still_answers_what_the_recorded_session_did() {
    let Some(all_records) = records() else { return };

    let mut theirs: BTreeSet<String> = BTreeSet::new();
    for record in all_records {
        // Accepted ones only: a refusal also carries `reason`, which a
        // successful login has no field for.
        if record.command == "MSG_REQAUTH" && record.accepted {
            theirs.extend(field_names(&record.reply));
        }
    }
    assert!(!theirs.is_empty(), "the corpus records this command");

    // The catalog handler directly, because it is the half of the lobby chain
    // that owns this command and a whole profile offers no way in.
    let catalog = pes_era_keyvalue::CatalogHandler::for_context(Context::Lobby).with_world();
    let frames = catalog.render_world(&pes_world::command::Message::LoggedIn {
        display_name: pes_world::model::Name::new("tester"),
        profiles: Vec::new(),
    });
    let mut ours: BTreeSet<String> = BTreeSet::new();
    for frame in &frames {
        ours.extend(frame.iter().map(|(k, _)| k.to_string()));
    }
    // `rqid` is stamped by the service on the way out, not by the renderer, so
    // it is not among the names here.
    ours.insert("rqid".to_string());
    assert_eq!(frames.len(), 2, "an acknowledgement and MSG_AUTHRESULT");
    assert_eq!(
        theirs.difference(&ours).collect::<Vec<_>>(),
        Vec::<&String>::new(),
        "ours {ours:?} theirs {theirs:?}",
    );
}
