//! PES 2010 to PES 2012 community and competition-league commands, through the
//! whole lobby chain and a real World.
//!
//! Each request is built from the title's own message table
//! (`corpus/pes201x/reference/message-table.txt`, READ), so it carries exactly
//! the keys that client sends. The reply is PES 2013's shape and is checked
//! against `corpus/pes2013/reference/command-schema.txt` wherever that file
//! lists the command's reply fields; the earlier titles' reply parsers are not
//! read, so this shows what is sent, not that those clients accept it.

use std::collections::BTreeMap;

use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::parked::Parked;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::Effect;
use pes_world::ids::{ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, ConnId, World};

const TITLES: [Title; 3] = [Title::Pes2010, Title::Pes2011, Title::Pes2012];

fn message_table(title: Title) -> &'static str {
    match title {
        Title::Pes2010 => include_str!("../../../corpus/pes2010/reference/message-table.txt"),
        Title::Pes2011 => include_str!("../../../corpus/pes2011/reference/message-table.txt"),
        _ => include_str!("../../../corpus/pes2012/reference/message-table.txt"),
    }
}

/// The keys and shapes a title's client sends with `command`.
fn sent_keys(title: Title, command: &str) -> BTreeMap<String, String> {
    let mut keys = BTreeMap::new();
    for line in message_table(title).lines() {
        let mut parts = line.split_whitespace();
        if parts.next() != Some("send") || parts.next() != Some(command) {
            continue;
        }
        parts.next();
        for kv in parts {
            let (k, shape) = kv.split_once(':').unwrap();
            if k != "client" && k != "svrtype" {
                keys.insert(k.to_string(), shape.to_string());
            }
        }
    }
    keys
}

/// The reply fields PES 2013's schema lists for `command`, if it lists any.
fn reply_keys_2013(command: &str) -> Vec<String> {
    let text = include_str!("../../../corpus/pes2013/reference/command-schema.txt");
    let (mut cur, mut in_reply) = ("", false);
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with("CMD_") {
            cur = line.trim();
            in_reply = false;
        } else if line.trim().starts_with("reply") {
            in_reply = true;
        } else if line.trim() == "request:" {
            in_reply = false;
        } else if in_reply && cur == command && line.starts_with("        ") {
            if let Some(k) = line.split_whitespace().next() {
                out.push(k.to_string());
            }
        }
    }
    out
}

struct Server {
    title: Title,
    service: LobbyProfile,
    world: World,
    rqid: i64,
    parked: Parked,
    conn: ConnId,
}

impl Server {
    fn new(title: Title) -> Self {
        let mut world = World::new([]);
        let conn = ConnId(1);
        world.apply(Command::Connected { conn, title });
        world.apply(Command::Authenticated {
            conn,
            account: Account {
                id: UserId(1),
                display_name: Name::new("user1"),
                external_id: None,
                relay: RelayPolicy::Direct,
            },
            profiles: vec![Profile::new(ProfileId(1), UserId(1), Name::new("p1"))],
        });
        world.apply(Command::SelectProfile {
            conn,
            profile: ProfileId(1),
        });
        Self {
            title,
            service: LobbyProfile::menu_and_rooms(title, MenuHandler::default()),
            world,
            rqid: 0,
            parked: Parked::new(),
            conn,
        }
    }

    /// Send `command` with the keys this title's client sends, filled with
    /// `fill`, and return the one reply that answers it.
    fn send(&mut self, command: &str, fill: &[(&str, &str)]) -> KvMessage {
        let cipher = LoginCipher::pes2013().unwrap();
        self.rqid += 1;
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, self.rqid);
        m.set_text(envelope::MSG, command);
        m.set_text(envelope::SVRTYPE, Context::Lobby.svrtype());
        for (k, shape) in sent_keys(self.title, command) {
            let given = fill.iter().find(|(f, _)| *f == k).map(|(_, v)| *v);
            match (shape.as_str(), given) {
                ("number", v) => {
                    m.set_num(&k, v.map_or(1, |v| v.parse().unwrap()));
                }
                ("text", v) => {
                    m.set_text(&k, v.unwrap_or("x"));
                }
                _ => {}
            }
        }
        let packet = Packet::new(
            ENVELOPE_ID,
            self.rqid as u32,
            envelope::encode_body(&cipher, &m).unwrap(),
        );
        self.parked.park(command, self.rqid);
        let mut direct = PacketBuf::new();
        let mut frames = Vec::new();
        if self.service.handle_directly(&packet, &mut direct) {
            frames.extend(decode(&direct));
        } else {
            let routed = match self.service.parse(self.conn, &packet) {
                Parsed::Command(c) => c,
                other => panic!("{:?} {command} was not routed: {other:?}", self.title),
            };
            let mut outcome = self.world.apply(routed);
            if let Some(extra) = self.service.side_effect(self.conn, &packet) {
                let more = self.world.apply(extra);
                outcome.effects.extend(more.effects);
            }
            for effect in &outcome.effects {
                let Effect::Send { conn, message } = effect else {
                    continue;
                };
                if *conn != self.conn {
                    continue;
                }
                let correlation = self.service.correlation(&self.parked, message);
                let mut out = PacketBuf::new();
                self.service
                    .render_for(*conn, correlation, message, &mut out);
                frames.extend(decode(&out));
            }
        }
        let mut answers: Vec<_> = frames
            .into_iter()
            .filter(|r| r.command() == Some(command))
            .collect();
        assert_eq!(answers.len(), 1, "{:?} {command}: {answers:?}", self.title);
        let reply = answers.remove(0);
        assert_eq!(reply.num(envelope::RQID), Some(self.rqid));
        reply
    }
}

