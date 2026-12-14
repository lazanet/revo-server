//! PES 2013's session rooms through the real lobby chain and a real World:
//! community members open and join one, see each other on the member list
//! watch, the owner starts it, everyone says they are ready, and then both
//! are in the room of the session's id, with no join (observed live). Start
//! Match on the session screen enters the match; once both have, the session
//! state `SETENV` takes them to it, and the match is kept by the room path.
//! Leaving and going away are told to whoever is left.

use std::collections::HashMap;

use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::player_settings::PlayerSettings;
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::parked::Parked;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::Effect;
use pes_world::ids::{LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, ConnId, LobbyConfig, World};

struct Net {
    world: World,
    settings: PlayerSettings,
    links: HashMap<ConnId, LobbyProfile>,
    render: LobbyProfile,
    parked: HashMap<ConnId, Parked>,
    inbox: HashMap<ConnId, Vec<KvMessage>>,
}

fn decode_all(out: &PacketBuf) -> Vec<KvMessage> {
    let cipher = LoginCipher::pes2013().unwrap();
    let mut messages = Vec::new();
    let mut pieces: Vec<u8> = Vec::new();
    for (id, body) in out.iter() {
        match envelope::Chunk::of(id) {
            None => messages
                .push(envelope::decode_body(&cipher, body).expect("a reply we sent decodes")),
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

impl Net {
    fn new() -> Self {
        let world = World::new([LobbyConfig {
            id: LobbyId(1),
            name: "Open Community".into(),
            capacity: 20,
            max_rooms: 8,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: Title::Pes2013,
        }]);
        let settings = PlayerSettings::default();
        let render = Self::service(&settings);
        Self {
            world,
            settings,
            links: HashMap::new(),
            render,
            parked: HashMap::new(),
            inbox: HashMap::new(),
        }
    }

    fn service(settings: &PlayerSettings) -> LobbyProfile {
        LobbyProfile::menu_and_rooms(
            Title::Pes2013,
            MenuHandler::default().with_player_settings(settings.clone()),
        )
    }

    fn apply(&mut self, command: Command) {
        let outcome = self.world.apply(command);
        for effect in outcome.effects {
            let (conns, message) = match effect {
                Effect::Send { conn, message } => (vec![conn], message),
                Effect::Broadcast { conns, message } => (conns, message),
                Effect::Disconnect { .. } => continue,
            };
            for to in conns {
                let parked = self.parked.entry(to).or_default().clone();
                let correlation = self.render.correlation(&parked, &message);
                let mut out = PacketBuf::new();
                self.render.render_for(to, correlation, &message, &mut out);
                let replies = decode_all(&out);
                self.inbox.entry(to).or_default().extend(replies);
            }
        }
    }

    /// Signed in with a player chosen, and in the lobby when `in_lobby`.
    fn seat(&mut self, n: u64, in_lobby: bool) -> ConnId {
        let conn = ConnId(n);
        let id = n as u32;
        self.links.insert(conn, Self::service(&self.settings));
        self.apply(Command::Connected {
            conn,
            title: Title::Pes2013,
        });
        self.apply(Command::Authenticated {
            conn,
            account: Account {
                id: UserId(id),
                display_name: Name::new(format!("user{n}")),
                external_id: None,
                relay: RelayPolicy::Direct,
            },
            profiles: vec![Profile::new(
                ProfileId(id as i32),
                UserId(id),
                Name::new(format!("p{n}")),
            )],
        });
        self.apply(Command::SelectProfile {
            conn,
            profile: ProfileId(id as i32),
        });
        if in_lobby {
            self.apply(Command::JoinLobby {
                conn,
                lobby: LobbyId(1),
            });
        }
        self.take(conn);
        conn
    }

    fn send(
        &mut self,
        conn: ConnId,
        command: &str,
        rqid: i64,
        fields: impl FnOnce(&mut KvMessage),
    ) {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, rqid)
            .set_text(envelope::MSG, command)
            .set_text(envelope::SVRTYPE, Context::Lobby.svrtype());
        fields(&mut m);
        let packet = Packet::new(
            ENVELOPE_ID,
            rqid as u32,
            envelope::encode_body(&LoginCipher::pes2013().unwrap(), &m).unwrap(),
        );
        let link = self.links[&conn].clone();
        if let Some(park) = link.park(&packet) {
            self.parked
                .entry(conn)
                .or_default()
                .park(&park.command, park.correlation);
        }
        let mut commands = Vec::new();
        let mut direct = PacketBuf::new();
        if link.handle_directly(&packet, &mut direct) {
            let replies = decode_all(&direct);
            self.inbox.entry(conn).or_default().extend(replies);
        } else if let Parsed::Command(c) = link.parse(conn, &packet) {
            commands.push(c);
        }
        commands.extend(link.side_effect(conn, &packet));
        for command in commands {
            self.apply(command);
        }
    }

    fn take(&mut self, conn: ConnId) -> Vec<KvMessage> {
        self.inbox.remove(&conn).unwrap_or_default()
    }

    /// `CMD_JOIN_SESSION` for a one against one match in community 7, as the
    /// client's builder sends it.
    fn join(&mut self, conn: ConnId, rqid: i64, community: i64) -> KvMessage {
        self.send(conn, "CMD_JOIN_SESSION", rqid, |m| {
            m.set_text("session_kind", "FREE_MATCH_1VS1")
                .set_text("session_category", "COMMU_SESSION")
                .set_num("commu_id", community);
        });
        one(&self.take(conn), "CMD_JOIN_SESSION").clone()
    }

    fn watch_members(&mut self, conn: ConnId, rqid: i64, room: i64) -> KvMessage {
        self.send(conn, "CMD_REQWATCHL_ROOMPLAYERLIST_SESSION", rqid, |m| {
            m.set_num("room_id", room);
        });
        one(&self.take(conn), "CMD_REQWATCHL_ROOMPLAYERLIST_SESSION").clone()
    }
}

fn one<'a>(messages: &'a [KvMessage], command: &str) -> &'a KvMessage {
    let found: Vec<_> = messages
        .iter()
        .filter(|m| m.command() == Some(command))
        .collect();
    assert_eq!(found.len(), 1, "expected one {command}: {messages:?}");
    found[0]
}

