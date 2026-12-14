//! PES 2013's team-rank (widget) matching and post-match votes, through the
//! real lobby chain, a real World and SQLite: two rooms search, are paired
//! into one, play a match whose result reaches both teams, and a vote one
//! player leaves for another is counted and survives a restart.

use std::collections::HashMap;

use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::pes2013_teamrank::{team_nices, NICES_KEY};
use pes_era_keyvalue::player_settings::PlayerSettings;
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::parked::Parked;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::{Effect, Event};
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
    events: Vec<Event>,
}

/// Every frame a render produced, split replies put back together.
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
            events: Vec::new(),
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
        self.events.extend(outcome.events);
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

    /// Signed in, a player chosen (and the chain told so), in the lobby.
    fn seat(&mut self, n: u64) -> ConnId {
        let conn = ConnId(n);
        let id = n as u32;
        let link = Self::service(&self.settings);
        self.links.insert(conn, link);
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
        self.apply(Command::JoinLobby {
            conn,
            lobby: LobbyId(1),
        });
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

    /// A room owned by `owner` with `member` in it.
    fn team(&mut self, owner: ConnId, member: ConnId, rqid: i64) -> i64 {
        self.send(owner, "CMD_CREATEJOIN_ROOM", rqid, |m| {
            m.set_text("name", "team");
        });
        let room = one(&self.take(owner), "CMD_CREATEJOIN_ROOM")
            .num("room_id")
            .expect("room_id");
        self.send(member, "CMD_JOIN_ROOM", rqid + 1, |m| {
            m.set_num("room_id", room);
        });
        self.take(owner);
        self.take(member);
        room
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

#[test]
fn two_searching_rooms_are_paired_into_one_match() {
    let mut net = Net::new();
    let (a1, a2, b1, b2) = (
        net.seat(8101),
        net.seat(8102),
        net.seat(8103),
        net.seat(8104),
    );
    let home = net.team(a1, a2, 10);
    let away = net.team(b1, b2, 20);

    // Only a room's owner may search for it.
    net.send(a2, "CMD_START_WIDGET_MATCHING", 30, |m| {
        m.set_num("room_id", home);
    });
    let refused = net.take(a2);
    assert_eq!(
        one(&refused, "CMD_START_WIDGET_MATCHING").text("result"),
        Some("ERR_NOTROOMOWNER")
    );

    net.send(a1, "CMD_START_WIDGET_MATCHING", 31, |m| {
        m.set_num("room_id", home);
    });
    let started = net.take(a1);
    let started = one(&started, "CMD_START_WIDGET_MATCHING");
    assert_eq!(
        (started.num("rqid"), started.text("result")),
        (Some(31), Some("NOERR"))
    );

    net.send(b1, "CMD_START_WIDGET_MATCHING", 32, |m| {
        m.set_num("room_id", away);
    });
    let mut pushes = HashMap::new();
    for c in [a1, a2, b1, b2] {
        let got = net.take(c);
        pushes.insert(c, one(&got, "CMD_WATCH_WIDGET_MATCHING_RES").clone());
        if c == b1 {
            assert_eq!(one(&got, "CMD_START_WIDGET_MATCHING").num("rqid"), Some(32));
        }
    }
    let push = &pushes[&b2];
    assert_eq!(push.text("result"), Some("NOERR"));
    assert_eq!(push.text("matching_state"), Some("FOUND"));
    assert_eq!(push.num("user_list_num"), Some(4));
    let users = push.list("teamrank_user_list").expect("teamrank_user_list");
    let by_pid = |pid: i64| {
        users
            .iter()
            .find(|u| u.num("pid") == Some(pid))
            .expect("listed")
    };
    for (pid, side, owner, leader) in [
        (8101, "HOME", "YES", "YES"),
        (8102, "HOME", "NO", "NO"),
        (8103, "AWAY", "NO", "YES"),
        (8104, "AWAY", "NO", "NO"),
    ] {
        let u = by_pid(pid);
        assert_eq!(
            (u.text("side"), u.text("is_owner"), u.text("is_leader")),
            (Some(side), Some(owner), Some(leader)),
            "{pid}"
        );
        assert_eq!(u.text("name"), Some(format!("p{pid}").as_str()));
        for key in ["host_addr", "reflexive_addr", "relayed_addr"] {
            assert!(
                u.record(key)
                    .and_then(|a| a.num("address_family"))
                    .is_some(),
                "{key}"
            );
        }
        assert!(u.num("ntl_nat_type").is_some() && u.num("nickname_id").is_some());
    }
    assert!(
        pushes.values().all(|p| p == push),
        "every member is sent the same list"
    );

    // The host sets the match up and plays it; both teams hear the result.
    net.send(a1, "CMD_SET_GAMEMEMBERENV", 40, |m| {
        *m = KvMessage::parse_payload(
            r#"rqid=40,envlist=[{sideLeader="YES",side="HOME",pid=8101},{sideLeader="NO",side="HOME",pid=8102},{sideLeader="YES",side="AWAY",pid=8103},{sideLeader="NO",side="AWAY",pid=8104}],list_num=4,svrtype="MENU",msg="CMD_SET_GAMEMEMBERENV""#,
        );
    });
    net.send(a1, "CMD_CHANGE_GAMEPHASE", 41, |m| {
        m.set_text("phase", "1ST");
    });
    net.send(a1, "CMD_ADD_SCORE", 42, |m| {
        m.set_text("goal_side", "AWAY");
    });
    for c in [a1, a2, b1, b2] {
        net.take(c);
    }
    net.send(a1, "CMD_CHANGE_GAMEPHASE", 43, |m| {
        m.set_text("phase", "END");
    });
    for c in [a1, a2, b1, b2] {
        let got = net.take(c);
        assert_eq!(
            one(&got, "CMD_WATCH_GAMEADDPOINT").text("winner_side"),
            Some("WINNER_AWAY"),
            "{c:?}"
        );
    }
}

#[test]
fn a_cancelled_search_is_not_paired() {
    let mut net = Net::new();
    let (c1, c2, d1, d2) = (
        net.seat(8201),
        net.seat(8202),
        net.seat(8203),
        net.seat(8204),
    );
    let first = net.team(c1, c2, 10);
    let second = net.team(d1, d2, 20);
    net.send(c1, "CMD_START_WIDGET_MATCHING", 30, |m| {
        m.set_num("room_id", first);
    });
    net.send(c1, "CMD_CANCEL_WIDGET_MATCHING", 31, |m| {
        m.set_num("pid", 8201);
        m.set_num("room_id", first);
    });
    let got = net.take(c1);
    let cancel = one(&got, "CMD_CANCEL_WIDGET_MATCHING");
    assert_eq!(
        (cancel.num("rqid"), cancel.text("result")),
        (Some(31), Some("NOERR"))
    );
    net.send(d1, "CMD_START_WIDGET_MATCHING", 32, |m| {
        m.set_num("room_id", second);
    });
    let got = net.take(d1);
    assert_eq!(
        one(&got, "CMD_START_WIDGET_MATCHING").text("result"),
        Some("NOERR")
    );
    assert!(
        got.iter()
            .all(|m| m.command() != Some("CMD_WATCH_WIDGET_MATCHING_RES")),
        "{got:?}"
    );
    // A second cancel of a room no longer searching is still a success, the
    // answer the client retries for.
    net.send(c1, "CMD_CANCEL_WIDGET_MATCHING", 33, |m| {
        m.set_num("room_id", first);
    });
    assert_eq!(
        one(&net.take(c1), "CMD_CANCEL_WIDGET_MATCHING").text("result"),
        Some("NOERR")
    );
}

#[test]
fn a_team_rank_vote_is_counted_and_survives_a_restart() {
    let mut net = Net::new();
    let (voter, voted) = (net.seat(8301), net.seat(8302));
    for rqid in [50, 51] {
        net.send(voter, "CMD_SEND_NICE_TEAMRANK", rqid, |m| {
            m.set_num("to_pid", 8302);
            m.set_num("pid", 8301);
        });
        assert_eq!(
            one(&net.take(voter), "CMD_SEND_NICE_TEAMRANK").text("result"),
            Some("NOERR")
        );
    }
    // A vote for oneself is answered and not counted.
    net.send(voted, "CMD_SEND_NICE_TEAMRANK", 52, |m| {
        m.set_num("to_pid", 8302);
        m.set_num("pid", 8302);
    });
    assert_eq!(
        one(&net.take(voted), "CMD_SEND_NICE_TEAMRANK").text("result"),
        Some("NOERR")
    );
    net.send(voted, "CMD_SET_TEAMRANK_EVALUATION", 53, |m| {
        m.set_num("pid", 8302);
        m.set_num("evaluation", 650);
    });
    assert_eq!(
        one(&net.take(voted), "CMD_SET_TEAMRANK_EVALUATION").text("result"),
        Some("NOERR")
    );
    assert_eq!(team_nices(&net.settings, 8302), 2);
    assert_eq!(
        pes_era_keyvalue::pes2013_teamrank::evaluation_average(&net.settings, 8302),
        Some(650)
    );

    // The community member list shows the votes.
    net.send(voted, "CMD_CREATE_COMMU", 54, |m| {
        m.set_text("commu_name", "Voted");
    });
    net.send(voted, "CMD_GET_COMMU_MEMBERLIST", 55, |m| {
        m.set_num("commu_id", 1);
        m.set_num("index", 0);
    });
    let got = net.take(voted);
    let list = one(&got, "CMD_GET_COMMU_MEMBERLIST")
        .list("member_list")
        .expect("member_list")
        .to_vec();
    assert_eq!(list[0].num("team_match_nice_num"), Some(2));

    let path = std::env::temp_dir().join(format!("pes-teamrank-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    {
        let mut db = SqliteStorage::open(&path).expect("a database");
        db.apply(net.events.len() as u64, &net.events)
            .expect("stored");
    }
    let db = SqliteStorage::open(&path).expect("the database again");
    let stored = db.all_profile_data().expect("read back");
    assert!(stored
        .iter()
        .any(|r| r.profile == 8301 && r.key == NICES_KEY));
    let restored = PlayerSettings::default();
    restored.restore(stored.into_iter().map(|r| (r.profile, r.key, r.fields)));
    let _ = std::fs::remove_file(&path);
    assert_eq!(team_nices(&restored, 8302), 2);
    assert_eq!(
        pes_era_keyvalue::pes2013_teamrank::evaluation_average(&restored, 8302),
        Some(650)
    );
}
