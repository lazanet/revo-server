//! PES 2021 co-op through the real handler chain and a real World, along the
//! path the runtime takes: an encoded frame parked, answered directly or
//! routed, its side effect applied, and every effect rendered for its
//! recipient through the dispatcher's own copy of the profile and decoded back
//! from the wire.

use std::collections::HashMap;

use pes_era_keyvalue::account::AccountStore;
use pes_era_keyvalue::envelope::{self, BodyFormat};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config, Pes2021Profile};
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::parked::Parked;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::Effect;
use pes_world::ids::LobbyId;
use pes_world::{ConnId, LobbyConfig, World};

/// One group: its count and each member's (pid, guest_kind, side, is_owner).
type Group = (i64, Vec<(i64, String, String, String)>);

struct Net {
    world: World,
    accounts: AccountStore,
    /// One profile per connection, as the server builds one per connection.
    links: HashMap<ConnId, Pes2021Profile>,
    /// The copy the runtime renders every World message through.
    render: Pes2021Profile,
    parked: HashMap<ConnId, Parked>,
    inbox: HashMap<ConnId, Vec<KvMessage>>,
    /// Shared by every connection's profile, as the server shares it.
    settings: pes_era_keyvalue::player_settings::PlayerSettings,
}

fn cipher() -> LoginCipher {
    LoginCipher::pes2013().unwrap()
}

impl Net {
    fn new() -> Self {
        let world = World::new([LobbyConfig {
            id: LobbyId(1),
            name: "Lobby 1".into(),
            capacity: 100,
            max_rooms: 8,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: Title::Pes2021,
        }]);
        let accounts = AccountStore::default();
        let settings = pes_era_keyvalue::player_settings::PlayerSettings::default();
        let render = profile(
            Title::Pes2021,
            &Pes2021Config {
                accounts: accounts.clone(),
                settings: settings.clone(),
                ..Default::default()
            },
        );
        Self {
            world,
            accounts,
            links: HashMap::new(),
            render,
            parked: HashMap::new(),
            inbox: HashMap::new(),
            settings,
        }
    }

    /// A client that has logged in and picked its player, whose `pid` is the
    /// low 32 bits of its Steam id (observed).
    fn connect(&mut self, conn: ConnId, pid: i64, name: &str) {
        let steam = 0x0110_0001_0000_0000u64 | pid as u64;
        self.accounts.create_for(&steam.to_string(), name);
        let config = Pes2021Config {
            accounts: self.accounts.clone(),
            settings: self.settings.clone(),
            ..Default::default()
        };
        self.links.insert(conn, profile(Title::Pes2021, &config));
        self.world.apply(pes_world::Command::Connected {
            conn,
            title: Title::Pes2021,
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
        let frames =
            envelope::encode_frames_for(BodyFormat::of(Title::Pes2021), &cipher(), &message);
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
            let decoded: Vec<KvMessage> = direct.iter().map(|(_, body)| decode(body)).collect();
            self.inbox.entry(conn).or_default().extend(decoded);
        } else if let Parsed::Command(command) = link.parse(conn, &packet) {
            commands.push(command);
        }
        commands.extend(link.side_effect(conn, &packet));
        for command in commands {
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
                    let decoded: Vec<KvMessage> =
                        out.iter().map(|(_, body)| decode(body)).collect();
                    self.inbox.entry(to).or_default().extend(decoded);
                }
            }
        }
    }

    fn take(&mut self, conn: ConnId) -> Vec<KvMessage> {
        self.inbox.remove(&conn).unwrap_or_default()
    }

    /// Send, and return what the sender got.
    fn ask(&mut self, conn: ConnId, message: KvMessage) -> Vec<KvMessage> {
        self.send(conn, message);
        self.take(conn)
    }
}

