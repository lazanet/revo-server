//! Lobbies, rooms and room chat for PES 2021 and PES 2017, several clients
//! through a real World, along the path the runtime takes: an encoded frame
//! parked, answered directly or routed, its side effect applied, and every
//! effect rendered for its recipient through the dispatcher's own copy of the
//! profile and decoded back from the wire.

use std::collections::HashMap;

use pes_era_keyvalue::account::AccountStore;
use pes_era_keyvalue::envelope::{self, BodyFormat};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config, Pes2021Profile};
use pes_proto::kv::KvValue;
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::parked::Parked;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::Effect;
use pes_world::ids::LobbyId;
use pes_world::{ConnId, LobbyConfig, World};

struct Net {
    title: Title,
    world: World,
    accounts: AccountStore,
    /// One profile per connection, as the server builds one per connection.
    links: HashMap<ConnId, Pes2021Profile>,
    /// The copy the runtime renders every World message through.
    render: Pes2021Profile,
    parked: HashMap<ConnId, Parked>,
    inbox: HashMap<ConnId, Vec<KvMessage>>,
    /// The Team Play relay every connection of this net is given.
    relay: pes_era_keyvalue::pes2021_menu::TeamPlayRelay,
}

fn cipher() -> LoginCipher {
    LoginCipher::pes2013().unwrap()
}

impl Net {
    fn new(title: Title) -> Self {
        let world = World::new((1..=2).map(|i| LobbyConfig {
            id: LobbyId(i),
            name: format!("Lobby {i}"),
            capacity: 100,
            max_rooms: 8,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title,
        }));
        let accounts = AccountStore::default();
        let render = profile(
            title,
            &Pes2021Config {
                accounts: accounts.clone(),
                ..Default::default()
            },
        );
        Self {
            title,
            world,
            accounts,
            links: HashMap::new(),
            render,
            parked: HashMap::new(),
            inbox: HashMap::new(),
            relay: Default::default(),
        }
    }

    /// A client that has logged in and picked its player, whose `pid` is the
    /// low 32 bits of its Steam id (observed).
    fn connect(&mut self, conn: ConnId, pid: i64, name: &str) {
        let steam = steam_for(self.title, pid);
        self.accounts.create_for(&steam.to_string(), name);
        let config = Pes2021Config {
            accounts: self.accounts.clone(),
            team_play_relay: self.relay.clone(),
            ..Default::default()
        };
        self.links.insert(conn, profile(self.title, &config));
        self.world.apply(pes_world::Command::Connected {
            conn,
            title: self.title,
        });
        let mut login = request("CMD_LOGIN", 1);
        login.set_text("username", &format!("{steam:x}"));
        self.send(conn, login);
        let mut select = request("CMD_SET_CURRENTPLAYER", 2);
        select.set_num("player_id", 1);
        self.send(conn, select);
        self.inbox.clear();
    }

    fn send(&mut self, conn: ConnId, message: KvMessage) {
        let frames = envelope::encode_frames_for(BodyFormat::of(self.title), &cipher(), &message);
        assert_eq!(frames.len(), 1);
        let packet = Packet {
            id: frames[0].0,
            count: 0,
            body: frames[0].1.clone(),
        };
        let link = &self.links[&conn];
        if let Some(park) = link.park(&packet) {
            self.parked
                .entry(conn)
                .or_default()
                .park(&park.command, park.correlation);
        }
        let mut direct = PacketBuf::new();
        let mut commands = Vec::new();
        if link.handle_directly(&packet, &mut direct) {
            let decoded: Vec<KvMessage> = direct
                .iter()
                .map(|(_, body)| decode(self.title, body))
                .collect();
            self.inbox.entry(conn).or_default().extend(decoded);
        } else if let Parsed::Command(command) = link.parse(conn, &packet) {
            commands.push(command);
        }
        commands.extend(link.side_effect(conn, &packet));
        for command in commands {
            self.apply(command);
        }
    }

    fn apply(&mut self, command: pes_world::Command) {
        {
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
                    let decoded: Vec<KvMessage> = out
                        .iter()
                        .map(|(_, body)| decode(self.title, body))
                        .collect();
                    self.inbox.entry(to).or_default().extend(decoded);
                }
            }
        }
    }

    fn take(&mut self, conn: ConnId) -> Vec<KvMessage> {
        self.inbox.remove(&conn).unwrap_or_default()
    }
}

fn decode(title: Title, body: &[u8]) -> KvMessage {
    let m = envelope::decode_body_for(BodyFormat::of(title), &cipher(), body)
        .expect("a frame this server wrote decodes");
    assert!(
        m.get(pes_era_keyvalue::service::ANSWERS).is_none(),
        "the request number's carrier reached the wire: {m:?}"
    );
    m
}

fn request(command: &str, rqid: i64) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command)
        .set_num(envelope::RQID, rqid)
        .set_text("svrtype", "MENU");
    m
}

fn named<'a>(messages: &'a [KvMessage], command: &str) -> Vec<&'a KvMessage> {
    messages
        .iter()
        .filter(|m| m.command() == Some(command))
        .collect()
}

fn one<'a>(messages: &'a [KvMessage], command: &str) -> &'a KvMessage {
    let found = named(messages, command);
    assert_eq!(found.len(), 1, "expected one {command}, got {messages:?}");
    found[0]
}

/// A Steam id for which `title`'s player id (`account::title_pid`) is `pid`.
fn steam_for(title: pes_proto::Title, pid: i64) -> u64 {
    let salt = pes_era_keyvalue::account::title_pid(title, "0").unwrap() as u64;
    0x0110_0001_0000_0000 | (pid as u64 ^ salt)
}

fn pids(list: &KvMessage) -> Vec<i64> {
    list.list("list_data")
        .unwrap_or_default()
        .iter()
        .filter_map(|e| e.num("pid"))
        .collect()
}