/// `(pid, side)` of every member listed, in order.
fn listed(m: &KvMessage) -> Vec<(i64, String)> {
    let Some(pes_proto::kv::KvValue::List(entries)) = m.get("roomplayer_list") else {
        panic!("no roomplayer_list: {m:?}");
    };
    assert_eq!(m.num("roomplayer_list_num"), Some(entries.len() as i64));
    entries
        .iter()
        .map(|e| {
            (
                e.num("pid").expect("pid"),
                e.text("side").expect("side").to_string(),
            )
        })
        .collect()
}

/// A departure: the member removed by pid (`list_type="DEL"`), then the
/// whole list again, both on the member-list watch.
fn assert_departed(got: &[KvMessage], gone: i64, left: Vec<(i64, String)>) {
    let lists: Vec<_> = got
        .iter()
        .filter(|m| m.command() == Some("CMD_REQWATCHL_ROOMPLAYERLIST_SESSION"))
        .collect();
    assert_eq!(lists.len(), 2, "{got:?}");
    assert_eq!(lists[0].text("list_type"), Some("DEL"));
    let Some(pes_proto::kv::KvValue::List(entries)) = lists[0].get("roomplayer_list") else {
        panic!()
    };
    assert_eq!(
        entries.iter().map(|e| e.num("pid")).collect::<Vec<_>>(),
        vec![Some(gone)]
    );
    assert_eq!(lists[1].text("list_type"), Some("ADD"));
    assert_eq!(listed(lists[1]), left);
}

/// Every field the client's table codec requires of a member (`0x55a920`).
const MEMBER_FIELDS: &[&str] = &[
    "pid",
    "name",
    "room_player_id",
    "host_addr",
    "reflexive_addr",
    "relayed_addr",
    "ntl_nat_type",
    "nickname_id",
    "contribution_prize",
    "team_match_nice_num",
    "evaluation_average",
    "stats",
    "game_entry_no",
    "is_team_data_load",
    "side",
];

