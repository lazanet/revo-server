//! PES 2013's multi-player free match (`TEAM_FREE_MATCH`, the overlay's
//! "Join a Multi-player Free Match") through the real lobby chain and a real
//! World: up to eight members meet in one session, choose sides on the
//! session screen (`CMD_SET_GAMESIDE`), are set up once every one of them has
//! entered, and the match counts for every member with its side's result.

use std::collections::HashMap;

use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::pes2013_commu_reads;
use pes_era_keyvalue::pes2013_commu_stats::{self, tally, Tally};
use pes_era_keyvalue::player_settings::PlayerSettings;
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::parked::Parked;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Effect, Event};
use pes_world::ids::{LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy, Side};
use pes_world::records::{MatchRecord, Verdict};
use pes_world::{Command, ConnId, LobbyConfig, World};

const MEMBERS: &str = "CMD_REQWATCHL_ROOMPLAYERLIST_SESSION";

struct Net {
    world: World,
    settings: PlayerSettings,
    links: HashMap<ConnId, LobbyProfile>,
    render: LobbyProfile,
    parked: HashMap<ConnId, Parked>,
    inbox: HashMap<ConnId, Vec<KvMessage>>,
    completed: Vec<MatchRecord>,
    abandoned: Vec<ProfileId>,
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
            completed: Vec::new(),
            abandoned: Vec::new(),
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
        for event in outcome.events {
            match event {
                Event::MatchCompleted {
                    record: Some(record),
                    ..
                } => self.completed.push(*record),
                Event::MatchAbandoned { by, .. } => self.abandoned.push(by),
                _ => {}
            }
        }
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

