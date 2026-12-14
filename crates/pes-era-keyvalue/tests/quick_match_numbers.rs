//! The Quick Match menu's data panel (`CMD_GET_QUICKMATCHNUMBERS`) answers
//! from the World's searches, through the lobby service's own encoder and
//! decoder, so what is checked is what the client would be sent.

use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Effect, Message};
use pes_world::ids::{LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, QuickMatchCriteria, RelayPolicy, GUEST_SEARCH};
use pes_world::{Command, ConnId, LobbyConfig, World};

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num(envelope::RQID, 9);
    m.set_text(envelope::MSG, command);
    m.set_text(envelope::SVRTYPE, Context::Lobby.svrtype());
    m
}

fn packet(m: &KvMessage) -> Packet {
    let cipher = LoginCipher::pes2013().unwrap();
    Packet::new(ENVELOPE_ID, 9, envelope::encode_body(&cipher, m).unwrap())
}

/// Decode what a render produced, putting split replies back together.
fn rendered(service: &LobbyProfile, message: &Message) -> Vec<KvMessage> {
    let mut out = PacketBuf::new();
    service.render_with(9, message, &mut out);
    let cipher = LoginCipher::pes2013().unwrap();
    let mut messages = Vec::new();
    let mut pieces: Vec<u8> = Vec::new();
    for (id, body) in out.iter() {
        match envelope::Chunk::of(id) {
            None => messages.push(envelope::decode_body(&cipher, body).expect("a reply decodes")),
            Some(kind) => {
                let plain = envelope::decrypt_body(&cipher, body).expect("a chunk decrypts");
                let (slice, _) = envelope::chunk_slice(kind, &plain).expect("a chunk parses");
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

fn seat(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(n as u64);
    w.apply(Command::Connected {
        conn,
        title: Title::Pes2010,
    });
    w.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(n),
            display_name: Name::new(format!("user{n}")),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(
            ProfileId(n as i32),
            UserId(n),
            Name::new(format!("p{n}")),
        )],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n as i32),
    });
    w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    conn
}

/// Ask the service, as `conn`, and render the World's answer back to it.
fn ask(s: &LobbyProfile, w: &mut World, conn: ConnId, m: &KvMessage) -> KvMessage {
    let mut out = PacketBuf::new();
    assert!(
        !s.handle_directly(&packet(m), &mut out),
        "{:?} should be routed",
        m.command()
    );
    let Parsed::Command(command) = s.parse(conn, &packet(m)) else {
        panic!("{:?} was not routed", m.command())
    };
    let outcome = w.apply(command);
    let answer = outcome
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Send { conn: c, message } if *c == conn => Some(message.clone()),
            _ => None,
        })
        .expect("answered");
    let replies = rendered(s, &answer);
    assert_eq!(replies.len(), 1, "{replies:?}");
    replies.into_iter().next().unwrap()
}

#[test]
fn the_panel_counts_the_people_searching_and_playing_each_mode() {
    let s = LobbyProfile::menu_and_rooms(Title::Pes2010, MenuHandler::default());
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "England".into(),
        capacity: 10,
        max_rooms: 4,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: Title::Pes2010,
    }]);
    let (a, b, watcher) = (seat(&mut w, 1), seat(&mut w, 2), seat(&mut w, 3));
    let panel = |w: &mut World| {
        let reply = ask(&s, w, watcher, &request("CMD_GET_QUICKMATCHNUMBERS"));
        assert_eq!(reply.command(), Some("CMD_GET_QUICKMATCHNUMBERS"));
        (
            reply.num("rank_1vs1_num"),
            reply.num("rank_2vs2_num"),
            reply.num("free_2vs2_num"),
        )
    };
    assert_eq!(panel(&mut w), (Some(0), Some(0), Some(0)));

    // A ranked 2 vs 2 with a guest on each console: four people while the
    // pairing is being played.
    let two_a_side = QuickMatchCriteria {
        mode: GUEST_SEARCH,
        ..QuickMatchCriteria::default()
    };
    for conn in [a, b] {
        w.apply(Command::QuickMatch {
            conn,
            criteria: two_a_side,
        });
    }
    assert_eq!(panel(&mut w), (Some(0), Some(4), Some(0)));

    w.apply(Command::Disconnected { conn: a });
    w.apply(Command::Disconnected { conn: b });
    assert_eq!(panel(&mut w), (Some(0), Some(0), Some(0)));
}
