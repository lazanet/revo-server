//! PES 2011's Community Match: setting the current community puts the session
//! in that community's lobby, so its room list can be read (OBSERVED
//! 2026-10-15: `CMD_REQWATCHL_ROOMLIST` follows `CMD_SET_CURRENT_COMMU` with no
//! block joined), and resetting it takes the session out again.

use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::parked::Parked;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Effect, Message};
use pes_world::ids::{ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, ConnId, World};

struct Server {
    service: LobbyProfile,
    world: World,
    rqid: i64,
    parked: Parked,
    conn: ConnId,
}

impl Server {
    fn new() -> Self {
        let title = Title::Pes2011;
        let mut world = World::new([]);
        // The bridge keeps per-connection state in a process-wide map, and the
        // tests here run in parallel: each server gets its own connection.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let conn = ConnId(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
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
            service: LobbyProfile::menu_and_rooms(title, MenuHandler::default()),
            world,
            rqid: 0,
            parked: Parked::new(),
            conn,
        }
    }

    /// Send `command` with `numbers` and return every frame the connection is
    /// sent for it, the reply to `command` among them.
    fn send(&mut self, command: &str, numbers: &[(&str, i64)]) -> Vec<KvMessage> {
        let cipher = LoginCipher::pes2013().unwrap();
        self.rqid += 1;
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, self.rqid);
        m.set_text(envelope::MSG, command);
        m.set_text(envelope::SVRTYPE, Context::Lobby.svrtype());
        for (k, v) in numbers {
            m.set_num(k, *v);
        }
        if matches!(
            command,
            "CMD_REQWATCHL_ROOMLIST" | "CMD_REQWATCHL_COMMU_ROOMLIST"
        ) {
            m.set_num("list_max", 100);
            m.set_text("list_name", "room_list");
            m.set_text("listid_name", "room_id");
            m.set_text("listnum_name", "room_list_num");
        }
        let packet = Packet::new(
            ENVELOPE_ID,
            self.rqid as u32,
            envelope::encode_body(&cipher, &m).unwrap(),
        );
        self.parked.park(command, self.rqid);
        let mut direct = PacketBuf::new();
        let mut frames = Vec::new();
        let mut outcome = pes_world::Outcome::default();
        if self.service.handle_directly(&packet, &mut direct) {
            frames.extend(decode(&direct));
        } else {
            let routed = match self.service.parse(self.conn, &packet) {
                Parsed::Command(c) => c,
                other => panic!("{command} was not routed: {other:?}"),
            };
            outcome = self.world.apply(routed);
        }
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
        frames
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

fn only<'a>(frames: &'a [KvMessage], command: &str) -> &'a KvMessage {
    let mut named = frames.iter().filter(|f| f.command() == Some(command));
    let first = named
        .next()
        .unwrap_or_else(|| panic!("no {command}: {frames:?}"));
    assert!(named.next().is_none(), "two {command}: {frames:?}");
    first
}

fn found(s: &mut Server) -> i64 {
    let out = s.world.apply(Command::CreateGroup {
        conn: s.conn,
        name: "Elevens".into(),
    });
    out.effects
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::GroupCreated { group },
                ..
            } => Some(i64::from(group.0)),
            _ => None,
        })
        .expect("a group")
}

#[test]
fn a_refused_room_list_is_named_for_the_request() {
    let mut s = Server::new();
    let frames = s.send("CMD_REQWATCHL_ROOMLIST", &[]);
    let refused = only(&frames, "CMD_REQWATCHL_ROOMLIST");
    assert_ne!(refused.text("result"), Some("NOERR"), "{refused:?}");
    assert_eq!(refused.num(envelope::RQID), Some(s.rqid), "{refused:?}");
}

#[test]
fn setting_the_current_community_makes_its_room_list_readable() {
    let mut s = Server::new();
    let id = found(&mut s);

    let frames = s.send("CMD_SET_CURRENT_COMMU", &[("commu_id", id)]);
    let reply = only(&frames, "CMD_SET_CURRENT_COMMU");
    assert_eq!(reply.text("result"), Some("NOERR"));
    assert_eq!(reply.num(envelope::RQID), Some(s.rqid));
    assert_eq!(frames.len(), 1, "no other frame: {frames:?}");

    let frames = s.send("CMD_REQWATCHL_ROOMLIST", &[]);
    let list = only(&frames, "CMD_REQWATCHL_ROOMLIST");
    assert_eq!(list.text("result"), Some("NOERR"), "{list:?}");

    let frames = s.send("CMD_RESET_CURRENT_COMMU", &[]);
    assert_eq!(
        only(&frames, "CMD_RESET_CURRENT_COMMU").text("result"),
        Some("NOERR")
    );
    assert_eq!(frames.len(), 1, "{frames:?}");
    let frames = s.send("CMD_REQWATCHL_ROOMLIST", &[]);
    assert_ne!(
        only(&frames, "CMD_REQWATCHL_ROOMLIST").text("result"),
        Some("NOERR")
    );
}

/// PES 2012's Community Match asks with its own command and reads the reply
/// under that name.
#[test]
fn the_community_room_list_answers_under_its_own_name() {
    let mut s = Server::new();
    let id = found(&mut s);
    s.send("CMD_SET_CURRENT_COMMU", &[("commu_id", id)]);
    let frames = s.send("CMD_REQWATCHL_COMMU_ROOMLIST", &[]);
    let list = only(&frames, "CMD_REQWATCHL_COMMU_ROOMLIST");
    assert_eq!(list.text("result"), Some("NOERR"), "{list:?}");
    assert!(
        frames
            .iter()
            .all(|f| f.command() != Some("CMD_REQWATCHL_ROOMLIST")),
        "{frames:?}"
    );
}