    /// Signed in with a player chosen, in no lobby: the overlay is opened
    /// from the network menus (observed live).
    fn seat(&mut self, n: u64) -> ConnId {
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

    /// `CMD_JOIN_SESSION` for a multi-player free match in `community`, as
    /// the client's builder sends it for the overlay's kind 3 (`0x557e00`).
    fn join(&mut self, conn: ConnId, rqid: i64, community: i64) -> KvMessage {
        self.join_kind(conn, rqid, "TEAM_FREE_MATCH", community)
    }

    fn join_kind(&mut self, conn: ConnId, rqid: i64, kind: &str, community: i64) -> KvMessage {
        self.send(conn, "CMD_JOIN_SESSION", rqid, |m| {
            m.set_text("session_kind", kind)
                .set_text("session_category", "COMMU_SESSION")
                .set_num("commu_id", community);
        });
        one(&self.take(conn), "CMD_JOIN_SESSION").clone()
    }

    fn watch_members(&mut self, conn: ConnId, rqid: i64, room: i64) {
        self.send(conn, MEMBERS, rqid, |m| {
            m.set_num("room_id", room);
        });
        self.take(conn);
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

fn side_text(side: Side) -> &'static str {
    match side {
        Side::Home => "HOME",
        Side::Away => "AWAY",
    }
}

/// `n` members of community 7 meet in one multi-player free match session,
/// which is started and in which everyone is ready. Returns the members, in
/// the order they joined (the first owns it), and the room.
fn meet(net: &mut Net, base: u64, n: usize) -> (Vec<ConnId>, i64) {
    meet_in(net, base, n, "TEAM_FREE_MATCH", 7)
}

fn meet_in(net: &mut Net, base: u64, n: usize, kind: &str, community: i64) -> (Vec<ConnId>, i64) {
    let members: Vec<ConnId> = (0..n as u64).map(|i| net.seat(base + i)).collect();
    let mut room = None;
    for (i, &conn) in members.iter().enumerate() {
        let joined = net.join_kind(conn, 10, kind, community);
        assert_eq!(joined.text("result"), Some("NOERR"));
        let id = joined.num("room_id").expect("room_id");
        assert_eq!(
            *room.get_or_insert(id),
            id,
            "every member is matched into the first's session"
        );
        assert_eq!(joined.num("owner_pid"), Some(base as i64));
        net.watch_members(conn, 11, id);
        // Everyone already in hears of the newcomer on its watch.
        for &earlier in &members[..i] {
            assert_eq!(listed(one(&net.take(earlier), MEMBERS)).len(), i + 1);
        }
    }
    let owner = members[0];
    net.send(owner, "CMD_START_SESSION", 12, |_| {});
    assert_eq!(
        one(&net.take(owner), "CMD_START_SESSION").text("result"),
        Some("NOERR")
    );
    for (i, &conn) in members.iter().enumerate() {
        net.send(conn, "CMD_READY_START_SESSION", 13, |m| {
            m.set_num("pid", (base + i as u64) as i64);
        });
    }
    for &conn in &members {
        assert_eq!(
            one(&net.take(conn), "CMD_WATCH_READY_START_SESSION").text("result"),
            Some("NOERR")
        );
    }
    (members, room.unwrap())
}

#[test]
fn eight_members_fill_a_multi_player_free_match_and_a_ninth_opens_another() {
    let mut net = Net::new();
    let members: Vec<ConnId> = (0..9).map(|i| net.seat(9600 + i)).collect();
    let room = net.join(members[0], 10, 7).num("room_id").expect("room_id");
    for &conn in &members[1..8] {
        assert_eq!(net.join(conn, 10, 7).num("room_id"), Some(room));
    }
    // OBSERVED: the client refuses a member list longer than eight for this
    // kind (`0x55b630`).
    assert_ne!(net.join(members[8], 10, 7).num("room_id"), Some(room));
    net.watch_members(members[0], 11, room);
    let mut sides = Vec::new();
    net.send(members[0], MEMBERS, 12, |m| {
        m.set_num("room_id", room);
    });
    for (_, side) in listed(one(&net.take(members[0]), MEMBERS)) {
        sides.push(side);
    }
    // Before anyone picks, sides alternate in the client's own order.
    assert_eq!(
        sides,
        ["HOME", "AWAY", "HOME", "AWAY", "HOME", "AWAY", "HOME", "AWAY"]
    );
}

/// A free match of `n` members: sides chosen on the session screen, the
/// match set up once all have entered, reported by the host and recorded for
/// every member with its side's result.
fn free_match(n: usize, base: u64, moves: &[(usize, Side)]) {
    let mut net = Net::new();
    let (members, room) = meet(&mut net, base, n);
    let pid = |i: usize| (base + i as u64) as i64;

    // The session screen's side change (`0x5d6820`): `CMD_SET_GAMESIDE` with
    // the session's room and the other side. Answered with `result` alone,
    // and every member is shown the new list.
    let mut sides: Vec<Side> = (0..n)
        .map(|i| if i % 2 == 0 { Side::Home } else { Side::Away })
        .collect();
    for &(i, side) in moves {
        net.send(members[i], "CMD_SET_GAMESIDE", 20, |m| {
            m.set_num("room_id", room).set_text("side", side_text(side));
        });
        sides[i] = side;
        let want: Vec<(i64, String)> = (0..n)
            .map(|j| (pid(j), side_text(sides[j]).to_string()))
            .collect();
        let got = net.take(members[i]);
        assert_eq!(one(&got, "CMD_SET_GAMESIDE").text("result"), Some("NOERR"));
        assert_eq!(listed(one(&got, MEMBERS)), want);
        for (j, &other) in members.iter().enumerate() {
            if j != i {
                assert_eq!(listed(one(&net.take(other), MEMBERS)), want, "member {j}");
            }
        }
    }

    // Start Match on every screen; SETENV only once the last has entered.
    for (i, &conn) in members.iter().enumerate() {
        net.send(conn, "CMD_ENTRY_GAME", 30, |m| {
            m.set_text("entry", "TRUE")
                .set_text("side", side_text(sides[i]));
        });
        let last = i + 1 == n;
        for &each in &members[..=i] {
            let got = net.take(each);
            let setenv = got.iter().any(|m| {
                m.command() == Some("CMD_WATCH_ROOMSTATE_SESSION")
                    && m.text("state") == Some("SETENV")
            });
            assert_eq!(setenv, last, "after {} of {n} entered: {got:?}", i + 1);
        }
    }

    // The host's member env (`0x5c51b0`): one entry per Multiplayer slot,
    // `sideLeader` YES for one per side.
    let host = members[0];
    let leader = |side: Side| {
        (0..n)
            .find(|&j| sides[j] == side)
            .expect("somebody on each side")
    };
    let (home_leader, away_leader) = (leader(Side::Home), leader(Side::Away));
    net.send(host, "CMD_SET_GAMEMEMBERENV", 40, |m| {
        let env = (0..n)
            .map(|j| {
                let mut e = KvMessage::new();
                let lead = j == home_leader || j == away_leader;
                e.set_text("sideLeader", if lead { "YES" } else { "NO" })
                    .set_text("side", side_text(sides[j]))
                    .set_num("pid", pid(j));
                e
            })
            .collect();
        m.set_list("envlist", env).set_num("list_num", n as i64);
    });
    net.send(host, "CMD_CHANGE_GAMEPHASE", 41, |m| {
        m.set_text("phase", "1ST");
    });
    net.send(host, "CMD_ADD_SCORE", 42, |m| {
        m.set_text("goal_side", "AWAY")
            .set_text("goal_player_side", "AWAY");
    });
    net.send(host, "CMD_CHANGE_GAMEPHASE", 43, |m| {
        m.set_text("phase", "END");
    });
    for (i, &conn) in members.iter().enumerate() {
        let got = net.take(conn);
        let result = one(&got, "CMD_WATCH_GAMEADDPOINT");
        assert_eq!(
            (
                result.text("result"),
                result.text("winner_side"),
                result.text("gameend_reason")
            ),
            (Some("NOERR"), Some("WINNER_AWAY"), Some("NORMAL_END")),
            "member {i}"
        );
    }

    // One record, counting every member on its side.
    assert_eq!(net.completed.len(), 1);
    let record = &net.completed[0];
    assert_eq!(
        (record.home.profile.0 as i64, record.away.profile.0 as i64),
        (pid(home_leader), pid(away_leader))
    );
    assert!(!record.ranked, "a session match is no Ranking Match");
    let mut everyone: Vec<i64> = record.participants().iter().map(|p| p.0 as i64).collect();
    everyone.sort_unstable();
    assert_eq!(everyone, (0..n).map(pid).collect::<Vec<_>>());
    for (j, &side) in sides.iter().enumerate().take(n) {
        let profile = ProfileId(pid(j) as i32);
        let want = if side == Side::Away {
            Verdict::Won
        } else {
            Verdict::Lost
        };
        assert_eq!(record.side_of(profile), Some(side), "member {j}");
        assert_eq!(record.verdict_for(profile), Some(want), "member {j}");
        assert!(
            net.world
                .records_mut()
                .history(profile)
                .iter()
                .any(|r| r.match_id == record.match_id),
            "member {j} has the match in its history"
        );
    }

    // The community counts one multi-player free match, which no member's
    // head-to-head record books (the versus records are 1 VS 1).
    assert_eq!(team_free_match_num(&net.settings, 7), Some(1));
    for j in 0..n {
        for k in 0..n {
            assert_eq!(
                tally(&net.settings, pid(j), pid(k)),
                Tally::default(),
                "{j} against {k}"
            );
        }
    }

    // Each member goes back to the session screen on its own CMD_LEAVE_GAME.
    for (i, &conn) in members.iter().enumerate() {
        net.send(conn, "CMD_LEAVE_GAME", 50, |m| {
            m.set_num("pid", pid(i));
        });
        let got = net.take(conn);
        assert_eq!(
            one(&got, "CMD_WATCH_ROOMSTATE_SESSION").text("state"),
            Some("ROOM_MENU_WAITING")
        );
    }
}

#[test]
fn two_against_two_as_four_consoles() {
    free_match(4, 9700, &[]);
}

#[test]
fn three_against_three_with_members_changing_sides() {
    // Six members alternate HOME, AWAY, ...; two swap, which leaves three a
    // side.
    free_match(6, 9800, &[(1, Side::Home), (2, Side::Away)]);
}

#[test]
fn two_consoles_two_a_side_is_two_members() {
    // Two consoles with a local guest each: the session counts consoles, and
    // the host's env lists one entry per console (`0x5c51b0` skips a slot
    // whose `+0xd8` is set).
    free_match(2, 9900, &[]);
}

#[test]
fn a_side_change_outside_a_session_is_the_lobby_rooms_alone() {
    let mut net = Net::new();
    let a = net.seat(9950);
    net.send(a, "CMD_SET_GAMESIDE", 10, |m| {
        m.set_num("room_id", 1).set_text("side", "AWAY");
    });
    let got = net.take(a);
    assert_eq!(one(&got, "CMD_SET_GAMESIDE").text("result"), Some("NOERR"));
    assert!(got.iter().all(|m| m.command() != Some(MEMBERS)), "{got:?}");
}

/// Both members on one side, as observed live (2026-10-02): the second
/// switched to HOME on the session screen, the client filled AWAY with the
/// COM, and the host's env listed both at HOME with one leader. The match is
/// recorded against the COM (profile 0), the other member an extra at home,
/// with the score the host reported.
#[test]
fn a_session_with_everyone_on_one_side_plays_the_com() {
    let mut net = Net::new();
    let (members, room) = meet(&mut net, 9960, 2);
    let (host, guest) = (members[0], members[1]);
    net.send(guest, "CMD_SET_GAMESIDE", 20, |m| {
        m.set_num("room_id", room).set_text("side", "HOME");
    });
    for &conn in &members {
        net.send(conn, "CMD_ENTRY_GAME", 30, |m| {
            m.set_text("entry", "TRUE").set_text("side", "HOME");
        });
    }
    net.take(host);
    net.take(guest);
    net.send(host, "CMD_SET_GAMEMEMBERENV", 40, |m| {
        let entry = |pid: i64, leader: &str| {
            let mut e = KvMessage::new();
            e.set_num("pid", pid)
                .set_text("side", "HOME")
                .set_text("sideLeader", leader);
            e
        };
        m.set_list("envlist", vec![entry(9960, "YES"), entry(9961, "NO")])
            .set_num("list_num", 2);
    });
    net.send(host, "CMD_CHANGE_GAMEPHASE", 41, |m| {
        m.set_text("phase", "1ST");
    });
    for rqid in [42, 43] {
        net.send(host, "CMD_ADD_SCORE", rqid, |m| {
            m.set_text("goal_side", "HOME")
                .set_text("goal_player_side", "HOME")
                .set_num("goal_player_pid", 0);
        });
    }
    for (phase, rqid) in [("BREAK1", 44), ("2ND", 45), ("END", 46)] {
        net.send(host, "CMD_CHANGE_GAMEPHASE", rqid, |m| {
            m.set_text("phase", phase);
        });
    }
    for &conn in &members {
        let got = net.take(conn);
        let result = one(&got, "CMD_WATCH_GAMEADDPOINT");
        assert_eq!(
            (result.text("winner_side"), result.text("gameend_reason")),
            (Some("WINNER_HOME"), Some("NORMAL_END"))
        );
    }

    assert_eq!(net.completed.len(), 1);
    let record = &net.completed[0];
    assert_eq!(
        (record.home.profile, record.away.profile),
        (ProfileId(9960), pes_world::records::COM)
    );
    assert_eq!((record.home.total(), record.away.total()), (2, 0));
    assert_eq!(record.winner, Some(Side::Home));
    assert_eq!(record.extras, vec![(ProfileId(9961), Side::Home)]);
    assert!(!record.ranked);
    for pid in [9960, 9961] {
        let profile = ProfileId(pid);
        assert_eq!(record.verdict_for(profile), Some(Verdict::Won), "{pid}");
        assert!(
            net.world
                .records_mut()
                .history(profile)
                .iter()
                .any(|r| r.match_id == record.match_id),
            "{pid}"
        );
    }
    assert_eq!(
        record.participants(),
        vec![ProfileId(9960), ProfileId(9961)],
        "the COM is nobody"
    );
    // Counted once for the community, and the COM is in nobody's record.
    assert_eq!(team_free_match_num(&net.settings, 7), Some(1));
    for pid in [9960, 9961] {
        assert_eq!(
            pes2013_commu_stats::played(&net.settings, pid),
            Vec::<i64>::new(),
            "{pid}"
        );
        assert_eq!(tally(&net.settings, pid, 0), Tally::default(), "{pid}");
    }
}

/// The community record's `team_free_match_num`, as a record carrying
/// `commu_id` is filled on its way out.
fn team_free_match_num(settings: &PlayerSettings, commu_id: i64) -> Option<i64> {
    let mut record = KvMessage::new();
    record
        .set_num("commu_id", commu_id)
        .set_num("team_free_match_num", 0);
    pes2013_commu_reads::fill_record(settings, &mut record);
    record.num("team_free_match_num")
}

/// Two multi-player free matches in one community's sessions count two; a
/// match in another community's session counts for that one.
#[test]
fn each_multi_player_free_match_counts_once_for_its_community() {
    let mut net = Net::new();
    for base in [9970, 9980] {
        let (members, _) = meet(&mut net, base, 2);
        for &conn in &members {
            net.send(conn, "CMD_ENTRY_GAME", 30, |m| {
                m.set_text("entry", "TRUE");
            });
        }
        net.send(members[0], "CMD_SET_GAMEMEMBERENV", 40, |m| {
            let entry = |pid: i64, side: &str| {
                let mut e = KvMessage::new();
                e.set_num("pid", pid)
                    .set_text("side", side)
                    .set_text("sideLeader", "YES");
                e
            };
            m.set_list(
                "envlist",
                vec![entry(base as i64, "HOME"), entry(base as i64 + 1, "AWAY")],
            )
            .set_num("list_num", 2);
        });
        for (phase, rqid) in [("1ST", 41), ("END", 42)] {
            net.send(members[0], "CMD_CHANGE_GAMEPHASE", rqid, |m| {
                m.set_text("phase", phase);
            });
        }
        for &conn in &members {
            assert_eq!(
                one(&net.take(conn), "CMD_WATCH_GAMEADDPOINT").text("gameend_reason"),
                Some("NORMAL_END")
            );
        }
        for (i, &conn) in members.iter().enumerate() {
            net.send(conn, "CMD_LEAVE_GAME", 50, |m| {
                m.set_num("pid", base as i64 + i as i64);
            });
        }
    }
    assert_eq!(net.completed.len(), 2);
    assert_eq!(team_free_match_num(&net.settings, 7), Some(2));
    assert_eq!(team_free_match_num(&net.settings, 8), Some(0));
    // Two members on opposite sides of a multi-player free match did not
    // play each other's head-to-head.
    assert_eq!(tally(&net.settings, 9970, 9971), Tally::default());
}

/// An Inter Community Match (`TEAM_RANK_MATCH`, the overlay's "Join an Inter
/// Community Match Session"): two members of community 7 and two of
/// community 8 each meet in a session, all at home, and start its match.
/// Each session's owner then searches with the session's room
/// (`CMD_START_WIDGET_MATCHING`, READ: `0x683950` gives the widget machine
/// the session's `room_id` and marks its owner, and only that member sends
/// the start, `0x6a5b00`), and the two are paired: every member of both is
/// told who plays on which side, the match is played in the home team's
/// room, and the result counts for both communities.
#[test]
fn an_inter_community_match_counts_for_both_communities() {
    let mut net = Net::new();
    let (home, home_room) = meet_in(&mut net, 9500, 2, "TEAM_RANK_MATCH", 7);
    let (away, away_room) = meet_in(&mut net, 9510, 2, "TEAM_RANK_MATCH", 8);
    assert_ne!(home_room, away_room);
    let everyone: Vec<ConnId> = home.iter().chain(away.iter()).copied().collect();

    for round in 0..2 {
        // Start Match on every screen of both sessions: each is set up.
        for &conn in &everyone {
            net.send(conn, "CMD_ENTRY_GAME", 30, |m| {
                m.set_text("entry", "TRUE").set_text("side", "HOME");
            });
        }
        for &conn in &everyone {
            let got = net.take(conn);
            assert!(
                got.iter()
                    .any(|m| m.command() == Some("CMD_WATCH_ROOMSTATE_SESSION")
                        && m.text("state") == Some("SETENV")),
                "round {round}: {got:?}"
            );
        }

        // A session of the same community is not an opponent.
        if round == 0 {
            let (same, _) = meet_in(&mut net, 9520, 2, "TEAM_RANK_MATCH", 7);
            for &conn in &same {
                net.send(conn, "CMD_ENTRY_GAME", 30, |m| {
                    m.set_text("entry", "TRUE").set_text("side", "HOME");
                });
            }
            net.send(same[0], "CMD_START_WIDGET_MATCHING", 31, |m| {
                m.set_num("room_id", 0);
            });
            net.send(home[0], "CMD_START_WIDGET_MATCHING", 32, |m| {
                m.set_num("room_id", home_room);
            });
            for &conn in home.iter().chain(same.iter()) {
                let got = net.take(conn);
                assert!(
                    got.iter()
                        .all(|m| m.text("matching_state") != Some("FOUND")),
                    "one community's two teams were paired: {got:?}"
                );
            }
            // Out of the way again: that session's owner cancels.
            net.send(same[0], "CMD_CANCEL_WIDGET_MATCHING", 33, |m| {
                m.set_num("pid", 9520).set_num("room_id", 0);
            });
            net.take(same[0]);
        } else {
            net.send(home[0], "CMD_START_WIDGET_MATCHING", 32, |m| {
                m.set_num("room_id", home_room);
            });
            assert_eq!(
                one(&net.take(home[0]), "CMD_START_WIDGET_MATCHING").text("result"),
                Some("NOERR")
            );
        }
        net.send(away[0], "CMD_START_WIDGET_MATCHING", 34, |m| {
            m.set_num("room_id", away_room);
        });
        for &conn in &everyone {
            let got = net.take(conn);
            let found = one(&got, "CMD_WATCH_WIDGET_MATCHING_RES");
            assert_eq!(found.text("matching_state"), Some("FOUND"), "round {round}");
            let users: Vec<(i64, String)> = found
                .list("teamrank_user_list")
                .expect("users")
                .iter()
                .map(|u| (u.num("pid").unwrap(), u.text("side").unwrap().to_string()))
                .collect();
            assert_eq!(
                users,
                [
                    (9500, "HOME"),
                    (9501, "HOME"),
                    (9510, "AWAY"),
                    (9511, "AWAY")
                ]
                .map(|(p, s)| (p, s.to_string()))
                .to_vec()
            );
        }

        // The home owner hosts: one leader a side, then a match the away
        // team wins. Every member of both teams is sent the result.
        net.send(home[0], "CMD_SET_GAMEMEMBERENV", 40, |m| {
            let entry = |pid: i64, side: &str, leader: &str| {
                let mut e = KvMessage::new();
                e.set_num("pid", pid)
                    .set_text("side", side)
                    .set_text("sideLeader", leader);
                e
            };
            m.set_list(
                "envlist",
                vec![
                    entry(9500, "HOME", "YES"),
                    entry(9501, "HOME", "NO"),
                    entry(9510, "AWAY", "YES"),
                    entry(9511, "AWAY", "NO"),
                ],
            )
            .set_num("list_num", 4);
        });
        net.send(home[0], "CMD_CHANGE_GAMEPHASE", 41, |m| {
            m.set_text("phase", "1ST");
        });
        net.send(home[0], "CMD_ADD_SCORE", 42, |m| {
            m.set_text("goal_side", "AWAY")
                .set_text("goal_player_side", "AWAY");
        });
        net.send(home[0], "CMD_CHANGE_GAMEPHASE", 43, |m| {
            m.set_text("phase", "END");
        });
        for &conn in &everyone {
            let got = net.take(conn);
            assert_eq!(
                one(&got, "CMD_WATCH_GAMEADDPOINT").text("winner_side"),
                Some("WINNER_AWAY"),
                "round {round}"
            );
        }

        // Each member goes back to its own session's screen.
        for (i, &conn) in everyone.iter().enumerate() {
            let pid = [9500, 9501, 9510, 9511][i];
            net.send(conn, "CMD_LEAVE_GAME", 50, |m| {
                m.set_num("pid", pid);
            });
            assert_eq!(
                one(&net.take(conn), "CMD_WATCH_ROOMSTATE_SESSION").text("state"),
                Some("ROOM_MENU_WAITING")
            );
        }
    }

    // Two matches, both recorded with all four on their sides.
    assert_eq!(net.completed.len(), 2);
    for record in &net.completed {
        assert_eq!(
            (record.home.profile, record.away.profile),
            (ProfileId(9500), ProfileId(9510))
        );
        assert_eq!(record.side_of(ProfileId(9511)), Some(Side::Away));
        assert_eq!(record.verdict_for(ProfileId(9511)), Some(Verdict::Won));
        assert_eq!(record.verdict_for(ProfileId(9501)), Some(Verdict::Lost));
        assert!(!record.ranked);
    }
    // The away community won both; the home one lost both.
    assert_eq!(
        pes2013_commu_stats::inter_community_tally(&net.settings, 8),
        Tally {
            win: 2,
            draw: 0,
            lose: 0
        }
    );
    assert_eq!(
        pes2013_commu_stats::inter_community_tally(&net.settings, 7),
        Tally {
            win: 0,
            draw: 0,
            lose: 2
        }
    );
    let record = |commu_id: i64| {
        let mut r = KvMessage::new();
        r.set_num("commu_id", commu_id)
            .set_num("team_rank_match_num", 0)
            .set_num("win_average", 0);
        pes2013_commu_reads::fill_record(&net.settings, &mut r);
        (r.num("team_rank_match_num"), r.num("win_average"))
    };
    // The record shows `win_average` / 100 as a percentage (READ, 0x6b10c9).
    assert_eq!(record(8), (Some(2), Some(10_000)));
    assert_eq!(record(7), (Some(2), Some(0)));
    // An Inter Community Match is nobody's 1 VS 1 record, nor a free match.
    assert_eq!(tally(&net.settings, 9500, 9510), Tally::default());
    assert_eq!(team_free_match_num(&net.settings, 7), Some(0));
}

/// Test only (`World::set_phantom_session_members`): one console per
/// community. Each community session lists a phantom member after the real
/// one, so Start Session is taken with one console (the client refuses fewer
/// than two listed members, READ `0xb50bb0`); the phantom is always ready
/// and entered, the two sessions are paired across communities, and the
/// match is recorded for the two real members alone.
#[test]
fn phantom_members_let_one_console_per_community_play() {
    let mut net = Net::new();
    net.world.set_phantom_session_members(true);
    let phantom = |room: i64| i64::from(pes_world::world::PHANTOM_PID_BASE) + room;
    let mut teams = Vec::new();
    for (base, community) in [(9700u64, 7), (9710, 8)] {
        let conn = net.seat(base);
        let room = net
            .join_kind(conn, 10, "TEAM_RANK_MATCH", community)
            .num("room_id")
            .expect("room_id");
        net.send(conn, MEMBERS, 11, |m| {
            m.set_num("room_id", room);
        });
        let list = net.take(conn);
        let list = one(&list, MEMBERS);
        assert_eq!(
            listed(list),
            [
                (base as i64, "HOME".to_string()),
                (phantom(room), "HOME".to_string())
            ]
        );
        assert_eq!(list.num("roomplayer_list_num"), Some(2));
        net.send(conn, "CMD_START_SESSION", 12, |_| {});
        assert_eq!(
            one(&net.take(conn), "CMD_START_SESSION").text("result"),
            Some("NOERR")
        );
        net.send(conn, "CMD_READY_START_SESSION", 13, |m| {
            m.set_num("pid", base as i64);
        });
        assert_eq!(
            one(&net.take(conn), "CMD_WATCH_READY_START_SESSION").text("result"),
            Some("NOERR")
        );
        net.send(conn, "CMD_ENTRY_GAME", 30, |m| {
            m.set_text("entry", "TRUE").set_text("side", "HOME");
        });
        let got = net.take(conn);
        assert!(
            got.iter().any(|m| m.text("state") == Some("SETENV")),
            "{got:?}"
        );
        teams.push((conn, room));
    }
    for (i, (conn, room)) in teams.iter().enumerate() {
        net.send(*conn, "CMD_START_WIDGET_MATCHING", 31 + i as i64, |m| {
            m.set_num("room_id", *room);
        });
    }
    for (conn, _) in &teams {
        let got = net.take(*conn);
        assert_eq!(
            one(&got, "CMD_WATCH_WIDGET_MATCHING_RES").text("matching_state"),
            Some("FOUND")
        );
    }
    let (home, away) = (teams[0].0, teams[1].0);
    net.send(home, "CMD_SET_GAMEMEMBERENV", 40, |m| {
        let entry = |pid: i64, side: &str| {
            let mut e = KvMessage::new();
            e.set_num("pid", pid)
                .set_text("side", side)
                .set_text("sideLeader", "YES");
            e
        };
        m.set_list("envlist", vec![entry(9700, "HOME"), entry(9710, "AWAY")])
            .set_num("list_num", 2);
    });
    net.send(home, "CMD_CHANGE_GAMEPHASE", 41, |m| {
        m.set_text("phase", "1ST");
    });
    net.send(home, "CMD_ADD_SCORE", 42, |m| {
        m.set_text("goal_side", "HOME")
            .set_text("goal_player_side", "HOME");
    });
    net.send(home, "CMD_CHANGE_GAMEPHASE", 43, |m| {
        m.set_text("phase", "END");
    });
    net.take(home);
    net.take(away);
    assert_eq!(net.completed.len(), 1);
    let record = &net.completed[0];
    assert_eq!(
        (record.home.profile, record.away.profile),
        (ProfileId(9700), ProfileId(9710))
    );
    assert_eq!(record.side_of(ProfileId(phantom(teams[0].1) as i32)), None);
    assert_eq!(
        pes2013_commu_stats::inter_community_tally(&net.settings, 7),
        Tally {
            win: 1,
            draw: 0,
            lose: 0
        }
    );
    assert_eq!(
        pes2013_commu_stats::inter_community_tally(&net.settings, 8),
        Tally {
            win: 0,
            draw: 0,
            lose: 1
        }
    );
    // The session screen's Season row is the standing's `team_match_stats`
    // (READ, `0x61c1f0`), and a member's contribution carries its own.
    let ask = |pid: i64, commu: i64, msg: &str| {
        let none = |_| None;
        let asker = pes2013_commu_reads::Asker {
            conn: None,
            player: Some(pid),
            store: &net.settings,
            city_record: &none,
        };
        let request =
            KvMessage::parse_payload(&format!("rqid=7,commu_id={commu},season=1,msg=\"{msg}\""));
        pes2013_commu_reads::answer(&request, &asker).expect("answered")
    };
    let stats = |reply: &KvMessage, list: &str| {
        let row = reply.list(list).expect("list")[0]
            .list("team_match_stats")
            .expect("team_match_stats")[0]
            .clone();
        (
            row.num("win_count"),
            row.num("draw_count"),
            row.num("lose_count"),
        )
    };
    assert_eq!(
        stats(&ask(9700, 7, "CMD_GET_COMMU_TOTALRESULT"), "commu_data"),
        (Some(1), Some(0), Some(0))
    );
    assert_eq!(
        stats(&ask(9710, 8, "CMD_GET_COMMU_TOTALRESULT"), "commu_data"),
        (Some(0), Some(0), Some(1))
    );
    assert_eq!(
        stats(
            &ask(9710, 8, "CMD_GET_COMMU_CONTRIBUTIONRESULT"),
            "contribution_data"
        ),
        (Some(0), Some(0), Some(1))
    );
}

/// Without the switch a community session of one console stays one member,
/// and its start is refused.
#[test]
fn without_phantoms_one_console_cannot_start() {
    let mut net = Net::new();
    let conn = net.seat(9800);
    let room = net
        .join_kind(conn, 10, "TEAM_RANK_MATCH", 7)
        .num("room_id")
        .expect("room_id");
    net.send(conn, MEMBERS, 11, |m| {
        m.set_num("room_id", room);
    });
    assert_eq!(listed(one(&net.take(conn), MEMBERS)).len(), 1);
    net.send(conn, "CMD_START_SESSION", 12, |_| {});
    assert_eq!(
        one(&net.take(conn), "CMD_START_SESSION").text("result"),
        Some("ERR_PLAYERISNOTENOUGH")
    );
}

/// Four members (home: 0 and 2, away: 1 and 3; 0 and 1 lead) enter, the host
/// names the sides and the first half starts. Returns the members.
fn team_match_under_way(net: &mut Net, base: u64) -> Vec<ConnId> {
    let n = 4;
    let (members, _room) = meet(net, base, n);
    let sides = [Side::Home, Side::Away, Side::Home, Side::Away];
    for (i, &conn) in members.iter().enumerate() {
        net.send(conn, "CMD_ENTRY_GAME", 30, |m| {
            m.set_text("entry", "TRUE")
                .set_text("side", side_text(sides[i]));
        });
    }
    net.send(members[0], "CMD_SET_GAMEMEMBERENV", 40, |m| {
        let env = (0..n)
            .map(|j| {
                let mut e = KvMessage::new();
                e.set_text("sideLeader", if j < 2 { "YES" } else { "NO" })
                    .set_text("side", side_text(sides[j]))
                    .set_num("pid", (base + j as u64) as i64);
                e
            })
            .collect();
        m.set_list("envlist", env).set_num("list_num", n as i64);
    });
    net.send(members[0], "CMD_CHANGE_GAMEPHASE", 41, |m| {
        m.set_text("phase", "1ST");
    });
    for &conn in &members {
        net.take(conn);
    }
    members
}

/// The result push a member was sent, if one: winner and reason.
fn result_of(net: &mut Net, conn: ConnId) -> Option<(String, String)> {
    net.take(conn)
        .iter()
        .find(|m| m.command() == Some("CMD_WATCH_GAMEADDPOINT"))
        .map(|m| {
            (
                m.text("winner_side").unwrap_or_default().to_string(),
                m.text("gameend_reason").unwrap_or_default().to_string(),
            )
        })
}

#[test]
fn a_teammate_dropping_does_not_end_the_match_and_a_whole_team_dropping_forfeits_it_to_the_other() {
    let base = 9700;
    let mut net = Net::new();
    let m = team_match_under_way(&mut net, base);
    let pid = |i: usize| ProfileId((base + i as u64) as i32);

    // The home side's other member drops: the match plays on for all.
    net.apply(Command::Disconnected { conn: m[2] });
    for &conn in &m[..2] {
        assert_eq!(result_of(&mut net, conn), None);
    }
    assert!(net.completed.is_empty(), "no result for one teammate");

    // Its leader drops too, so the whole side is gone: the win is the away
    // side's, never a home player's.
    net.apply(Command::Disconnected { conn: m[0] });
    for &conn in &[m[1], m[3]] {
        assert_eq!(
            result_of(&mut net, conn),
            Some(("WINNER_AWAY".into(), "DISCONN_FORFEITED".into()))
        );
    }
    let record = &net.completed[0];
    assert_eq!(record.winner, Some(Side::Away));
    assert_eq!(record.verdict_for(pid(3)), Some(Verdict::Won));
    assert_eq!(record.verdict_for(pid(2)), Some(Verdict::Lost));
    // Both who left are charged, and neither who stayed is.
    let mut charged = net.abandoned.clone();
    charged.sort();
    assert_eq!(charged, vec![pid(0), pid(2)]);
}

#[test]
fn a_leader_dropping_with_a_teammate_still_in_does_not_forfeit() {
    let base = 9710;
    let mut net = Net::new();
    let m = team_match_under_way(&mut net, base);
    net.apply(Command::Disconnected { conn: m[1] });
    assert!(net.completed.is_empty());
    for &conn in &[m[0], m[2], m[3]] {
        assert_eq!(result_of(&mut net, conn), None);
    }
    // The last of the away side going wins it for home.
    net.apply(Command::Disconnected { conn: m[3] });
    assert_eq!(net.completed[0].winner, Some(Side::Home));
    for &conn in &[m[0], m[2]] {
        assert_eq!(
            result_of(&mut net, conn),
            Some(("WINNER_HOME".into(), "DISCONN_FORFEITED".into()))
        );
    }
}

#[test]
fn a_member_giving_up_forfeits_its_whole_team_and_everyone_still_connected_is_told() {
    let base = 9720;
    let mut net = Net::new();
    let m = team_match_under_way(&mut net, base);
    let pid = |i: usize| ProfileId((base + i as u64) as i32);

    // An away member drops earlier; then a home member who leads nothing
    // gives up.
    net.apply(Command::Disconnected { conn: m[3] });
    net.send(m[2], "CMD_SEND_GIVEUP", 60, |f| {
        f.set_num("pid", (base + 2) as i64);
    });
    // Everyone left in the room is sent the result, the quitter included.
    for &conn in &m[..3] {
        assert_eq!(
            result_of(&mut net, conn),
            Some(("WINNER_AWAY".into(), "GIVEUP".into())),
            "{conn:?}"
        );
    }
    assert_eq!(net.completed.len(), 1);
    assert_eq!(net.completed[0].winner, Some(Side::Away));
    // Only those who left before the end are charged: the one who dropped
    // and the one who gave up.
    let mut charged = net.abandoned.clone();
    charged.sort();
    assert_eq!(charged, vec![pid(2), pid(3)]);
}

fn enter_all(net: &mut Net, members: &[ConnId]) {
    for &conn in members {
        net.send(conn, "CMD_ENTRY_GAME", 30, |m| {
            m.set_text("entry", "TRUE").set_text("side", "HOME");
        });
    }
    for &conn in members {
        net.take(conn);
    }
}

fn search(net: &mut Net, owner: ConnId, room: i64) -> Vec<KvMessage> {
    net.send(owner, "CMD_START_WIDGET_MATCHING", 60, |m| {
        m.set_num("room_id", room);
    });
    net.take(owner)
}

fn found(messages: &[KvMessage]) -> bool {
    messages
        .iter()
        .any(|m| m.text("matching_state") == Some("FOUND"))
}

/// Community matches pair a team with a team of the same size: 2 against 2,
/// never 2 against 3, however long the 3 has waited.
#[test]
fn community_teams_are_paired_only_with_a_team_of_the_same_size() {
    let mut net = Net::new();
    let (two, two_room) = meet_in(&mut net, 9800, 2, "TEAM_RANK_MATCH", 7);
    let (three, three_room) = meet_in(&mut net, 9810, 3, "TEAM_RANK_MATCH", 8);
    let (other_two, other_room) = meet_in(&mut net, 9820, 2, "TEAM_RANK_MATCH", 9);
    for team in [&two, &three, &other_two] {
        enter_all(&mut net, team);
    }

    search(&mut net, three[0], three_room);
    let mut got = search(&mut net, two[0], two_room);
    for &c in two.iter().chain(three.iter()) {
        got.extend(net.take(c));
    }
    assert!(!found(&got), "2 against 3 was paired: {got:?}");

    // A second team of two arrives: it is the one the first pairs with, the
    // 3 still waiting.
    let starter = search(&mut net, other_two[0], other_room);
    assert!(found(&starter), "{starter:?}");
    for &c in two.iter().chain(other_two[1..].iter()) {
        assert!(found(&net.take(c)), "{c:?}");
    }
    for &c in &three {
        assert!(!found(&net.take(c)), "the 3 was pulled into a pairing");
    }
}

/// A search that is refused (a member who is not the owner asks, or the owner
/// asks twice) leaves the team able to search again once it cancels.
#[test]
fn a_team_can_search_again_after_a_search_was_refused() {
    let mut net = Net::new();
    let (team, room) = meet_in(&mut net, 9830, 2, "TEAM_RANK_MATCH", 7);
    let (rival, rival_room) = meet_in(&mut net, 9840, 2, "TEAM_RANK_MATCH", 8);
    enter_all(&mut net, &team);
    enter_all(&mut net, &rival);

    // The other member is not the owner.
    let refused = search(&mut net, team[1], room);
    assert_eq!(
        one(&refused, "CMD_START_WIDGET_MATCHING").text("result"),
        Some("ERR_NOTROOMOWNER")
    );
    // The owner's first search is accepted, its second refused.
    let first = search(&mut net, team[0], room);
    assert_eq!(
        one(&first, "CMD_START_WIDGET_MATCHING").text("result"),
        Some("NOERR")
    );
    let again = search(&mut net, team[0], room);
    assert_ne!(
        one(&again, "CMD_START_WIDGET_MATCHING").text("result"),
        Some("NOERR")
    );
    // Cancelling and asking again is accepted, and finds the rival.
    net.send(team[0], "CMD_CANCEL_WIDGET_MATCHING", 61, |m| {
        m.set_num("pid", 9830).set_num("room_id", room);
    });
    net.take(team[0]);
    let third = search(&mut net, team[0], room);
    assert_eq!(
        one(&third, "CMD_START_WIDGET_MATCHING").text("result"),
        Some("NOERR")
    );
    let starter = search(&mut net, rival[0], rival_room);
    assert!(found(&starter), "{starter:?}");
    for &c in team.iter().chain(rival[1..].iter()) {
        assert!(found(&net.take(c)), "{c:?}");
    }
}

/// A multi-player free match that ends in a forfeit counts for its community
/// as one that was played out does.
#[test]
fn a_forfeited_community_match_counts_on_the_community_table() {
    let base = 9850;
    let mut net = Net::new();
    let m = team_match_under_way(&mut net, base);
    assert_eq!(team_free_match_num(&net.settings, 7), Some(0));
    net.apply(Command::Disconnected { conn: m[0] });
    net.apply(Command::Disconnected { conn: m[2] });
    assert_eq!(
        result_of(&mut net, m[1]),
        Some(("WINNER_AWAY".into(), "DISCONN_FORFEITED".into()))
    );
    assert_eq!(team_free_match_num(&net.settings, 7), Some(1));
}