#[test]
fn two_members_meet_start_and_play_their_match_in_the_room() {
    let mut net = Net::new();
    // The two members are in no lobby, as observed live: the overlay is opened
    // from the network menus.
    let (a, b, c) = (
        net.seat(9101, false),
        net.seat(9102, false),
        net.seat(9103, true),
    );

    let joined = net.join(a, 10, 7);
    assert_eq!(
        (joined.num("rqid"), joined.text("result")),
        (Some(10), Some("NOERR"))
    );
    let room = joined.num("room_id").expect("room_id");
    assert_eq!(joined.num("owner_pid"), Some(9101));
    let first = net.watch_members(a, 11, room);
    assert_eq!(listed(&first), vec![(9101, "HOME".to_string())]);
    // The client's list-watch handler fails a list with no list_type.
    assert_eq!(first.text("list_type"), Some("ADD"));

    // The second member is matched into the same room and told its owner;
    // the first hears of it on its watch.
    let joined = net.join(b, 20, 7);
    assert_eq!(
        (joined.num("room_id"), joined.num("owner_pid")),
        (Some(room), Some(9101))
    );
    let pushed = net.take(a);
    let pushed = one(&pushed, "CMD_REQWATCHL_ROOMPLAYERLIST_SESSION");
    assert_eq!(
        pushed.num("rqid"),
        Some(11),
        "on the watch the first member armed"
    );
    let both = vec![(9101, "HOME".to_string()), (9102, "AWAY".to_string())];
    assert_eq!(listed(pushed), both);
    let members = net.watch_members(b, 21, room);
    assert_eq!(listed(&members), both);
    let Some(pes_proto::kv::KvValue::List(entries)) = members.get("roomplayer_list") else {
        unreachable!()
    };
    for field in MEMBER_FIELDS {
        assert!(
            entries.iter().all(|e| e.get(field).is_some()),
            "every member has {field}"
        );
    }

    // A member of another community is not matched into it.
    let elsewhere = net.join(c, 30, 8);
    assert_ne!(elsewhere.num("room_id"), Some(room));
    net.send(c, "CMD_LEAVE_ROOM", 31, |_| {});
    assert_eq!(
        one(&net.take(c), "CMD_LEAVE_ROOM").text("result"),
        Some("NOERR")
    );

    // Only the owner starts it; then everyone is told.
    net.send(b, "CMD_START_SESSION", 22, |_| {});
    assert_eq!(
        one(&net.take(b), "CMD_START_SESSION").text("result"),
        Some("ERR_DATABASE")
    );
    net.send(a, "CMD_START_SESSION", 12, |_| {});
    let got = net.take(a);
    assert_eq!(one(&got, "CMD_START_SESSION").text("result"), Some("NOERR"));
    assert_eq!(
        one(&got, "CMD_WATCH_START_SESSION").text("result"),
        Some("NOERR")
    );
    assert_eq!(
        one(&net.take(b), "CMD_WATCH_START_SESSION").text("result"),
        Some("NOERR")
    );

    // The one against one notice reaches the other member.
    net.send(a, "CMD_SEND_NOTICE", 13, |m| {
        m.set_num("pid_list_num", 1)
            .set_num_array("pid_list", &[9102])
            .set_text("data", "[1]YES");
    });
    assert_eq!(
        one(&net.take(b), "CMD_WATCH_NOTICE").text("data"),
        Some("[1]YES")
    );
    net.take(a);

    // A member that picks its side is answered as the room path answers it,
    // and everyone sees the side.
    net.send(b, "CMD_ENTRY_GAME", 23, |m| {
        m.set_text("entry", "FALSE").set_text("side", "HOME");
    });
    let got = net.take(b);
    assert_eq!(one(&got, "CMD_ENTRY_GAME").text("result"), Some("NOERR"));
    let homes = vec![(9101, "HOME".to_string()), (9102, "HOME".to_string())];
    assert_eq!(
        listed(one(&got, "CMD_REQWATCHL_ROOMPLAYERLIST_SESSION")),
        homes
    );
    assert_eq!(
        listed(one(&net.take(a), "CMD_REQWATCHL_ROOMPLAYERLIST_SESSION")),
        homes
    );

    // Ready: told once everyone is.
    net.send(a, "CMD_READY_START_SESSION", 14, |m| {
        m.set_num("pid", 9101);
    });
    let got = net.take(a);
    assert_eq!(
        one(&got, "CMD_READY_START_SESSION").text("result"),
        Some("NOERR")
    );
    assert!(got
        .iter()
        .all(|m| m.command() != Some("CMD_WATCH_READY_START_SESSION")));
    net.send(b, "CMD_READY_START_SESSION", 24, |m| {
        m.set_num("pid", 9102);
    });
    let got = net.take(b);
    assert_eq!(
        one(&got, "CMD_READY_START_SESSION").text("result"),
        Some("NOERR")
    );
    assert_eq!(
        one(&got, "CMD_WATCH_READY_START_SESSION").text("result"),
        Some("NOERR")
    );
    assert_eq!(
        one(&net.take(a), "CMD_WATCH_READY_START_SESSION").text("result"),
        Some("NOERR")
    );

    // Everyone is ready, so both are seated in the room: the client sends no
    // CMD_JOIN_ROOM (observed live), and a stranger cannot take a seat.
    net.send(c, "CMD_JOIN_ROOM", 33, |m| {
        m.set_num("room_id", room);
    });
    assert_ne!(
        one(&net.take(c), "CMD_JOIN_ROOM").text("result"),
        Some("NOERR")
    );

    // Start Match on the session screen: the session's entry (`0x61bc50`),
    // answered with `result` alone. The first is not yet everyone, so nothing
    // else is said; the room path's entry pushes are for a screen that is not
    // there (`CMD_WATCH_ENTRY_GAME` is registered only by the lobby room
    // scene, `0x622b77`).
    net.send(a, "CMD_ENTRY_GAME", 17, |m| {
        m.set_text("entry", "TRUE").set_text("side", "HOME");
    });
    let got = net.take(a);
    assert_eq!(one(&got, "CMD_ENTRY_GAME").text("result"), Some("NOERR"));
    for absent in [
        "CMD_WATCH_ROOMSTATE_SESSION",
        "CMD_WATCH_ENTRY_GAME",
        "CMD_REQWATCHL_ROOMPLAYERLIST_NTL",
    ] {
        assert!(
            got.iter().all(|m| m.command() != Some(absent)),
            "{absent}: {got:?}"
        );
    }
    net.take(b);
    // The second makes everyone: both are told the session state is SETENV,
    // which is what takes the session scene to the match (`0x535000` ->
    // `0x5d6130`).
    net.send(b, "CMD_ENTRY_GAME", 26, |m| {
        m.set_text("entry", "TRUE").set_text("side", "AWAY");
    });
    for conn in [a, b] {
        let got = net.take(conn);
        let state = one(&got, "CMD_WATCH_ROOMSTATE_SESSION");
        assert_eq!(
            (
                state.text("result"),
                state.text("event"),
                state.text("state"),
                state.num("rqid")
            ),
            (Some("NOERR"), Some("StateChanged"), Some("SETENV"), Some(0)),
            "{conn:?}"
        );
        assert!(
            got.iter()
                .all(|m| m.command() != Some("CMD_WATCH_ENTRY_GAME")),
            "{conn:?}: {got:?}"
        );
    }

    // The match is the room's: the host's reports reach the World and the
    // result is sent to both players.
    net.send(a, "CMD_SET_GAMEMEMBERENV", 18, |m| {
        let mut home = KvMessage::new();
        home.set_text("sideLeader", "YES")
            .set_text("side", "HOME")
            .set_num("pid", 9101);
        let mut away = KvMessage::new();
        away.set_text("sideLeader", "YES")
            .set_text("side", "AWAY")
            .set_num("pid", 9102);
        m.set_list("envlist", vec![home, away])
            .set_num("list_num", 2);
    });
    for (phase, rqid) in [("1ST", 19), ("END", 20)] {
        net.send(a, "CMD_CHANGE_GAMEPHASE", rqid, |m| {
            m.set_text("phase", phase);
        });
    }
    for conn in [a, b] {
        let got = net.take(conn);
        assert_eq!(
            one(&got, "CMD_WATCH_GAMEADDPOINT").text("winner_side"),
            Some("WINNER_NONE"),
            "{conn:?}"
        );
    }
    // A goalless match between the two members is a draw between them,
    // with no COM side.
    let history = net.world.records_mut().history(ProfileId(9101));
    let record = history.first().expect("the match is recorded");
    assert_eq!(
        (record.home.profile, record.away.profile),
        (ProfileId(9101), ProfileId(9102))
    );
    assert_eq!(
        (record.home.total(), record.away.total(), record.winner),
        (0, 0, None)
    );
    assert!(record.extras.is_empty());

    // Each member's post-match screens close with CMD_LEAVE_GAME (`0x61c340`)
    // and it goes back to the session screen, whose stored state is still
    // SETENV (nothing in the client resets it): it is told the session is
    // back at its room menu, and nobody else is told anything.
    net.send(a, "CMD_LEAVE_GAME", 21, |m| {
        m.set_num("pid", 9101);
    });
    let got = net.take(a);
    let state = one(&got, "CMD_WATCH_ROOMSTATE_SESSION");
    assert_eq!(
        (state.text("event"), state.text("state"), state.num("rqid")),
        (Some("StateChanged"), Some("ROOM_MENU_WAITING"), Some(0))
    );
    assert!(net.take(b).is_empty());

    // A rematch: both enter again, and the match is set up again only once
    // both have.
    net.send(b, "CMD_LEAVE_GAME", 27, |m| {
        m.set_num("pid", 9102);
    });
    net.take(b);
    net.send(a, "CMD_ENTRY_GAME", 22, |m| {
        m.set_text("entry", "TRUE").set_text("side", "HOME");
    });
    assert!(net
        .take(a)
        .iter()
        .all(|m| m.command() != Some("CMD_WATCH_ROOMSTATE_SESSION")));
    net.take(b);
    net.send(b, "CMD_ENTRY_GAME", 28, |m| {
        m.set_text("entry", "TRUE").set_text("side", "AWAY");
    });
    for conn in [a, b] {
        assert_eq!(
            one(&net.take(conn), "CMD_WATCH_ROOMSTATE_SESSION").text("state"),
            Some("SETENV")
        );
    }

    // The room is in the lobby's list now that somebody is in it.
    net.send(c, "CMD_REQWATCHL_ROOMLIST", 34, |_| {});
    let got = net.take(c);
    let list = got
        .iter()
        .find(|m| m.get("room_list").is_some())
        .expect("a room list");
    let Some(pes_proto::kv::KvValue::List(rooms)) = list.get("room_list") else {
        panic!("{list:?}")
    };
    assert!(rooms.iter().any(|r| r.num("room_id") == Some(room)));
}