/// Three players, ids chosen per test so the process-wide views of parallel
/// tests never meet.
fn three(title: Title, base: u64) -> (Net, [ConnId; 3]) {
    let mut net = Net::new(title);
    let conns = [ConnId(base + 1), ConnId(base + 2), ConnId(base + 3)];
    for (conn, (pid, name)) in conns
        .iter()
        .zip([(101, "alice"), (102, "bob"), (103, "carol")])
    {
        net.connect(*conn, pid + base as i64, name);
    }
    for (i, conn) in conns.iter().enumerate() {
        let mut join = request("CMD_JOIN_LOBBY", 10 + i as i64);
        join.set_num("lobby_id", 1);
        net.send(*conn, join);
        let got = net.take(*conn);
        let reply = one(&got, "CMD_JOIN_LOBBY");
        assert_eq!(reply.text("result"), Some("NOERR"));
        assert_eq!(
            reply.num("rqid"),
            Some(10 + i as i64),
            "the join is answered under its own number"
        );
    }
    (net, conns)
}

#[test]
fn the_lobby_list_is_the_worlds() {
    let (mut net, [a, _, _]) = three(Title::Pes2021, 1000);
    net.send(a, request("CMD_GET_LOBBYLIST", 5));
    let got = net.take(a);
    let reply = one(&got, "CMD_GET_LOBBYLIST");
    assert_eq!(reply.num("rqid"), Some(5));
    assert_eq!(reply.num("lobby_list_num"), Some(2));
    let lobbies = reply.list("lobby_list").expect("a list");
    assert_eq!(lobbies[0].num("lobby_id"), Some(1));
    assert_eq!(lobbies[0].text("name"), Some("Lobby 1"));
    assert_eq!(
        lobbies[0].num("player_num"),
        Some(3),
        "the three who joined"
    );
    assert_eq!(lobbies[1].num("player_num"), Some(0));
    assert_eq!(lobbies[0].num("player_num_max"), Some(100));
}

#[test]
fn a_room_is_created_joined_chatted_in_left_and_closed() {
    for (title, base) in [(Title::Pes2021, 2000), (Title::Pes2017, 3000)] {
        room_lifecycle(title, base);
    }
}