fn decode(out: &PacketBuf) -> Vec<KvMessage> {
    let cipher = LoginCipher::pes2013().unwrap();
    let mut messages = Vec::new();
    let mut pieces: Vec<u8> = Vec::new();
    for (id, body) in out.iter() {
        match envelope::Chunk::of(id) {
            None => messages.push(envelope::decode_body(&cipher, body).expect("decodes")),
            Some(kind) => {
                let plain = envelope::decrypt_body(&cipher, body).expect("decrypts");
                let (slice, _) = envelope::chunk_slice(kind, &plain).expect("parses");
                pieces.extend_from_slice(slice);
                if kind == envelope::Chunk::Last {
                    let text = String::from_utf8_lossy(&pieces)
                        .trim_end_matches('\0')
                        .to_string();
                    messages.push(KvMessage::parse_payload(&text));
                    pieces.clear();
                }
            }
        }
    }
    messages
}

/// Every top-level scalar key of a reply is the transport's or one PES 2013's
/// schema lists for the command, when it lists any. The schema file leaves out
/// list fields (it reads them as one key per element), so those are not checked.
fn assert_fields_known(command: &str, reply: &KvMessage) {
    let known = reply_keys_2013(command);
    if known.is_empty() {
        return;
    }
    for (key, _) in reply.iter() {
        if reply.list(key).is_some() {
            continue;
        }
        let key = key.split(['[', '.']).next().unwrap_or(key).to_string();
        assert!(
            matches!(key.as_str(), "msg" | "rqid" | "result" | "svrtype") || known.contains(&key),
            "{command} sends {key}, which the schema does not list"
        );
    }
}

#[test]
fn the_joined_list_is_empty_for_a_player_in_no_community() {
    for title in TITLES {
        let mut s = Server::new(title);
        let reply = s.send("CMD_GET_JOINEDCOMMULIST", &[]);
        assert_eq!(reply.text("result"), Some("NOERR"), "{title:?}");
        assert_eq!(reply.num("commu_num"), Some(0), "{title:?}");
        assert_fields_known("CMD_GET_JOINEDCOMMULIST", &reply);
    }
}

#[test]
fn a_competition_is_listed_joined_and_left() {
    for title in TITLES {
        let mut s = Server::new(title);
        let kinds = s.send("CMD_GET_COMPLG_KIND_LIST", &[]);
        assert_eq!(kinds.text("result"), Some("NOERR"), "{title:?}");
        assert_eq!(kinds.num("compe_kind_num"), Some(1), "{title:?}");
        assert_fields_known("CMD_GET_COMPLG_KIND_LIST", &kinds);

        let list = s.send(
            "CMD_GET_COMPLG_LIST",
            &[("compe_list_kind", "NOW_PLAY"), ("compe_mode", "NORMAL")],
        );
        assert_eq!(list.text("result"), Some("NOERR"), "{title:?}");
        assert!(
            list.num("compe_num").unwrap_or(0) >= 1,
            "{title:?}: {list:?}"
        );
        assert_fields_known("CMD_GET_COMPLG_LIST", &list);

        let joined = s.send("CMD_JOIN_COMPLG", &[("compe_id", "1")]);
        assert_eq!(
            joined.text("result"),
            Some("NOERR"),
            "{title:?}: {joined:?}"
        );
        assert_fields_known("CMD_JOIN_COMPLG", &joined);

        let entry = s.send("CMD_GET_COMPLG_MYENTRY_COMPEID", &[]);
        assert_eq!(entry.text("result"), Some("NOERR"), "{title:?}");
        assert_eq!(entry.num("compe_id"), Some(1), "{title:?}: {entry:?}");

        let left = s.send("CMD_LEAVE_COMPLG", &[]);
        assert_eq!(left.text("result"), Some("NOERR"), "{title:?}");
        assert_fields_known("CMD_LEAVE_COMPLG", &left);
    }
}