#[test]
fn an_owner_who_leaves_hands_the_room_on_and_a_member_who_goes_frees_a_seat() {
    let mut net = Net::new();
    // In no lobby: the overlay is opened from the network menus.
    let (a, b, c) = (
        net.seat(9201, false),
        net.seat(9202, false),
        net.seat(9203, false),
    );
    let room = net.join(a, 10, 3).num("room_id").expect("room_id");
    net.watch_members(a, 11, room);
    assert_eq!(net.join(b, 20, 3).num("room_id"), Some(room));
    net.watch_members(b, 21, room);
    net.take(a);

    // Full: a third member of a one against one opens another.
    assert_ne!(net.join(c, 30, 3).num("room_id"), Some(room));

    net.send(a, "CMD_LEAVE_ROOM", 12, |_| {});
    assert_eq!(
        one(&net.take(a), "CMD_LEAVE_ROOM").text("result"),
        Some("NOERR")
    );
    let got = net.take(b);
    let state = one(&got, "CMD_WATCH_ROOMSTATE_SESSION");
    assert_eq!(
        (state.text("event"), state.num("owner_pid")),
        (Some("OwnerChanged"), Some(9202))
    );
    assert_departed(&got, 9201, vec![(9202, "HOME".to_string())]);

    // Too few to start now.
    net.send(b, "CMD_START_SESSION", 22, |_| {});
    assert_eq!(
        one(&net.take(b), "CMD_START_SESSION").text("result"),
        Some("ERR_PLAYERISNOTENOUGH")
    );

    // The one who left can come back into it, and going away frees the seat
    // again.
    assert_eq!(net.join(a, 13, 3).num("room_id"), Some(room));
    net.take(b);
    net.apply(Command::Disconnected { conn: a });
    let got = net.take(b);
    assert_departed(&got, 9201, vec![(9202, "HOME".to_string())]);
    assert!(
        got.iter()
            .all(|m| m.command() != Some("CMD_WATCH_ROOMSTATE_SESSION")),
        "the owner stayed"
    );
}