fn room_lifecycle(title: Title, base: u64) {
    let (mut net, [a, b, c]) = three(title, base);
    let (pid_a, pid_b) = (101 + base as i64, 102 + base as i64);

    // Carol watches the room list: empty, as a reload.
    net.send(c, request("CMD_REQWATCHL_ROOMLIST", 20));
    let got = net.take(c);
    let list = one(&got, "CMD_REQWATCHL_ROOMLIST");
    // PES 2017's list merge has no RELOAD; see `list_for` in the module.
    let list_type = if title == Title::Pes2017 {
        "ADD"
    } else {
        "RELOAD"
    };
    assert_eq!(
        (
            list.num("rqid"),
            list.text("list_type"),
            list.num("list_num")
        ),
        (Some(20), Some(list_type), Some(0))
    );
    assert_eq!(list.text("list_key_name"), Some("room_id"));

    // Alice opens a room; carol's list gains it.
    let mut create = request("CMD_CREATEJOIN_ROOM", 30);
    create
        .set_text("name", "alice's room")
        .set_text("password", "")
        .set_num("max_players", 4);
    net.send(a, create);
    let got = net.take(a);
    let created = one(&got, "CMD_CREATEJOIN_ROOM");
    assert_eq!(
        (created.num("rqid"), created.text("result")),
        (Some(30), Some("NOERR"))
    );
    let room = created.num("room_id").expect("room_id");
    // PES 2017's client looks for its own pid in the room list before it
    // enters the match (VZLN127), and PES 2021's Friendly Match Lobby does the
    // same (VZLN_0002), so the creator is told its room.
    let own = got
        .iter()
        .find(|m| m.text("msg") == Some("CMD_REQWATCHL_ROOMLIST"))
        .expect("the creator is told its own room");
    assert_eq!(
        own.text("list_type"),
        Some(if title == Title::Pes2017 {
            "ADD"
        } else {
            "UPDATE"
        })
    );
    let entry = &own.list("list_data").unwrap()[0];
    assert_eq!(entry.num("room_id"), Some(room));
    let gamer = &entry.list("gamer").unwrap()[0];
    assert_eq!(
        (gamer.num("pid"), gamer.text("is_room_owner")),
        (Some(pid_a), Some("YES"))
    );
    let got = net.take(c);
    let update = one(&got, "CMD_REQWATCHL_ROOMLIST");
    assert_eq!(
        update.text("list_type"),
        Some(if title == Title::Pes2017 {
            "ADD"
        } else {
            "UPDATE"
        })
    );
    let entry = &update.list("list_data").unwrap()[0];
    assert_eq!(entry.num("room_id"), Some(room));
    assert_eq!(entry.text("name"), Some("alice's room"));
    assert_eq!(entry.num("gamer_num"), Some(1));
    assert_eq!(entry.text("is_passwd"), Some("NO"));
    assert_eq!(
        entry.record("owner_pname").and_then(|p| p.text("name")),
        Some("alice")
    );
    assert_eq!(
        entry.list("gamer").unwrap()[0].text("is_room_owner"),
        Some("YES")
    );

    // Bob joins: he is told who owns it and how to reach them, and both see
    // two members; carol sees the room fill.
    let mut join = request("CMD_JOIN_ROOM_NTL", 40);
    join.set_num("room_id", room).set_text("password", "");
    net.send(b, join);
    let got = net.take(b);
    let joined = one(&got, "CMD_JOIN_ROOM_NTL");
    assert_eq!(
        (joined.num("rqid"), joined.text("result")),
        (Some(40), Some("NOERR"))
    );
    let owner = joined.record("room_owner").expect("room_owner");
    assert_eq!(owner.num("pid"), Some(pid_a));
    assert_eq!(
        owner.record("pname").and_then(|p| p.text("name")),
        Some("alice")
    );
    assert!(owner.record("host_addr").is_some());
    assert_eq!(joined.text("room_stat"), Some("WAITING"));
    let members = one(&got, "CMD_REQWATCHL_ROOMPLAYERLIST_NTL");
    assert_eq!(
        (members.text("list_type"), members.text("list_key_name")),
        (Some(list_type), Some("pid"))
    );
    assert_eq!(pids(members), vec![pid_a, pid_b]);
    let got = net.take(a);
    let members = one(&got, "CMD_REQWATCHL_ROOMPLAYERLIST_NTL");
    assert_eq!(pids(members), vec![pid_a, pid_b]);
    assert_eq!(
        members.list("list_data").unwrap()[0].text("is_owner"),
        Some("YES")
    );
    let got = net.take(c);
    assert_eq!(
        one(&got, "CMD_REQWATCHL_ROOMLIST")
            .list("list_data")
            .unwrap()[0]
            .num("gamer_num"),
        Some(2)
    );

    // Bob chats: the room hears it, carol in the lobby does not.
    let mut chat = request("CMD_SEND_TEXTCHAT", 50);
    chat.set_text("channel", "ROOM")
        .set_text("statement", "hi")
        .set_text("list_flg", "CHAT_SEND");
    net.send(b, chat);
    let got = net.take(b);
    assert_eq!(one(&got, "CMD_SEND_TEXTCHAT").num("rqid"), Some(50));
    for got in [got, net.take(a)] {
        let line = one(&got, "CMD_WATCH_TEXTCHAT");
        assert_eq!(line.text("result"), Some("NOERR"));
        assert_eq!(
            (
                line.num("from_pid"),
                line.text("name"),
                line.text("statement")
            ),
            (Some(pid_b), Some("bob"), Some("hi"))
        );
        assert_eq!(line.text("channel"), Some("ROOM"));
    }
    assert!(named(&net.take(c), "CMD_WATCH_TEXTCHAT").is_empty());

    // Bob enters the match: he is answered, and alice sees who has entered.
    let mut entry = request("CMD_ENTRY_GAME", 60);
    entry.set_text("entry", "TRUE").set_text("side", "AWAY");
    net.send(b, entry);
    let got = net.take(b);
    let entered = one(&got, "CMD_ENTRY_GAME");
    assert_eq!(
        (
            entered.num("rqid"),
            entered.text("entryflag"),
            entered.num("gameNum")
        ),
        (Some(60), Some("TRUE"), Some(0))
    );
    let got = net.take(a);
    let watch = one(&got, "CMD_WATCH_ENTRY_GAME");
    assert_eq!(watch.num("entry_count"), Some(1));
    assert_eq!(watch.list("entrygame").unwrap()[0].num("pid"), Some(pid_b));
    net.send(a, request("CMD_GET_ENTRY_GAME", 61));
    let got = net.take(a);
    let asked = one(&got, "CMD_GET_ENTRY_GAME");
    assert_eq!(
        (asked.num("rqid"), asked.num("entry_count")),
        (Some(61), Some(1))
    );

    // Alice leaves: bob now owns the room and is told so, on PES 2017 as
    // the appointment its client takes the room over on.
    net.send(a, request("CMD_LEAVE_ROOM", 70));
    let got = net.take(a);
    assert_eq!(one(&got, "CMD_LEAVE_ROOM").text("result"), Some("NOERR"));
    let got = net.take(b);
    let state = one(&got, "CMD_WATCH_ROOMSTATE");
    let event = if title == Title::Pes2017 {
        "AppointOwner"
    } else {
        "OwnerChanged"
    };
    assert_eq!(
        (state.text("event"), state.num("owner_pid")),
        (Some(event), Some(pid_b))
    );
    let members = named(&got, "CMD_REQWATCHL_ROOMPLAYERLIST_NTL");
    // Both titles' clients hold members by now: PES 2017's cache keeps what it
    // is not told to drop, and PES 2021's `RELOAD` throws (an uncaught
    // `std::out_of_range`) when the client already holds a member keyed by pid.
    assert_eq!(members.len(), 2, "{members:?}");
    assert_eq!(
        (members[0].text("list_type"), pids(members[0])),
        (Some("DEL"), vec![pid_a])
    );
    assert_eq!(members[0].num("rqid"), Some(0));
    assert_eq!(
        (members[1].text("list_type"), pids(members[1])),
        (Some("ADD"), vec![pid_b])
    );
    let got = net.take(c);
    let emptier = &one(&got, "CMD_REQWATCHL_ROOMLIST")
        .list("list_data")
        .unwrap()[0];
    assert_eq!(emptier.num("gamer_num"), Some(1));
    assert_eq!(
        emptier.record("owner_pname").and_then(|p| p.text("name")),
        Some("bob")
    );

    // Bob locks it; carol cannot get in without the password.
    let mut option = request("CMD_SET_ROOM_OPTION", 80);
    option
        .set_num("pid", pid_b)
        .set_text("name", "bob's room")
        .set_text("password", "pw");
    net.send(b, option);
    let got = net.take(b);
    assert_eq!(one(&got, "CMD_SET_ROOM_OPTION").num("rqid"), Some(80));
    let got = net.take(c);
    let listed = &one(&got, "CMD_REQWATCHL_ROOMLIST")
        .list("list_data")
        .unwrap()[0];
    assert_eq!(
        (listed.text("name"), listed.text("is_passwd")),
        (Some("bob's room"), Some("YES"))
    );
    let mut wrong = request("CMD_JOIN_ROOM_NTL", 90);
    wrong.set_num("room_id", room).set_text("password", "nope");
    net.send(c, wrong);
    let got = net.take(c);
    let refused = one(&got, "CMD_JOIN_ROOM_NTL");
    assert_eq!(
        (refused.num("rqid"), refused.text("result")),
        (Some(90), Some("ERR_PASSWDINCORRECT"))
    );
    let mut missing = request("CMD_JOIN_ROOM_NTL", 91);
    missing.set_num("room_id", 999);
    net.send(c, missing);
    assert_eq!(
        one(&net.take(c), "CMD_JOIN_ROOM_NTL").text("result"),
        Some("ERR_ROOMNOTFOUND")
    );

    // The last one out closes it, and the list loses it by its key.
    net.send(b, request("CMD_LEAVE_ROOM", 100));
    let got = net.take(c);
    let gone = one(&got, "CMD_REQWATCHL_ROOMLIST");
    assert_eq!(gone.text("list_type"), Some("DEL"));
    assert_eq!(
        gone.list("list_data").unwrap()[0].num("room_id"),
        Some(room)
    );

    net.send(c, request("CMD_LEAVE_LOBBY", 110));
    let got = net.take(c);
    assert_eq!(one(&got, "CMD_LEAVE_LOBBY").num("rqid"), Some(110));
}

