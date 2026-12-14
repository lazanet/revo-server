//! PES 2013's room owner removing a member, and its lobby list counting the
//! World's players, through the real profile and a real World.

use std::collections::HashMap;

use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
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
    links: HashMap<ConnId, LobbyProfile>,
    render: LobbyProfile,
    parked: HashMap<ConnId, Parked>,
    inbox: HashMap<ConnId, Vec<KvMessage>>,
}

fn service() -> LobbyProfile {
    LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default())
}

fn decode(body: &[u8]) -> KvMessage {
    let m = envelope::decode_body(&LoginCipher::pes2013().unwrap(), body)
        .expect("a reply we sent decodes");
    assert!(m.get(pes_era_keyvalue::service::ANSWERS).is_none(), "{m:?}");
    m
}

impl Net {
    fn new() -> Self {
        let world = World::new((1..=2).map(|i| LobbyConfig {
            id: LobbyId(i),
            name: format!("Block {i}"),
            capacity: 10,
            max_rooms: 4,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: Title::Pes2013,
        }));
        Self {
            world,
            links: HashMap::new(),
            render: service(),
            parked: HashMap::new(),
            inbox: HashMap::new(),
        }
    }

    /// Signed in, a player chosen, in block 1.
    fn seat(&mut self, n: u64) -> ConnId {
        let conn = ConnId(n);
        let id = n as u32;
        self.links.insert(conn, service());
        self.world.apply(Command::Connected {
            conn,
            title: Title::Pes2013,
        });
        self.world.apply(Command::Authenticated {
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
        self.world.apply(Command::SelectProfile {
            conn,
            profile: ProfileId(id as i32),
        });
        self.world.apply(Command::JoinLobby {
            conn,
            lobby: LobbyId(1),
        });
        conn
    }

    fn send(&mut self, conn: ConnId, command: &str, rqid: i64, nums: &[(&str, i64)]) {
        self.send_with(conn, command, rqid, &[("name", "room")], nums)
    }

    fn send_with(
        &mut self,
        conn: ConnId,
        command: &str,
        rqid: i64,
        texts: &[(&str, &str)],
        nums: &[(&str, i64)],
    ) {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, rqid)
            .set_text(envelope::MSG, command)
            .set_text(envelope::SVRTYPE, Context::Lobby.svrtype());
        for (k, v) in texts {
            m.set_text(k, v);
        }
        for (k, v) in nums {
            m.set_num(k, *v);
        }
        let packet = Packet::new(
            ENVELOPE_ID,
            rqid as u32,
            envelope::encode_body(&LoginCipher::pes2013().unwrap(), &m).unwrap(),
        );
        let link = &self.links[&conn];
        if let Some(park) = link.park(&packet) {
            self.parked
                .entry(conn)
                .or_default()
                .park(&park.command, park.correlation);
        }
        let mut commands = Vec::new();
        let mut direct = PacketBuf::new();
        if link.handle_directly(&packet, &mut direct) {
            let replies: Vec<KvMessage> = direct.iter().map(|(_, b)| decode(b)).collect();
            self.inbox.entry(conn).or_default().extend(replies);
        } else if let Parsed::Command(c) = link.parse(conn, &packet) {
            commands.push(c);
        }
        commands.extend(link.side_effect(conn, &packet));
        for command in commands {
            for effect in self.world.apply(command).effects {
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
                    let replies: Vec<KvMessage> = out.iter().map(|(_, b)| decode(b)).collect();
                    self.inbox.entry(to).or_default().extend(replies);
                }
            }
        }
    }