#[test]
fn a_session_request_from_a_player_in_none_is_refused_in_the_clients_terms() {
    let mut net = Net::new();
    let a = net.seat(9301, true);
    net.send(a, "CMD_READY_START_SESSION", 10, |m| {
        m.set_num("pid", 9301);
    });
    assert_eq!(
        one(&net.take(a), "CMD_READY_START_SESSION").text("result"),
        Some("ERR_DATABASE")
    );
    net.send(a, "CMD_CREATEJOIN_ROOM", 11, |m| {
        m.set_text("name", "mine");
    });
    net.take(a);
    let refused = net.join(a, 12, 7);
    assert_eq!(refused.text("result"), Some("ERR_ALREADYINROOM"));
}

#[test]
fn a_member_who_leaves_after_everyone_was_ready_is_told_to_the_other() {
    let mut net = Net::new();
    let (a, b) = (net.seat(9401, false), net.seat(9402, false));
    let room = net.join(a, 10, 5).num("room_id").expect("room_id");
    net.watch_members(a, 11, room);
    net.join(b, 20, 5);
    net.watch_members(b, 21, room);
    net.send(a, "CMD_START_SESSION", 12, |_| {});
    net.send(a, "CMD_READY_START_SESSION", 13, |m| {
        m.set_num("pid", 9401);
    });
    net.send(b, "CMD_READY_START_SESSION", 22, |m| {
        m.set_num("pid", 9402);
    });
    net.take(a);
    net.take(b);

    // An entry, then a change of mind: entering again is needed.
    for (entry, rqid) in [("TRUE", 23), ("FALSE", 24)] {
        net.send(b, "CMD_ENTRY_GAME", rqid, |m| {
            m.set_text("entry", entry).set_text("side", "AWAY");
        });
    }
    net.take(b);
    net.send(a, "CMD_ENTRY_GAME", 14, |m| {
        m.set_text("entry", "TRUE").set_text("side", "HOME");
    });
    assert!(net
        .take(a)
        .iter()
        .all(|m| m.command() != Some("CMD_WATCH_ROOMSTATE_SESSION")));
    net.take(b);

    // The owner leaves the match screen: the other is handed the session and
    // shown the member list without it (`0x5d6ae0` sees fewer than two).
    net.send(a, "CMD_LEAVE_ROOM", 15, |_| {});
    assert_eq!(
        one(&net.take(a), "CMD_LEAVE_ROOM").text("result"),
        Some("NOERR")
    );
    let got = net.take(b);
    let state = one(&got, "CMD_WATCH_ROOMSTATE_SESSION");
    assert_eq!(
        (state.text("event"), state.num("owner_pid")),
        (Some("OwnerChanged"), Some(9402))
    );
    assert_departed(&got, 9401, vec![(9402, "AWAY".to_string())]);
}