#[test]
fn a_chat_line_can_be_kept_from_a_player() {
    let (mut net, [a, b, c]) = three(Title::Pes2021, 4000);
    let mut create = request("CMD_CREATEJOIN_ROOM", 30);
    create.set_text("name", "r");
    net.send(a, create);
    let room = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .unwrap();
    for conn in [b, c] {
        let mut join = request("CMD_JOIN_ROOM_NTL", 40);
        join.set_num("room_id", room);
        net.send(conn, join);
    }
    net.take(a);
    net.take(b);
    net.take(c);
    let mut chat = request("CMD_SEND_TEXTCHAT", 50);
    chat.set_text("statement", "not for carol")
        .set_text("list_flg", "CHAT_BAN");
    chat.set_array("list_pid", vec![KvValue::Number(103 + 4000)]);
    net.send(a, chat);
    assert_eq!(named(&net.take(b), "CMD_WATCH_TEXTCHAT").len(), 1);
    assert!(named(&net.take(c), "CMD_WATCH_TEXTCHAT").is_empty());
}

#[test]
fn a_guest_is_shown_in_the_member_list() {
    let (mut net, [a, b, _]) = three(Title::Pes2021, 5000);
    let mut create = request("CMD_CREATEJOIN_ROOM", 30);
    create.set_text("name", "r");
    net.send(a, create);
    let room = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .unwrap();
    let mut join = request("CMD_JOIN_ROOM_NTL", 40);
    join.set_num("room_id", room);
    net.send(b, join);
    net.take(a);
    net.take(b);

    let mut pname = KvMessage::new();
    pname.set_text("name", "sofa");
    let mut info = KvMessage::new();
    info.set_record("pname", pname)
        .set_text("is_platform_guest", "NO");
    let mut guest = request("CMD_SET_GUEST", 60);
    guest
        .set_text("has_guestplayer", "YES")
        .set_record("guest_info", info);
    net.send(b, guest);
    let got = net.take(b);
    assert_eq!(one(&got, "CMD_SET_GUEST").num("rqid"), Some(60));
    let got = net.take(a);
    let members = one(&got, "CMD_REQWATCHL_ROOMPLAYERLIST_NTL");
    let bob = members
        .list("list_data")
        .unwrap()
        .iter()
        .find(|e| e.num("pid") == Some(5102))
        .expect("bob");
    assert_eq!(bob.text("has_guest"), Some("YES"));
    assert_eq!(
        bob.record("guest_info")
            .and_then(|g| g.record("pname"))
            .and_then(|p| p.text("name")),
        Some("sofa")
    );
}

/// A player a quick match placed in a lobby can still open the lobby screen
/// and pick another.
#[test]
fn a_player_placed_by_a_search_can_still_pick_a_lobby() {
    let mut net = Net::new(Title::Pes2021);
    let a = ConnId(6001);
    net.connect(a, 6101, "alice");
    net.send(a, request("CMD_START_MATCHING", 3));
    net.send(a, request("CMD_CANCEL_MATCHING", 4));
    net.take(a);
    let mut join = request("CMD_JOIN_LOBBY", 5);
    join.set_num("lobby_id", 2);
    net.send(a, join);
    let got = net.take(a);
    assert_eq!(one(&got, "CMD_JOIN_LOBBY").text("result"), Some("NOERR"));
}

/// The quick match flow reads none of the room pushes, and a room a pairing
/// made must not start sending them.
#[test]
fn a_quick_match_room_sends_no_lobby_room_traffic() {
    let mut net = Net::new(Title::Pes2021);
    let (a, b) = (ConnId(7001), ConnId(7002));
    net.connect(a, 7101, "alice");
    net.connect(b, 7102, "bob");
    for conn in [a, b] {
        net.send(conn, request("CMD_START_MATCHING", 3));
    }
    for conn in [a, b] {
        let got = net.take(conn);
        assert_eq!(
            named(&got, "CMD_WATCH_MATCHING").len(),
            1,
            "{conn:?} was paired: {got:?}"
        );
        let mut accepted = request("CMD_SEND_MATCHING_RESULT", 4);
        accepted.set_text("error_code", "");
        net.send(conn, accepted);
    }
    for conn in [a, b] {
        let got = net.take(conn);
        for command in [
            "CMD_REQWATCHL_ROOMPLAYERLIST_NTL",
            "CMD_WATCH_ENTRY_GAME",
            "CMD_CREATEJOIN_ROOM",
            "CMD_JOIN_ROOM_NTL",
            "CMD_WATCH_ROOMSTATE",
        ] {
            assert!(
                named(&got, command).is_empty(),
                "{conn:?} got {command}: {got:?}"
            );
        }
    }
    // Asked, the member list is still answered.
    net.send(a, request("CMD_REQWATCHL_ROOMPLAYERLIST_NTL", 9));
    let got = net.take(a);
    let members = one(&got, "CMD_REQWATCHL_ROOMPLAYERLIST_NTL");
    assert_eq!(
        (members.num("rqid"), pids(members)),
        (Some(9), vec![7101, 7102])
    );
}