    fn take(&mut self, conn: ConnId) -> Vec<KvMessage> {
        self.inbox.remove(&conn).unwrap_or_default()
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

/// Alice owns a room Bob is in.
fn owned_room(base: u64) -> (Net, ConnId, ConnId) {
    let mut net = Net::new();
    let (a, b) = (net.seat(base + 1), net.seat(base + 2));
    net.send(a, "CMD_CREATEJOIN_ROOM", 5, &[]);
    let room = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .expect("room_id");
    net.send(b, "CMD_JOIN_ROOM", 6, &[("room_id", room)]);
    net.take(a);
    net.take(b);
    (net, a, b)
}

#[test]
fn the_owner_removes_a_member_and_both_are_told() {
    let (mut net, a, b) = owned_room(9100);
    net.send(a, "CMD_KICK_ROOMMEMBER", 7, &[("target_pid", 9102)]);
    let got = net.take(a);
    let kick = one(&got, "CMD_KICK_ROOMMEMBER");
    assert_eq!(
        (kick.num("rqid"), kick.text("result")),
        (Some(7), Some("NOERR"))
    );
    let got = net.take(b);
    let state = one(&got, "CMD_WATCH_ROOMSTATE");
    assert_eq!(
        (state.text("event"), state.num("owner_pid")),
        (Some("Kicked"), Some(9101))
    );

    // Out already, its own leave still succeeds.
    net.send(b, "CMD_LEAVE_ROOM", 8, &[]);
    let got = net.take(b);
    let left = one(&got, "CMD_LEAVE_ROOM");
    assert_eq!(
        (left.num("rqid"), left.text("result")),
        (Some(8), Some("NOERR"))
    );
}

#[test]
fn only_the_owner_removes_anyone() {
    let (mut net, _, b) = owned_room(9200);
    net.send(b, "CMD_KICK_ROOMMEMBER", 7, &[("target_pid", 9201)]);
    let got = net.take(b);
    let refused = one(&got, "CMD_KICK_ROOMMEMBER");
    assert_eq!(
        (refused.num("rqid"), refused.text("result")),
        (Some(7), Some("ERR_NOTROOMOWNER"))
    );
}

#[test]
fn the_lobby_list_counts_everyone_in_its_blocks() {
    let mut net = Net::new();
    let (a, _) = (net.seat(9301), net.seat(9302));
    net.send(a, "CMD_GET_LOBBYLIST", 11, &[]);
    let got = net.take(a);
    let list = one(&got, "CMD_GET_LOBBYLIST");
    assert_eq!(
        (list.num("rqid"), list.text("result")),
        (Some(11), Some("NOERR"))
    );
    assert_eq!(list.num("lobby_list_num"), Some(1));
    let lobby = &list.list("lobby_list").expect("a list")[0];
    assert_eq!(
        (lobby.num("lobby_id"), lobby.text("name")),
        (Some(1), Some("Open Community"))
    );
    assert_eq!(lobby.num("player_num"), Some(2));
}

#[test]
fn a_rename_is_answered_on_its_own_command() {
    let (mut net, a, _) = owned_room(9300);
    net.send(a, "CMD_CHANGE_ROOMNAME", 9, &[]);
    let got = net.take(a);
    let renamed = one(&got, "CMD_CHANGE_ROOMNAME");
    assert_eq!(
        (renamed.num("rqid"), renamed.text("result")),
        (Some(9), Some("NOERR"))
    );
}

#[test]
fn the_player_left_behind_is_told_it_owns_the_room() {
    let (mut net, a, b) = owned_room(9400);
    net.send(a, "CMD_LEAVE_ROOM", 10, &[]);
    let got = net.take(b);
    let state = one(&got, "CMD_WATCH_ROOMSTATE");
    assert_eq!(
        (state.text("event"), state.num("owner_pid")),
        (Some("OwnerChanged"), Some(9402))
    );
}

#[test]
fn room_chat_reaches_the_room_only_and_answers_its_sender() {
    let (mut net, a, b) = owned_room(9500);
    let outsider = net.seat(9503);
    net.take(outsider);
    net.send_with(
        a,
        "CMD_SEND_TEXTCHAT",
        11,
        &[("channel", "ROOM"), ("statement", "hello")],
        &[],
    );
    let got = net.take(a);
    let ack = one(&got, "CMD_SEND_TEXTCHAT");
    assert_eq!(
        (ack.num("rqid"), ack.text("result")),
        (Some(11), Some("NOERR"))
    );
    for got in [got.clone(), net.take(b)] {
        let line = one(&got, "CMD_WATCH_TEXTCHAT");
        assert_eq!(
            (line.num("from_pid"), line.text("statement")),
            (Some(9501), Some("hello"))
        );
    }
    assert!(net
        .take(outsider)
        .iter()
        .all(|m| m.command() != Some("CMD_WATCH_TEXTCHAT")));
}

/// The room list entries a batch of replies carries, as (room, members).
fn listed_rooms(messages: &[KvMessage]) -> Vec<(i64, i64)> {
    messages
        .iter()
        .filter_map(|m| m.list("room_list"))
        .flat_map(|l| {
            l.iter()
                .filter_map(|r| Some((r.num("room_id")?, r.num("gamer_num")?)))
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn the_rest_of_the_block_and_the_owner_see_a_room_fill() {
    let mut net = Net::new();
    let (a, b, c) = (net.seat(9601), net.seat(9602), net.seat(9603));
    net.take(c);
    net.send(a, "CMD_CREATEJOIN_ROOM", 5, &[]);
    let room = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .expect("room_id");
    assert!(
        listed_rooms(&net.take(c)).contains(&(room, 1)),
        "the block sees the new room"
    );
    net.send(b, "CMD_JOIN_ROOM", 6, &[("room_id", room)]);
    assert!(
        listed_rooms(&net.take(b)).contains(&(room, 2)),
        "the joiner, as before"
    );
    assert!(
        listed_rooms(&net.take(c)).contains(&(room, 2)),
        "the block sees it fill"
    );
    assert!(
        listed_rooms(&net.take(a)).contains(&(room, 2)),
        "and so does its owner"
    );
}

#[test]
fn a_two_player_room_turns_a_third_away() {
    let mut net = Net::new();
    let (a, b, c) = (net.seat(9701), net.seat(9702), net.seat(9703));
    net.send(a, "CMD_CREATEJOIN_ROOM", 5, &[("max_players", 2)]);
    let room = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .expect("room_id");
    net.send(b, "CMD_JOIN_ROOM", 6, &[("room_id", room)]);
    assert_eq!(
        one(&net.take(b), "CMD_JOIN_ROOM").text("result"),
        Some("NOERR")
    );
    net.send(c, "CMD_JOIN_ROOM", 7, &[("room_id", room)]);
    // The client's own name for it, from its table for this command.
    assert_eq!(
        one(&net.take(c), "CMD_JOIN_ROOM").text("result"),
        Some("ERR_ROOMISFULL")
    );
}

#[test]
fn a_member_who_leaves_is_taken_out_of_the_room_player_list() {
    let (mut net, a, b) = owned_room(9800);
    net.send(a, "CMD_REQWATCHL_ROOMPLAYERLIST_NTL", 12, &[]);
    net.take(a);
    net.send(b, "CMD_LEAVE_ROOM", 13, &[]);
    let got = net.take(a);
    let removed: Vec<i64> = got
        .iter()
        .filter(|m| {
            m.command() == Some("CMD_REQWATCHL_ROOMPLAYERLIST_NTL")
                && m.text("list_type") == Some("DEL")
        })
        .flat_map(|m| {
            m.list("roomplayer_list")
                .unwrap_or_default()
                .iter()
                .filter_map(|e| e.num("pid"))
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(removed, vec![9802]);
}

/// A Ranking Match search seats its player in a block, and leaving the match
/// room leaves them there. Picking a block from the Friendly Match Lobby's
/// list afterwards has to be answered as a join, the same block or another:
/// a refusal is "An unexpected problem has occurred" on the client
/// (observed on two retail clients after a Ranking Match).
#[test]
fn a_player_already_in_a_block_can_pick_one_from_the_list() {
    let mut net = Net::new();
    let (a, b) = (net.seat(9601), net.seat(9602));
    net.take(a);
    net.take(b);

    net.send(a, "CMD_JOIN_BLOCK", 12, &[("block_id", 1)]);
    let got = net.take(a);
    let joined = one(&got, "CMD_JOIN_BLOCK");
    assert_eq!(
        (joined.num("rqid"), joined.text("result")),
        (Some(12), Some("NOERR"))
    );

    net.send(b, "CMD_JOIN_BLOCK", 13, &[("block_id", 2)]);
    let got = net.take(b);
    let joined = one(&got, "CMD_JOIN_BLOCK");
    assert_eq!(
        (joined.num("rqid"), joined.text("result")),
        (Some(13), Some("NOERR"))
    );
    net.send(a, "CMD_GET_LOBBYLIST", 14, &[]);
    let got = net.take(a);
    let list = one(&got, "CMD_GET_LOBBYLIST");
    assert_eq!(
        list.list("lobby_list").expect("a list")[0].num("player_num"),
        Some(2)
    );
}

/// The room's owner leaving is taken out of the others' player list as any
/// member is, not only announced as an owner change.
#[test]
fn an_owner_who_leaves_is_taken_out_of_the_room_player_list() {
    let (mut net, a, b) = owned_room(9900);
    net.send(b, "CMD_REQWATCHL_ROOMPLAYERLIST_NTL", 12, &[]);
    net.take(b);
    net.send(a, "CMD_LEAVE_ROOM", 13, &[]);
    let got = net.take(b);
    let removed: Vec<i64> = got
        .iter()
        .filter(|m| {
            m.command() == Some("CMD_REQWATCHL_ROOMPLAYERLIST_NTL")
                && m.text("list_type") == Some("DEL")
        })
        .flat_map(|m| {
            m.list("roomplayer_list")
                .unwrap_or_default()
                .iter()
                .filter_map(|e| e.num("pid"))
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(removed, vec![9901]);
}