fn decode(body: &[u8]) -> KvMessage {
    let m = envelope::decode_body_for(BodyFormat::of(Title::Pes2021), &cipher(), body)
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

/// One `coop_player_info_list` element as the client's builder writes it
/// (`0x1411139c0`): a guest carries its host's pid.
fn info(pid: i64, guest_kind: &str, name: &str) -> KvMessage {
    let mut pname = KvMessage::new();
    pname.set_text("name", name);
    let mut user = KvMessage::new();
    user.set_num("pid", pid).set_record("pname", pname);
    let mut e = KvMessage::new();
    e.set_num("pid", pid)
        .set_text("is_good_reputation", "YES")
        .set_text("guest_kind", guest_kind)
        .set_record("user_id", user)
        .set_num("owner_pid", pid);
    e
}

fn start(rqid: i64, entries: Vec<KvMessage>) -> KvMessage {
    let mut m = request("CMD_START_COOP_MATCHING", rqid);
    m.set_text("matching_type", "ONLINE_COOP")
        .set_list("coop_player_info_list", entries)
        .set_num("use_team_id", 0x3ffff);
    m.set_num("retry_num", 0);
    m
}

fn notice(rqid: i64, pids: &[i64], data: &str) -> KvMessage {
    let mut m = request("CMD_SEND_NOTICE", rqid);
    m.set_num("pid_list_num", pids.len() as i64)
        .set_num_array("pid_list", pids)
        .set_text("data", data);
    m
}

/// What `CMD_WATCH_COOP_MATCHING` says: per group, each member's (pid,
/// guest_kind, side, is_owner), and the group's own count.
fn groups(push: &KvMessage) -> Vec<Group> {
    assert_eq!(push.text("result"), Some("NOERR"));
    assert_eq!(push.text("matching_state"), Some("FINISH"));
    let list = push.list("group_list").expect("group_list");
    assert_eq!(
        push.num("group_list_num"),
        Some(list.len() as i64),
        "group_list_num bounds the client's loop"
    );
    list.iter()
        .map(|g| {
            let members = g.list("member_list").expect("member_list");
            assert_eq!(
                g.num("member_list_num"),
                Some(members.len() as i64),
                "member_list_num bounds the client's loop"
            );
            let rows = members
                .iter()
                .map(|e| {
                    let m = e.record("member").expect("a member record");
                    (
                        m.num("pid").unwrap(),
                        e.text("guest_kind").unwrap().to_string(),
                        m.text("side").unwrap().to_string(),
                        m.text("is_owner").unwrap().to_string(),
                    )
                })
                .collect();
            (g.num("owner_pid").unwrap(), rows)
        })
        .collect()
}

fn owners(push: &KvMessage) -> Vec<i64> {
    groups(push)
        .into_iter()
        .flat_map(|(_, rows)| rows)
        .filter(|r| r.3 == "YES")
        .map(|r| r.0)
        .collect()
}

#[test]
fn two_players_each_with_a_guest_search_quick_coop_and_are_paired() {
    let mut net = Net::new();
    let (a, b) = (ConnId(7001), ConnId(7002));
    net.connect(a, 7101, "alice");
    net.connect(b, 7102, "bob");

    let got = net.ask(a, request("CMD_GET_COOP_MAINMENU_INFO", 10));
    let menu = one(&got, "CMD_GET_COOP_MAINMENU_INFO");
    assert_eq!(
        (menu.num("rqid"), menu.text("result")),
        (Some(10), Some("NOERR"))
    );

    // Each group is one online player, so each barrier completes on the
    // player's own notice.
    for (conn, pid) in [(a, 7101), (b, 7102)] {
        let got = net.ask(conn, notice(11, &[pid], &format!("{pid},")));
        assert_eq!(one(&got, "CMD_SEND_NOTICE").text("result"), Some("NOERR"));
        assert_eq!(
            one(&got, "CMD_WATCH_NOTICE").text("data"),
            Some(format!("{pid},").as_str())
        );
    }

    let got = net.ask(
        a,
        start(
            12,
            vec![
                info(7101, "GUEST_NONE", "alice"),
                info(7101, "GUEST", "sofa"),
            ],
        ),
    );
    assert_eq!(
        one(&got, "CMD_START_COOP_MATCHING").text("result"),
        Some("NOERR")
    );
    assert!(
        named(&got, "CMD_WATCH_COOP_MATCHING").is_empty(),
        "nobody to pair with yet"
    );

    net.send(
        b,
        start(
            12,
            vec![
                info(7102, "GUEST_NONE", "bob"),
                info(7102, "GUEST", "couch"),
            ],
        ),
    );
    let (got_a, got_b) = (net.take(a), net.take(b));
    for got in [&got_a, &got_b] {
        let push = one(got, "CMD_WATCH_COOP_MATCHING");
        assert_eq!(
            groups(push),
            vec![
                (
                    7101,
                    vec![
                        (7101, "GUEST_NONE".into(), "HOME".into(), "YES".into()),
                        (7101, "GUEST".into(), "HOME".into(), "NO".into()),
                    ]
                ),
                (
                    7102,
                    vec![
                        (7102, "GUEST_NONE".into(), "AWAY".into(), "NO".into()),
                        (7102, "GUEST".into(), "AWAY".into(), "NO".into()),
                    ]
                ),
            ],
        );
        assert_eq!(owners(push), vec![7101], "exactly one owner, the host");
        let teams: Vec<i64> = push
            .list("group_list")
            .unwrap()
            .iter()
            .map(|g| g.num("use_team_id").expect("use_team_id"))
            .collect();
        // Both groups named none, so both are dealt a team.
        assert!(
            teams.len() == 2 && teams[0] != teams[1] && !teams.contains(&0x3ffff),
            "{teams:?}"
        );
        let guest = &push.list("group_list").unwrap()[1]
            .list("member_list")
            .unwrap()[1];
        assert_eq!(
            guest
                .record("member")
                .and_then(|m| m.record("pname"))
                .and_then(|p| p.text("name")),
            Some("couch")
        );
    }

    // One match id for both, and only the host uploads.
    let id_a = net.ask(a, request("CMD_GET_MATCHID", 13));
    let id_b = net.ask(b, request("CMD_GET_MATCHID", 13));
    let (ra, rb) = (one(&id_a, "CMD_GET_MATCHID"), one(&id_b, "CMD_GET_MATCHID"));
    assert_eq!(ra.text("match_id"), rb.text("match_id"));
    assert!(!ra.text("match_id").unwrap_or("").is_empty());
    assert_eq!(
        (ra.text("upload"), rb.text("upload")),
        (Some("YES"), Some("NO"))
    );

    // The verdict waits for both.
    let mut check = request("CMD_SET_GAMERELAY_CHECK_RES", 14);
    check
        .set_text("error_code", "NOERR")
        .set_text("game_sycom", "P2P");
    let got = net.ask(a, check.clone());
    assert!(named(&got, "CMD_WATCH_GAMERELAY_CHECK_RES").is_empty());
    net.send(b, check);
    for conn in [a, b] {
        let got = net.take(conn);
        assert_eq!(
            one(&got, "CMD_WATCH_GAMERELAY_CHECK_RES").text("error_code"),
            Some("NOERR")
        );
    }
}

#[test]
fn a_notice_is_echoed_to_its_sender_alone_when_it_shares_nothing() {
    let mut net = Net::new();
    let (a, stranger) = (ConnId(7011), ConnId(7012));
    net.connect(a, 7111, "alice");
    net.connect(stranger, 7112, "bob");
    let got = net.ask(a, notice(20, &[7111, 7112], "7111,"));
    assert_eq!(one(&got, "CMD_WATCH_NOTICE").text("data"), Some("7111,"));
    assert!(
        net.take(stranger).is_empty(),
        "a notice reaches only players who share a group or a room"
    );
}

/// Four players alone: group matching makes two groups of two, their
/// barriers reach each other, the two leaders search, and the pairing, the
/// verdict and the result reach all four.
#[test]
fn four_players_alone_are_grouped_paired_and_told_the_result() {
    let mut net = Net::new();
    let conns = [ConnId(7021), ConnId(7022), ConnId(7023), ConnId(7024)];
    let pids = [7121, 7122, 7123, 7124];
    for (i, (conn, pid)) in conns.iter().zip(pids).enumerate() {
        net.connect(*conn, pid, &format!("p{i}"));
    }
    for conn in conns {
        let mut m = request("CMD_START_COOP_GROUP_MATCHING", 30);
        m.set_text("matching_type", "ONLINE_COOP");
        net.send(conn, m);
    }
    for (i, conn) in conns.iter().enumerate() {
        let got = net.take(*conn);
        assert_eq!(
            one(&got, "CMD_START_COOP_GROUP_MATCHING").text("result"),
            Some("NOERR")
        );
        let push = one(&got, "CMD_WATCH_COOP_GROUP_MATCHING");
        assert_eq!(push.text("matching_state"), Some("FINISH"));
        assert_eq!(push.num("member_list_num"), Some(2));
        let leader = pids[i / 2 * 2];
        let members = push.list("member_list").unwrap();
        let owners: Vec<i64> = members
            .iter()
            .filter_map(|e| e.record("member"))
            .filter(|m| m.text("is_owner") == Some("YES"))
            .filter_map(|m| m.num("pid"))
            .collect();
        assert_eq!(owners, vec![leader]);
    }

    // The barrier within the first group: each names both, each hears both.
    net.send(conns[0], notice(31, &[7121, 7122], "a"));
    net.send(conns[1], notice(31, &[7122, 7121], "b"));
    for conn in [conns[0], conns[1]] {
        let got = net.take(conn);
        let heard: Vec<&str> = named(&got, "CMD_WATCH_NOTICE")
            .iter()
            .filter_map(|m| m.text("data"))
            .collect();
        assert_eq!(heard, vec!["a", "b"], "{conn:?}");
    }
    assert!(
        net.take(conns[2]).is_empty(),
        "the other group hears none of it"
    );

    let both = |p: i64, q: i64| vec![info(p, "GUEST_NONE", ""), info(q, "GUEST_NONE", "")];
    net.send(conns[0], start(32, both(7121, 7122)));
    net.send(conns[2], start(32, both(7123, 7124)));
    for conn in conns {
        let got = net.take(conn);
        let push = one(&got, "CMD_WATCH_COOP_MATCHING");
        assert_eq!(owners(push), vec![7121]);
        let sides: Vec<Vec<String>> = groups(push)
            .into_iter()
            .map(|(_, rows)| rows.into_iter().map(|r| r.2).collect())
            .collect();
        assert_eq!(sides, vec![vec!["HOME", "HOME"], vec!["AWAY", "AWAY"]]);
    }

    // The verdict waits for all four.
    for (i, conn) in conns.iter().enumerate() {
        let mut check = request("CMD_SET_GAMERELAY_CHECK_RES", 33);
        check.set_text("error_code", "NOERR");
        net.send(*conn, check);
        let verdicts: usize = conns
            .iter()
            .map(|c| named(&net.take(*c), "CMD_WATCH_GAMERELAY_CHECK_RES").len())
            .sum();
        assert_eq!(verdicts, if i == 3 { 4 } else { 0 }, "report {i}");
    }

    // Everyone takes a seat; the host names the sides and ends the match.
    for conn in conns {
        let mut result = request("CMD_SEND_MATCHING_RESULT", 34);
        result.set_text("error_code", "");
        net.send(conn, result);
    }
    let env = |pid: i64, side: &str, leader: &str| {
        let mut e = KvMessage::new();
        e.set_num("pid", pid)
            .set_text("side", side)
            .set_text("sideLeader", leader);
        e
    };
    let mut members = request("CMD_SET_GAMEMEMBERENV", 35);
    members.set_num("list_num", 4).set_list(
        "envlist",
        vec![
            env(7121, "HOME", "YES"),
            env(7122, "HOME", "NO"),
            env(7123, "AWAY", "YES"),
            env(7124, "AWAY", "NO"),
        ],
    );
    net.send(conns[0], members);
    let mut end = request("CMD_CHANGE_GAMEPHASE", 36);
    end.set_text("phase", "END");
    net.send(conns[0], end);
    for conn in conns {
        let got = net.take(conn);
        let point = one(&got, "CMD_WATCH_GAMEADDPOINT");
        assert_eq!(point.text("gameend_reason"), Some("NORMAL_END"), "{conn:?}");
    }
}

#[test]
fn a_member_leaving_fails_the_rest_of_its_groups_search() {
    let mut net = Net::new();
    let (a, b) = (ConnId(7031), ConnId(7032));
    net.connect(a, 7131, "alice");
    net.connect(b, 7132, "bob");
    for conn in [a, b] {
        net.send(conn, request("CMD_START_COOP_GROUP_MATCHING", 40));
    }
    net.take(a);
    net.send(b, request("CMD_CANCEL_COOP_MATCHING", 41));
    let got = net.take(a);
    let push = one(&got, "CMD_WATCH_COOP_MATCHING");
    assert_eq!(
        (push.text("result"), push.text("matching_state")),
        (Some("NOERR"), Some("FAILED"))
    );
}

/// Every member-list message's entries as (pid, player_index, is_ready), after
/// checking it is whole: `list_num` counts every entry it carries.
fn room_list(m: &KvMessage) -> Vec<(i64, i64, String)> {
    assert_eq!(m.text("result"), Some("NOERR"));
    let list = m.list("list_data").expect("list_data");
    assert_eq!(m.num("list_num"), Some(list.len() as i64));
    list.iter()
        .map(|e| {
            (
                e.record("user_info").and_then(|u| u.num("pid")).unwrap(),
                e.num("player_index").unwrap(),
                e.text("is_ready").unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn a_coop_room_gathers_its_players_and_sends_them_to_matching_as_one_group() {
    let mut net = Net::new();
    let (a, b, c, d) = (ConnId(7041), ConnId(7042), ConnId(7043), ConnId(7044));
    for (conn, pid, name) in [
        (a, 7141, "owner"),
        (b, 7142, "joiner"),
        (c, 7143, "c"),
        (d, 7144, "d"),
    ] {
        net.connect(conn, pid, name);
    }

    let mut basic = KvMessage::new();
    basic
        .set_num("room_id", 0)
        .set_text("room_name", "sofa club")
        .set_text("room_entry_restriction", "NONE")
        .set_text("password", "")
        .set_text("lang", "en")
        .set_text("coop_level", "NONE");
    let mut matching = KvMessage::new();
    matching
        .set_num("user_team_id", 101)
        .set_num("enemy_team_id", 102)
        .set_text("cpu_level", "NORMAL");
    let mut create = request("CMD_CREATEJOIN_COOP_ROOM", 50);
    create
        .set_record("basic_settings", basic)
        .set_record("match_settings", matching)
        .set_text("kind", "COOP");
    let got = net.ask(a, create);
    let created = one(&got, "CMD_CREATEJOIN_COOP_ROOM");
    assert_eq!(
        (created.num("rqid"), created.text("result")),
        (Some(50), Some("NOERR"))
    );
    let room_id = created.num("room_id").expect("room_id");

    let got = net.ask(a, request("CMD_REQWATCHL_COOP_ROOM_MEMBER", 51));
    let list = one(&got, "CMD_REQWATCHL_COOP_ROOM_MEMBER");
    assert_eq!(list.num("rqid"), Some(51));
    assert_eq!(
        room_list(list),
        vec![(7141, 0, "NO".into())],
        "the owner's own pid is in it, so the room opens"
    );

    let got = net.ask(a, request("CMD_GET_COOP_ROOM_OPTION", 52));
    let options = one(&got, "CMD_GET_COOP_ROOM_OPTION");
    let basic = options.record("basic_settings").expect("basic_settings");
    assert_eq!(basic.text("room_name"), Some("sofa club"));
    assert_eq!(
        basic.record("clan_owner_info").and_then(|o| o.num("pid")),
        Some(7141),
        "the room's owner, as the client reads it"
    );
    assert_eq!(
        options
            .record("match_settings")
            .and_then(|m| m.num("enemy_team_id")),
        Some(102)
    );

    // The owner has no clan; the room's entry still goes on.
    let mut owner = KvMessage::new();
    owner.set_num("pid", 7141);
    let mut clan = request("CMD_GET_CLAN_INFO", 53);
    clan.set_record("owner_id", owner);
    assert_eq!(
        one(&net.ask(b, clan), "CMD_GET_CLAN_INFO").text("result"),
        Some("NOERR")
    );

    let got = net.ask(b, request("CMD_GET_COOP_ROOMLIST", 54));
    let rooms = one(&got, "CMD_GET_COOP_ROOMLIST");
    assert_eq!(rooms.num("room_list_num"), Some(1));
    let listed = &rooms.list("room_list").unwrap()[0];
    assert_eq!(
        listed
            .record("basic_settings")
            .and_then(|b| b.num("room_id")),
        Some(room_id)
    );

    let mut join = request("CMD_JOIN_COOP_ROOM", 55);
    join.set_num("room_id", room_id)
        .set_text("password", "")
        .set_text("is_invite", "NO");
    let got = net.ask(b, join);
    assert_eq!(
        one(&got, "CMD_JOIN_COOP_ROOM").text("result"),
        Some("NOERR")
    );
    let got = net.take(a);
    assert_eq!(
        room_list(one(&got, "CMD_REQWATCHL_COOP_ROOM_MEMBER")),
        vec![(7141, 0, "NO".into()), (7142, 1, "NO".into())]
    );
    let got = net.ask(b, request("CMD_REQWATCHL_COOP_ROOM_MEMBER", 56));
    assert_eq!(
        room_list(one(&got, "CMD_REQWATCHL_COOP_ROOM_MEMBER")).len(),
        2
    );

    // Each change is the whole list again, to everyone.
    for (conn, rqid) in [(b, 57), (a, 58)] {
        let mut ready = request("CMD_SET_COOP_MATCH_READY", rqid);
        ready
            .set_num("room_id", room_id)
            .set_text("is_ready", "YES");
        net.send(conn, ready);
        for watcher in [a, b] {
            let got = net.take(watcher);
            if watcher == conn {
                assert_eq!(
                    one(&got, "CMD_SET_COOP_MATCH_READY").text("result"),
                    Some("NOERR")
                );
            }
            let pushed = one(&got, "CMD_REQWATCHL_COOP_ROOM_MEMBER");
            assert_eq!(room_list(pushed).len(), 2, "the whole list, not the change");
        }
    }

    let mut send = request("CMD_SET_COOP_ROOM_TO_MATCHING", 59);
    send.set_num("room_id", room_id)
        .set_num_array("to_match_pid_list", &[7142]);
    net.send(a, send);
    for conn in [a, b] {
        let got = net.take(conn);
        let push = one(&got, "CMD_WATCH_COOP_ROOM_TO_MATCHING_MEMBER");
        match push.get("player_index_list") {
            Some(pes_proto::kv::KvValue::Array(values)) => {
                let indices: Vec<i64> = values.iter().filter_map(|v| v.as_i64()).collect();
                assert_eq!(indices, vec![0, 1]);
            }
            other => panic!("player_index_list is not a plain array of integers: {other:?}"),
        }
    }

    // The room is now a group: its barrier reaches both, and the owner leads.
    net.send(a, notice(60, &[7141, 7142], "a"));
    net.send(b, notice(60, &[7142, 7141], "b"));
    for conn in [a, b] {
        assert_eq!(named(&net.take(conn), "CMD_WATCH_NOTICE").len(), 2);
    }
    for conn in [c, d] {
        net.send(conn, request("CMD_START_COOP_GROUP_MATCHING", 61));
        net.take(conn);
    }
    net.send(
        c,
        start(
            62,
            vec![info(7143, "GUEST_NONE", ""), info(7144, "GUEST_NONE", "")],
        ),
    );
    net.send(
        a,
        start(
            62,
            vec![info(7141, "GUEST_NONE", ""), info(7142, "GUEST_NONE", "")],
        ),
    );
    for conn in [a, b, c, d] {
        let got = net.take(conn);
        let push = one(&got, "CMD_WATCH_COOP_MATCHING");
        assert_eq!(
            owners(push),
            vec![7143],
            "the group that waited longer hosts"
        );
        let leaders: Vec<i64> = groups(push).into_iter().map(|(leader, _)| leader).collect();
        assert_eq!(leaders, vec![7143, 7141]);
    }
}

/// The sequence two retail clients were seen to send for Online Co-op, Casual
/// Match, "3 vs COM": group matching, the group's owner then asking for the
/// COM, and the push the client waits for after that answer (`0x1410e4150`).
#[test]
fn a_group_that_plays_the_com_is_pushed_its_opponent() {
    let mut net = Net::new();
    let (a, b) = (ConnId(7041), ConnId(7042));
    net.connect(a, 141458799, "alice");
    net.connect(b, 141458800, "bob");
    for conn in [a, b] {
        let mut m = request("CMD_START_COOP_GROUP_MATCHING", 50);
        m.set_text("matching_type", "ONLINE_VSCOM_COOP");
        net.send(conn, m);
    }
    net.take(a);
    net.take(b);

    let user = |pid: i64| {
        let mut e = KvMessage::new();
        e.set_text("guest_kind", "GUEST_NONE")
            .set_num("owner_pid", 0)
            .set_num("pid", pid);
        e
    };
    let mut ask = request("CMD_START_COOP_VSCOM_OPPONENT", 51);
    ask.set_text("is_myclub_mode", "NO")
        .set_text("com_level_min", "NORMAL")
        .set_text("com_level_max", "NORMAL")
        .set_num("my_team_id", 262143)
        .set_num("vs_team_id", 262143)
        .set_list("user_data", vec![user(141458799), user(141458800)]);
    net.send(a, ask);

    let got = net.take(a);
    assert_eq!(
        one(&got, "CMD_START_COOP_VSCOM_OPPONENT").text("result"),
        Some("NOERR")
    );
    let mut teams = Vec::new();
    for (conn, pid) in [(a, 141458799), (b, 141458800)] {
        let got = if conn == a { got.clone() } else { net.take(b) };
        let push = one(&got, "CMD_WATCH_COOP_VSCOM_OPPONENT");
        assert_eq!(push.text("result"), Some("NOERR"), "{pid}");
        assert_eq!(
            push.num("owner_pid"),
            Some(141458799),
            "the host is the group's owner"
        );
        let com = push.record("com_team").expect("com_team");
        assert_eq!(
            (com.text("side"), com.text("com_level")),
            (Some("AWAY"), Some("NORMAL"))
        );
        assert_eq!(com.num("pid"), Some(-1), "no user behind the COM team");
        assert!(com.record("pes_pname").is_some());
        // The request names no team for either side (`0x3ffff`), so both are
        // dealt: real ids, different, and the same for every member.
        let mine = push
            .record("my_team")
            .and_then(|t| t.num("base_team_id"))
            .expect("my_team.base_team_id");
        let theirs = com.num("base_team_id").expect("com_team.base_team_id");
        assert!(
            mine != 0x3ffff && theirs != 0x3ffff && mine != theirs,
            "{mine} {theirs}"
        );
        teams.push((mine, theirs));
    }
    assert_eq!(teams[0], teams[1], "both members are told the same teams");

    // What follows is the quick match's session: one match id for both, and
    // the relay verdict once both have reported.
    for conn in [a, b] {
        let mut check = request("CMD_SET_GAMERELAY_CHECK_RES", 52);
        check.set_text("error_code", "NOERR");
        net.send(conn, check);
    }
    for conn in [a, b] {
        assert_eq!(
            named(&net.take(conn), "CMD_WATCH_GAMERELAY_CHECK_RES").len(),
            1,
            "{conn:?}"
        );
    }
}

#[test]
fn a_member_asking_for_the_com_is_answered_and_nothing_is_pushed() {
    let mut net = Net::new();
    let (a, b) = (ConnId(7051), ConnId(7052));
    net.connect(a, 7151, "alice");
    net.connect(b, 7152, "bob");
    for conn in [a, b] {
        net.send(conn, request("CMD_START_COOP_GROUP_MATCHING", 60));
    }
    net.take(a);
    net.take(b);
    let got = net.ask(b, request("CMD_START_COOP_VSCOM_OPPONENT", 61));
    assert_eq!(
        one(&got, "CMD_START_COOP_VSCOM_OPPONENT").text("result"),
        Some("NOERR")
    );
    assert!(named(&got, "CMD_WATCH_COOP_VSCOM_OPPONENT").is_empty());
    assert!(net.take(a).is_empty());
}

/// What the diagnostic relay answer keys on: a player is in co-op from the
/// moment its group forms until its search ends or its connection goes.
#[test]
fn a_player_is_in_coop_from_its_group_forming_until_the_search_ends() {
    let mut net = Net::new();
    let (a, b) = (ConnId(7061), ConnId(7062));
    net.connect(a, 7161, "alice");
    net.connect(b, 7162, "bob");
    assert!(!pes_era_keyvalue::pes2021_coop::in_coop(7161));
    for conn in [a, b] {
        net.send(conn, request("CMD_START_COOP_GROUP_MATCHING", 70));
    }
    assert!(pes_era_keyvalue::pes2021_coop::in_coop(7161));
    assert!(pes_era_keyvalue::pes2021_coop::in_coop(7162));
    net.send(b, request("CMD_CANCEL_COOP_MATCHING", 71));
    assert!(
        !pes_era_keyvalue::pes2021_coop::in_coop(7161),
        "its group is over"
    );
}

/// Group matching for two players, then the COM, the relay verdict and each
/// player's own account of the pairing: where a co-op vs COM match stands at
/// the pre-match screen.
fn com_match(net: &mut Net, a: ConnId, b: ConnId) {
    for conn in [a, b] {
        let mut m = request("CMD_START_COOP_GROUP_MATCHING", 50);
        m.set_text("matching_type", "ONLINE_VSCOM_COOP");
        net.send(conn, m);
    }
    let mut ask = request("CMD_START_COOP_VSCOM_OPPONENT", 51);
    ask.set_text("com_level_min", "NORMAL")
        .set_text("com_level_max", "NORMAL");
    ask.set_num("my_team_id", 262143)
        .set_num("vs_team_id", 262143);
    net.send(a, ask);
    for conn in [a, b] {
        let mut check = request("CMD_SET_GAMERELAY_CHECK_RES", 52);
        check.set_text("error_code", "NOERR");
        net.send(conn, check);
        net.send(conn, request("CMD_SEND_MATCHING_RESULT", 53));
    }
    // OBSERVED (two retail clients, 2026-10-02): the host's `envlist` puts
    // both players on `HOME` and marks itself the leader.
    let entry = |pid: i64, leader: &str| {
        let mut e = KvMessage::new();
        e.set_num("pid", pid)
            .set_text("side", "HOME")
            .set_text("sideLeader", leader);
        e
    };
    let mut env = request("CMD_SET_GAMEMEMBERENV", 54);
    env.set_list(
        "envlist",
        vec![entry(141458799, "YES"), entry(141458800, "NO")],
    )
    .set_num("list_num", 2);
    net.send(a, env);
    for conn in [a, b] {
        let mut phase = request("CMD_CHANGE_GAMEPHASE", 55);
        phase.set_text("phase", "1ST");
        net.send(conn, phase);
    }
    net.take(a);
    net.take(b);
}

fn coop_profile(net: &mut Net, conn: ConnId, pid: i64) -> KvMessage {
    let mut ask = request("CMD_GET_COOP_PROFILE", 90);
    ask.set_num("pid", pid);
    let got = net.ask(conn, ask);
    let reply = one(&got, "CMD_GET_COOP_PROFILE");
    assert_eq!(reply.text("result"), Some("NOERR"));
    reply
        .record("coop_profile_data")
        .expect("coop_profile_data")
        .clone()
}

#[test]
fn an_idle_player_leaves_a_com_match_alone_and_the_profiles_count_it() {
    let mut net = Net::new();
    let (a, b) = (ConnId(7071), ConnId(7072));
    net.connect(a, 141458799, "alice");
    net.connect(b, 141458800, "bob");
    com_match(&mut net, a, b);

    // OBSERVED: the idle player's client calls the match off by itself.
    let mut idle = request("CMD_SEND_ABNORMALEND", 80);
    idle.set_text("reason", "NO_OPERATION")
        .set_text("error_code", "VIXT2255_0x1a000000");
    net.send(b, idle);
    let told = net.take(b);
    assert_eq!(
        one(&told, "CMD_SEND_ABNORMALEND").text("result"),
        Some("NOERR")
    );
    assert_eq!(
        named(&told, "CMD_WATCH_GAMEADDPOINT").len(),
        1,
        "the leaver is told its match is over"
    );
    // A push to the player still playing would end its match (OLXH_0005).
    assert!(named(&net.take(a), "CMD_WATCH_GAMEADDPOINT").is_empty());

    let mut end = request("CMD_CHANGE_GAMEPHASE", 81);
    end.set_text("phase", "END");
    net.send(a, end);
    let result = net.take(a);
    assert_eq!(
        one(&result, "CMD_WATCH_GAMEADDPOINT").text("gameend_reason"),
        Some("NORMAL_END")
    );

    // The player who stayed sends its match data after the match.
    let mut stats = KvMessage::new();
    stats.set_text("grade", "B");
    let mut data = request("CMD_SET_COOP_MATCH_DATA", 82);
    data.set_num("pid", 141458799)
        .set_record("match_stats", stats)
        .set_num("match_data_size", 4)
        .set_text("match_data", "AQIDBA==");
    let saved = net.ask(a, data);
    assert_eq!(
        one(&saved, "CMD_SET_COOP_MATCH_DATA").text("result"),
        Some("NOERR")
    );
    let mut read = request("CMD_GET_COOP_MATCH_DATA", 83);
    read.set_num("pid", 141458799);
    let read = net.ask(a, read);
    assert_eq!(
        one(&read, "CMD_GET_COOP_MATCH_DATA").text("match_data"),
        Some("AQIDBA=="),
        "{read:?}"
    );

    let stayed = coop_profile(&mut net, a, 141458799);
    assert_eq!(stayed.num("vscom_match"), Some(1));
    assert_eq!(stayed.num("online_match"), Some(0));
    assert_eq!(
        (stayed.num("coop_level"), stayed.num("coop_level_point")),
        (Some(1), Some(10)),
        "a draw"
    );
    assert_eq!(stayed.text("coop_manner"), Some("A"));
    assert_eq!(
        (stayed.num("match_data_size"), stayed.text("match_data")),
        (Some(4), Some("AQIDBA=="))
    );
    let left = coop_profile(&mut net, a, 141458800);
    assert_eq!(
        left.num("vscom_match"),
        Some(0),
        "a walk-out is not a match played"
    );
    assert_eq!(left.text("coop_manner"), Some("C"));
    assert_eq!(left.num("match_data_size"), Some(0));
}