/// Asked about a room it is not in, or a lobby it has not joined, a client is
/// told the state it is in rather than refused.
#[test]
fn questions_about_nothing_are_answered_with_nothing() {
    let mut net = Net::new(Title::Pes2021);
    let a = ConnId(8001);
    net.connect(a, 8101, "alice");
    net.send(a, request("CMD_REQWATCHL_ROOMPLAYERLIST_NTL", 3));
    let got = net.take(a);
    let members = one(&got, "CMD_REQWATCHL_ROOMPLAYERLIST_NTL");
    assert_eq!(
        (
            members.num("rqid"),
            members.text("result"),
            members.num("list_num")
        ),
        (Some(3), Some("NOERR"), Some(0))
    );
    net.send(a, request("CMD_GET_ENTRY_GAME", 4));
    let got = net.take(a);
    assert_eq!(one(&got, "CMD_GET_ENTRY_GAME").num("entry_count"), Some(0));
    net.send(a, request("CMD_LEAVE_LOBBY", 5));
    let got = net.take(a);
    assert_eq!(one(&got, "CMD_LEAVE_LOBBY").text("result"), Some("NOERR"));
    net.send(a, request("CMD_SEND_TEXTCHAT", 6));
    let got = net.take(a);
    let refused = one(&got, "CMD_SEND_TEXTCHAT");
    assert_eq!(
        (refused.num("rqid"), refused.text("result")),
        (Some(6), Some("ERR_REFUSED"))
    );
}

/// The owner's CMD_SET_GAMEMEMBER moves a PES 2017 lobby room to setting up,
/// and every member, the owner included, is told with StateChanged: nothing
/// else moves the room screen on.
#[test]
fn the_owner_starting_moves_every_member_to_setup() {
    let (mut net, [a, b, _]) = three(Title::Pes2017, 9000);
    let mut create = request("CMD_CREATEJOIN_ROOM", 30);
    create
        .set_text("name", "r")
        .set_text("password", "")
        .set_num("max_players", 2);
    net.send(a, create);
    let room = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .expect("room_id");
    let mut join = request("CMD_JOIN_ROOM_NTL", 31);
    join.set_num("room_id", room);
    net.send(b, join);
    net.take(a);
    net.take(b);
    net.send(a, request("CMD_SET_GAMEMEMBER", 32));
    for conn in [a, b] {
        let got = net.take(conn);
        let state = one(&got, "CMD_WATCH_ROOMSTATE");
        assert_eq!(
            (state.text("event"), state.text("state")),
            (Some("StateChanged"), Some("SETENV")),
            "{conn:?}"
        );
    }
    // Only the owner starts a room.
    net.send(b, request("CMD_SET_GAMEMEMBER", 33));
    assert!(named(&net.take(a), "CMD_WATCH_ROOMSTATE").is_empty());
}

/// When a PES 2017 room's owner leaves, the player who now owns it is
/// appointed, with the room's password, and the rest are told who owns it.
#[test]
fn the_new_owner_is_appointed_with_the_password() {
    let (mut net, [a, b, c]) = three(Title::Pes2017, 10000);
    let mut create = request("CMD_CREATEJOIN_ROOM", 30);
    create
        .set_text("name", "r")
        .set_text("password", "pw")
        .set_num("max_players", 4);
    net.send(a, create);
    let room = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .expect("room_id");
    for (conn, rqid) in [(b, 31), (c, 32)] {
        let mut join = request("CMD_JOIN_ROOM_NTL", rqid);
        join.set_num("room_id", room).set_text("password", "pw");
        net.send(conn, join);
    }
    net.take(b);
    net.take(c);
    net.send(a, request("CMD_LEAVE_ROOM", 33));
    let got = net.take(b);
    let appointed = one(&got, "CMD_WATCH_ROOMSTATE");
    assert_eq!(
        (appointed.text("event"), appointed.text("password")),
        (Some("AppointOwner"), Some("pw"))
    );
    let got = net.take(c);
    let told = one(&got, "CMD_WATCH_ROOMSTATE");
    assert_eq!(
        (told.text("event"), told.num("owner_pid")),
        (Some("OwnerChanged"), Some(10102))
    );
}

#[test]
fn pes2017_member_list_is_add_never_reload() {
    // The retail PES 2017 merge keeps an element only for ADD and UPDATE: a
    // RELOAD list reached its typed decoder empty (OBSERVED, VZLN127).
    let (mut net, [a, _, _]) = three(Title::Pes2017, 20000);
    let mut create = request("CMD_CREATEJOIN_ROOM", 30);
    create
        .set_text("name", "r")
        .set_text("password", "")
        .set_num("max_players", 4);
    net.send(a, create);
    net.take(a);
    net.send(a, request("CMD_REQWATCHL_ROOMPLAYERLIST_NTL", 57));
    let got = net.take(a);
    let members = one(&got, "CMD_REQWATCHL_ROOMPLAYERLIST_NTL");
    assert_eq!(
        (
            members.num("rqid"),
            members.text("list_type"),
            members.num("list_num")
        ),
        (Some(57), Some("ADD"), Some(1))
    );
    assert_eq!(pids(members), vec![20101]);
    assert_eq!(members.text("list_key_name"), Some("pid"));
}

/// A guest asks for a room's members, naming it, before joining: answered
/// empty, the client shows "Unable to obtain relevant data" (OBSERVED on PES
/// 2017, and on PES 2021 2026-10-13).
fn a_room_s_members_are_listed_to_a_player_previewing_it(title: Title, base: u64) {
    let (mut net, [a, b, _]) = three(title, base);
    let mut create = request("CMD_CREATEJOIN_ROOM", 30);
    create
        .set_text("name", "r")
        .set_text("password", "")
        .set_num("max_players", 4);
    net.send(a, create);
    let room = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .expect("room id");
    net.take(b);
    let mut preview = request("CMD_REQWATCHL_ROOMPLAYERLIST_NTL", 84);
    preview.set_num("room_id", room);
    net.send(b, preview);
    let got = net.take(b);
    let members = one(&got, "CMD_REQWATCHL_ROOMPLAYERLIST_NTL");
    assert_eq!(
        (members.num("rqid"), members.num("list_num")),
        (Some(84), Some(1))
    );
    assert_eq!(pids(members), vec![base as i64 + 101]);
}

#[test]
fn pes2017_a_room_s_members_are_listed_to_a_player_previewing_it() {
    a_room_s_members_are_listed_to_a_player_previewing_it(Title::Pes2017, 21000);
}

#[test]
fn pes2021_a_room_s_members_are_listed_to_a_player_previewing_it() {
    a_room_s_members_are_listed_to_a_player_previewing_it(Title::Pes2021, 22000);
}

#[test]
fn pes2021_a_second_room_s_member_list_starts_afresh() {
    // A creator that left one room and created another was sent a DEL for
    // the first room's guest and an ADD list, and left with VZLN_0002
    // (OBSERVED); the first room's RELOAD worked.
    let (mut net, [a, b, _]) = three(Title::Pes2021, 23000);
    let create = |rqid| {
        let mut create = request("CMD_CREATEJOIN_ROOM", rqid);
        create
            .set_text("name", "r")
            .set_text("password", "")
            .set_num("max_players", 2);
        create
    };
    net.send(a, create(30));
    let room = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .expect("room id");
    let mut join = request("CMD_JOIN_ROOM_NTL", 40);
    join.set_num("room_id", room).set_text("password", "");
    net.send(b, join);
    net.take(b);
    net.take(a);
    let mut members = request("CMD_REQWATCHL_ROOMPLAYERLIST_NTL", 41);
    members.set_num("room_id", room);
    net.send(a, members);
    net.take(a);
    net.send(b, request("CMD_LEAVE_ROOM", 50));
    net.send(a, request("CMD_LEAVE_ROOM", 51));
    net.take(a);
    net.take(b);

    net.send(a, create(60));
    let second = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .expect("room id");
    let mut members = request("CMD_REQWATCHL_ROOMPLAYERLIST_NTL", 61);
    members.set_num("room_id", second);
    net.send(a, members);
    let got = net.take(a);
    let lists = named(&got, "CMD_REQWATCHL_ROOMPLAYERLIST_NTL");
    assert!(
        lists.iter().all(|m| m.text("list_type") != Some("DEL")),
        "no stale removal: {lists:?}"
    );
    let reply = one(&got, "CMD_REQWATCHL_ROOMPLAYERLIST_NTL");
    assert_eq!(
        (reply.num("rqid"), reply.text("list_type")),
        (Some(61), Some("RELOAD"))
    );
    assert_eq!(pids(reply), vec![23101]);
}

/// PES 2015 and PES 2016 (PES 2017's handlers on their own wire): a room that
/// played a match is still the room afterwards, with both members, listed to
/// the lobby (OBSERVED 2026-10-24 on PES 2016: the room was deleted at the
/// result and both clients stayed in an empty one).
#[test]
fn a_pes2016_room_survives_its_match() {
    let (mut net, [a, b, c]) = three(Title::Pes2016, 9400);
    let mut create = request("CMD_CREATEJOIN_ROOM", 30);
    create
        .set_text("name", "r")
        .set_text("password", "")
        .set_num("max_players", 2);
    net.send(a, create);
    let room = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .expect("room_id");
    let mut join = request("CMD_JOIN_ROOM_NTL", 31);
    join.set_num("room_id", room);
    net.send(b, join);
    for (conn, rqid) in [(a, 32), (b, 33)] {
        let mut entry = request("CMD_ENTRY_GAME", rqid);
        entry.set_text("entry", "TRUE");
        net.send(conn, entry);
    }
    net.send(a, request("CMD_SET_GAMEMEMBER", 34));
    let mut env = request("CMD_SET_GAMEMEMBERENV", 35);
    let side = |pid: i64, side: &str| {
        let mut e = KvMessage::new();
        e.set_num("pid", pid).set_text("side", side);
        e
    };
    env.set_list(
        "envlist",
        vec![side(101 + 9400, "HOME"), side(102 + 9400, "AWAY")],
    );
    net.send(a, env);
    let mut phase = request("CMD_CHANGE_GAMEPHASE", 36);
    phase.set_text("phase", "1ST");
    net.send(a, phase);
    let mut phase = request("CMD_CHANGE_GAMEPHASE", 37);
    phase.set_text("phase", "END");
    net.send(a, phase);
    for conn in [a, b] {
        let mut result = request("CMD_SEND_GAME_RESULT", 40);
        result
            .set_num("home_team_id", 1)
            .set_num("away_team_id", 2)
            .set_num("home_score", 0)
            .set_num("away_score", 0);
        net.send(conn, result);
    }
    // Both clients read the room list when they come back to the room screen,
    // which fills the header from their own room's entry: the room is in it
    // while the result is pending, and so afterwards.
    let own_room = |net: &mut Net, conn: ConnId, rqid: i64| -> Vec<i64> {
        net.take(conn);
        net.send(conn, request("CMD_REQWATCHL_ROOMLIST", rqid));
        net.take(conn)
            .iter()
            .filter(|m| {
                m.command() == Some("CMD_REQWATCHL_ROOMLIST") && m.text("list_type") != Some("DEL")
            })
            .flat_map(|m| m.list("list_data").unwrap_or_default())
            .filter_map(|e| e.num("room_id"))
            .collect()
    };
    for (conn, rqid) in [(a, 50), (b, 51)] {
        assert_eq!(
            own_room(&mut net, conn, rqid),
            vec![room],
            "{conn:?} at the result"
        );
    }
    for (conn, rqid) in [(b, 60), (a, 61)] {
        net.send(conn, request("CMD_LEAVE_GAME", rqid));
    }
    // OBSERVED: this client's last post-match request is CMD_LEAVE_GAME; it
    // never asks CMD_GET_ENTRY_GAME. The room still waits again.
    let states = |net: &mut Net, conn: ConnId| -> Vec<String> {
        net.take(conn)
            .iter()
            .filter(|m| m.command() == Some("CMD_WATCH_ROOMSTATE"))
            .filter_map(|m| m.text("state").map(String::from))
            .collect()
    };
    for conn in [a, b] {
        assert!(!states(&mut net, conn).contains(&"WAITING".to_string()));
    }
    for t in [1_000, 1_001, 1_010] {
        net.world.set_now(t);
        net.apply(pes_world::Command::Tick);
    }
    for conn in [a, b] {
        assert_eq!(states(&mut net, conn), vec!["WAITING"], "{conn:?}");
    }
    for (conn, rqid) in [(a, 52), (b, 53), (c, 54)] {
        assert_eq!(
            own_room(&mut net, conn, rqid),
            vec![room],
            "{conn:?} once the room waits"
        );
    }
    let got = {
        net.send(a, request("CMD_REQWATCHL_ROOMPLAYERLIST_NTL", 55));
        net.take(a)
    };
    assert!(
        got.iter()
            .any(|m| m.command() == Some("CMD_REQWATCHL_ROOMPLAYERLIST_NTL")),
        "{got:?}"
    );
}

fn lobby_list_for(net: &mut Net, conn: ConnId, kind: &str, rqid: i64) {
    let mut ask = request("CMD_GET_LOBBYLIST", rqid);
    ask.set_text("lobby_type", kind).set_text("lang", "EN");
    net.send(conn, ask);
    net.take(conn);
}

fn create_room(net: &mut Net, conn: ConnId, name: &str, match_type: &str, seats: i64) -> i64 {
    let mut create = request("CMD_CREATEJOIN_ROOM", 30);
    create
        .set_text("name", name)
        .set_text("password", "")
        .set_text("match_type", match_type)
        .set_num("max_players", seats);
    net.send(conn, create);
    one(&net.take(conn), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .expect("room_id")
}

fn listed_rooms(net: &mut Net, conn: ConnId, rqid: i64) -> Vec<KvMessage> {
    net.send(conn, request("CMD_REQWATCHL_ROOMLIST", rqid));
    net.take(conn)
        .iter()
        .filter(|m| {
            m.command() == Some("CMD_REQWATCHL_ROOMLIST") && m.text("list_type") != Some("DEL")
        })
        .flat_map(|m| m.list("list_data").unwrap_or_default().to_vec())
        .collect()
}

/// READ: PES 2014, 2015 and 2016 name the lobby they list for in
/// `CMD_GET_LOBBYLIST`'s `lobby_type`, and the Team Play Lobby's is `MULTI`
/// (`pes2021_rooms::MULTI`). A room made as `MULTI` is listed there and in no
/// other lobby, and the other rooms are not listed there.
fn team_play_rooms_are_kept_apart(title: Title, base: u64) {
    let (mut net, [a, b, c]) = three(title, base);
    lobby_list_for(&mut net, a, "MULTI", 20);
    lobby_list_for(&mut net, b, "FREE", 21);
    lobby_list_for(&mut net, c, "MULTI", 22);

    let team = create_room(&mut net, a, "team", "MULTI", 4);
    // The Friendly Match Lobby viewer is told nothing of it; the Team Play
    // Lobby viewer is, with what its creator asked for.
    assert!(
        named(&net.take(b), "CMD_REQWATCHL_ROOMLIST").is_empty(),
        "a Team Play room reached a Friendly Match Lobby client"
    );
    let told = net.take(c);
    let entry = &one(&told, "CMD_REQWATCHL_ROOMLIST")
        .list("list_data")
        .expect("list_data")[0];
    assert_eq!(entry.num("room_id"), Some(team));
    assert_eq!(entry.text("match_type"), Some("MULTI"));
    assert_eq!(entry.num("max_players"), Some(4));

    let friendly = create_room(&mut net, b, "friendly", "OC_FREE", 2);
    assert!(
        named(&net.take(c), "CMD_REQWATCHL_ROOMLIST").is_empty(),
        "a Friendly Match Lobby room reached a Team Play Lobby client"
    );
    net.take(a);
    let seen = |rooms: &[KvMessage]| -> Vec<i64> {
        rooms.iter().filter_map(|r| r.num("room_id")).collect()
    };
    assert_eq!(seen(&listed_rooms(&mut net, c, 60)), vec![team]);
    assert_eq!(seen(&listed_rooms(&mut net, b, 61)), vec![friendly]);
    // The creator of a room always has it in its own list, whatever lobby
    // it last asked about.
    assert!(seen(&listed_rooms(&mut net, a, 62)).contains(&team));
}

#[test]
fn pes2015_team_play_rooms_are_kept_apart_from_friendly_rooms() {
    team_play_rooms_are_kept_apart(Title::Pes2015, 9500);
}

#[test]
fn pes2016_team_play_rooms_are_kept_apart_from_friendly_rooms() {
    team_play_rooms_are_kept_apart(Title::Pes2016, 9600);
}

/// A room made for two takes two: the creator's `max_players` is the room's
/// seats, for the titles whose list reads it back.
#[test]
fn a_room_made_for_two_refuses_a_third() {
    let (mut net, [a, b, c]) = three(Title::Pes2016, 9800);
    let room = create_room(&mut net, a, "two", "OC_FREE", 2);
    for (conn, rqid) in [(b, 40), (c, 41)] {
        let mut join = request("CMD_JOIN_ROOM_NTL", rqid);
        join.set_num("room_id", room);
        net.send(conn, join);
    }
    assert_eq!(
        one(&net.take(b), "CMD_JOIN_ROOM_NTL").text("result"),
        Some("NOERR")
    );
    assert_ne!(
        one(&net.take(c), "CMD_JOIN_ROOM_NTL").text("result"),
        Some("NOERR"),
        "the third player was seated in a room made for two"
    );
}

/// PES 2014 to PES 2016 offer the Team Play relay to a room made in the Team
/// Play Lobby and answer a Friendly Match Lobby room peer to peer, which is how
/// the latter was observed to play. READ: the PES 2015 and PES 2016 images hold
/// PES 2017's client-server session layers and key exchange; PES 2014's holds
/// the older DLCP layer of the same stack (`docs/konami-game-relay.md`).
fn the_relay_is_for_team_play_rooms_only(title: Title, base: u64) {
    let mut net = Net::new(title);
    net.relay = pes_era_keyvalue::pes2021_menu::TeamPlayRelay::new(std::sync::Arc::new(|_, _| {
        Some(("192.0.2.9".to_string(), 4100))
    }));
    let conns = [ConnId(base + 1), ConnId(base + 2)];
    for (i, conn) in conns.iter().enumerate() {
        net.connect(*conn, 101 + i as i64 + base as i64, &format!("p{i}"));
        let mut join = request("CMD_JOIN_LOBBY", 10);
        join.set_num("lobby_id", 1);
        net.send(*conn, join);
        net.take(*conn);
    }
    let [a, b] = conns;
    lobby_list_for(&mut net, a, "MULTI", 20);
    lobby_list_for(&mut net, b, "FREE", 21);
    create_room(&mut net, a, "team", "MULTI", 4);
    create_room(&mut net, b, "friendly", "OC_FREE", 2);
    for (conn, kind, relayed) in [(a, "team", true), (b, "friendly", false)] {
        net.send(conn, request("CMD_GET_GAMERELAY", 70));
        let got = net.take(conn);
        let reply = one(&got, "CMD_GET_GAMERELAY");
        assert_eq!(
            reply.text("game_sycom"),
            Some(if relayed { "SC" } else { "P2P" }),
            "{kind} room: {reply:?}"
        );
        if relayed {
            let record = reply.record("gamerelay").expect("gamerelay record");
            assert_eq!(record.text("ip_addr"), Some("192.0.2.9"));
            assert_eq!(record.num("port"), Some(4100));
        }
    }
}

#[test]
fn pes2014_gives_the_relay_to_team_play_rooms_only() {
    the_relay_is_for_team_play_rooms_only(Title::Pes2014, 10_100);
}

#[test]
fn pes2015_gives_the_relay_to_team_play_rooms_only() {
    the_relay_is_for_team_play_rooms_only(Title::Pes2015, 9900);
}

#[test]
fn pes2016_gives_the_relay_to_team_play_rooms_only() {
    the_relay_is_for_team_play_rooms_only(Title::Pes2016, 10_000);
}

/// READ (PES 2021, `docs/pes2021-matching-sequence.md`): after a failed
/// pairing the client leaves the room and searches again from status 0; its
/// searching wait ends only on a `CMD_WATCH_MATCHING` `CANCEL` push, so the
/// second search's cancel must be answered with that push too.
#[test]
fn a_cancel_after_a_retried_search_gets_the_cancel_push() {
    let mut net = Net::new(Title::Pes2021);
    let (a, b) = (ConnId(7201), ConnId(7202));
    net.connect(a, 7301, "alice");
    net.connect(b, 7302, "bob");
    for conn in [a, b] {
        net.send(conn, request("CMD_START_MATCHING", 3));
    }
    for conn in [a, b] {
        let got = net.take(conn);
        assert_eq!(named(&got, "CMD_WATCH_MATCHING").len(), 1, "{got:?}");
        let mut failed = request("CMD_SEND_MATCHING_RESULT", 4);
        failed.set_text("error_code", "EYRH1050");
        net.send(conn, failed);
    }
    net.take(a);
    net.take(b);
    // The retry: leave the room, search again, then cancel.
    net.send(a, request("CMD_LEAVE_ROOM", 5));
    net.send(a, request("CMD_START_MATCHING", 6));
    net.take(a);
    net.send(a, request("CMD_CANCEL_MATCHING", 7));
    let got = net.take(a);
    assert_eq!(
        one(&got, "CMD_CANCEL_MATCHING").text("result"),
        Some("NOERR")
    );
    let push = one(&got, "CMD_WATCH_MATCHING");
    assert_eq!(push.text("matching_state"), Some("CANCEL"));
}

/// READ (PES 2021, `TaskWatchOtherMatchList` at `0x1413a1eb0`): "Y Other
/// Scores" in the room list asks `CMD_REQWATCHL_BLOCK_MATCH_LIST`, waits for
/// the list, and shows a "no list" dialog when it is empty. The entry shape is
/// the decoder's at `0x141d62ff0`.
#[test]
fn pes2021_lists_the_matches_under_way_for_other_scores() {
    let (mut net, [a, b, c]) = three(Title::Pes2021, 62_000);
    let mut ask = request("CMD_REQWATCHL_BLOCK_MATCH_LIST", 7);
    ask.set_num("pid", 1);
    net.send(c, ask.clone());
    let got = net.take(c);
    let empty = one(&got, "CMD_REQWATCHL_BLOCK_MATCH_LIST");
    assert_eq!(empty.num("rqid"), Some(7));
    assert_eq!(empty.num("list_num"), Some(0));

    let mut create = request("CMD_CREATEJOIN_ROOM", 30);
    create.set_text("name", "r");
    net.send(a, create);
    let room = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .unwrap();
    let mut join = request("CMD_JOIN_ROOM_NTL", 31);
    join.set_num("room_id", room);
    net.send(b, join);
    net.take(a);
    net.take(b);
    let (pid_a, pid_b) = (101 + 62_000, 102 + 62_000);
    let entry = |pid: i64, side: &str| {
        let mut e = KvMessage::new();
        e.set_num("pid", pid)
            .set_text("side", side)
            .set_text("sideLeader", "NO");
        e
    };
    net.send(a, request("CMD_SET_GAMEMEMBER", 32));
    let mut env = request("CMD_SET_GAMEMEMBERENV", 40);
    env.set_num("list_num", 2)
        .set_list("envlist", vec![entry(pid_a, "HOME"), entry(pid_b, "AWAY")]);
    net.send(a, env);
    let mut team = request("CMD_SET_GAMETEAM", 41);
    team.set_num("home_team_id", 174)
        .set_num("away_team_id", 175);
    net.send(a, team);
    let mut phase = request("CMD_CHANGE_GAMEPHASE", 42);
    phase.set_text("phase", "1ST").set_num("gtimer", 0);
    net.send(a, phase);
    for conn in [a, b, c] {
        net.take(conn);
    }
    net.send(c, ask);
    let got = net.take(c);
    let list = one(&got, "CMD_REQWATCHL_BLOCK_MATCH_LIST");
    assert_eq!(list.num("list_num"), Some(1), "{list:?}");
    let e = &list.list("list_data").expect("list_data")[0];
    assert_eq!(e.text("room_name"), Some("r"));
    assert_eq!(
        e.text("match_id").map(str::to_string),
        Some(room.to_string())
    );
    let home = e.record("home").expect("home");
    assert_eq!(
        home.record("pname").and_then(|p| p.text("name")),
        Some("alice")
    );
    assert_eq!(home.num("team_id"), Some(174));
    assert!(home.record("score").is_some(), "score is one record");
}
