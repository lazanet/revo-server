//! PES 2013's competition league through the real lobby chain, a real World
//! and SQLite: players list and enter a cup, name their teams, are told the
//! count and the start, read the bracket and their pairing, play the tie in
//! the room the World opened, and hear the result; a cup half played survives
//! a restart.

use std::collections::HashMap;

use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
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
    links: HashMap<ConnId, LobbyProfile>,
    render: LobbyProfile,
    parked: HashMap<ConnId, Parked>,
    inbox: HashMap<ConnId, Vec<KvMessage>>,
    events: Vec<Event>,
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

fn service() -> LobbyProfile {
    LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default())
}

impl Net {
    fn new() -> Self {
        Self::with_world(World::new([LobbyConfig {
            id: LobbyId(1),
            name: "Open Community".into(),
            capacity: 20,
            max_rooms: 8,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: Title::Pes2013,
        }]))
    }

    fn with_world(world: World) -> Self {
        Self {
            world,
            links: HashMap::new(),
            render: service(),
            parked: HashMap::new(),
            inbox: HashMap::new(),
            events: Vec::new(),
        }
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
                self.inbox.entry(to).or_default().extend(decode_all(&out));
            }
        }
    }

    /// Signed in with a player chosen, and in no lobby: the competition menus
    /// are reached from the online menu.
    fn seat(&mut self, n: u64) -> ConnId {
        let conn = ConnId(n);
        let id = n as u32;
        self.links.insert(conn, service());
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
            self.inbox
                .entry(conn)
                .or_default()
                .extend(decode_all(&direct));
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

    /// Ask, and return the one answer.
    fn ask(
        &mut self,
        conn: ConnId,
        command: &str,
        rqid: i64,
        fields: impl FnOnce(&mut KvMessage),
    ) -> KvMessage {
        self.send(conn, command, rqid, fields);
        let got = self.take(conn);
        let m = one(&got, command).clone();
        assert_eq!(
            m.num("rqid"),
            Some(rqid),
            "{command} answers its request: {m:?}"
        );
        m
    }

    fn join(&mut self, conn: ConnId, compe: i64, rqid: i64) -> KvMessage {
        self.ask(conn, "CMD_JOIN_COMPLG", rqid, |m| {
            m.set_num("compe_id", compe);
            m.set_text("is_entry", "YES");
        })
    }

    /// `CMD_SET_COMPLG_TEAM` as the client writes it (`0x5b5c50`), trailing
    /// comma and all.
    fn set_team(&mut self, conn: ConnId, team: u16, rqid: i64) {
        self.send(conn, "CMD_SET_COMPLG_TEAM", rqid, |m| {
            let body = format!(
                "team_id={team},team_name=\"Team {team}\",member_num=2,member=[{{gameplayer_id=7{team},uniform_number=9,injury_data={{part=0,symptom=0,level=0,level_no_self_conscious=0}},injury_all=0,injury_one=0,now_yellow_card_count=0,now_red_card_count=0,goal=0,assist=0,total_yellow_card=0,total_red_card=0,tiredness=3}},{{gameplayer_id=8{team},uniform_number=10,injury_data={{part=0,symptom=0,level=0,level_no_self_conscious=0}},injury_all=0,injury_one=0,now_yellow_card_count=0,now_red_card_count=0,goal=0,assist=0,total_yellow_card=0,total_red_card=0,tiredness=4}},]"
            );
            for (k, v) in KvMessage::parse_payload(&body).iter() {
                match v {
                    pes_proto::KvValue::Number(n) => {
                        m.set_num(k, *n);
                    }
                    pes_proto::KvValue::Text(t) => {
                        m.set_text(k, t);
                    }
                    pes_proto::KvValue::List(l) => {
                        m.set_list(k, l.clone());
                    }
                    _ => {}
                }
            }
        });
    }

    /// One qualifying match as the clients play it (observed order): both
    /// search with `type="COMPE"` ("To Next Match"), both answer the member
    /// notice and accept, and `home` reports the sides and the goals.
    fn qualifier(&mut self, home: ConnId, away: ConnId, goals: (u32, u32), rqid: i64) {
        for (c, r) in [(home, rqid), (away, rqid + 1)] {
            self.send(c, "MSG_QUICK_REQ_MATCHING_START_NTL", r, |m| {
                m.set_text("type", "COMPE");
                m.set_text("game_time", "GT05");
                m.set_num("player_num", 2);
            });
        }
        for c in [home, away] {
            self.send(c, "MSG_QUICK_MATCH_MEMBER_REPLY_NTL", rqid + 2, |_| {});
            self.send(c, "MSG_QUICK_ACCEPT_MATCH_OFFER_NTL", rqid + 3, |_| {});
        }
        let entry = |c: ConnId, side: &str| {
            let mut e = KvMessage::new();
            e.set_text("sideLeader", "YES")
                .set_text("side", side)
                .set_num("pid", c.0 as i64);
            e
        };
        let envlist = vec![entry(home, "HOME"), entry(away, "AWAY")];
        self.send(home, "CMD_SET_GAMEMEMBERENV", rqid + 4, |m| {
            m.set_list("envlist", envlist);
            m.set_num("list_num", 2);
        });
        self.send(home, "CMD_CHANGE_GAMEPHASE", rqid + 5, |m| {
            m.set_text("phase", "1ST");
        });
        for (side, n) in [("HOME", goals.0), ("AWAY", goals.1)] {
            for _ in 0..n {
                self.send(home, "CMD_ADD_SCORE", rqid + 6, |m| {
                    m.set_text("goal_side", side);
                });
            }
        }
        self.send(home, "CMD_CHANGE_GAMEPHASE", rqid + 7, |m| {
            m.set_text("phase", "END");
        });
    }

    /// Lines of the qualifying table, asked as the client asks (`0x5b9620`).
    fn pre_results(
        &mut self,
        conn: ConnId,
        compe: i64,
        start: i64,
        count: i64,
        pid: i64,
        rqid: i64,
    ) -> KvMessage {
        self.ask(conn, "CMD_GET_COMPLG_PRE_RESULTS", rqid, |m| {
            m.set_num("compe_id", compe);
            m.set_num("start_rank", start);
            m.set_num("get_count", count);
            m.set_num("get_pid", pid);
            m.set_num("get_cl_pid", 0);
        })
    }

    /// The tie `reporter` is in, `goal_side` scoring once.
    fn play(&mut self, reporter: ConnId, goal_side: &str, rqid: i64) {
        self.send(reporter, "CMD_CHANGE_GAMEPHASE", rqid, |m| {
            m.set_text("phase", "1ST");
        });
        self.send(reporter, "CMD_ADD_SCORE", rqid + 1, |m| {
            m.set_text("goal_side", goal_side);
        });
        self.send(reporter, "CMD_CHANGE_GAMEPHASE", rqid + 2, |m| {
            m.set_text("phase", "END");
        });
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

fn pids(list: &[KvMessage], key: &str) -> Vec<i64> {
    list.iter().map(|m| m.num(key).expect(key)).collect()
}

#[test]
fn two_players_enter_a_cup_play_it_and_hear_the_result() {
    let mut net = Net::new();
    let (a, b) = (net.seat(9101), net.seat(9102));

    let kinds = net.ask(a, "CMD_GET_COMPLG_KIND_LIST", 1, |m| {
        m.set_text("compe_mode", "NORMAL");
    });
    assert_eq!(kinds.num("compe_kind_num"), Some(1));
    assert_eq!(
        kinds.list("compe_kind_list").unwrap()[0].text("compe_kind"),
        Some("KONAMI_CHAMPIONSHIP")
    );

    let list = net.ask(a, "CMD_GET_COMPLG_LIST", 2, |m| {
        m.set_text("compe_list_kind", "NOW_PLAY");
        m.set_text("compe_kind", "KONAMI_CHAMPIONSHIP");
        m.set_text("compe_mode", "NORMAL");
    });
    assert_eq!(
        (list.num("compe_num"), list.text("compe_list_kind")),
        (Some(4), Some("NOW_PLAY"))
    );
    let cup = &list.list("compe_list").unwrap()[0];
    assert_eq!(
        (
            cup.num("compe_id"),
            cup.num("player_capacity"),
            cup.num("player_num")
        ),
        (Some(1), Some(2), Some(0))
    );
    assert_eq!(cup.text("status"), Some("ENTRY"));
    assert_eq!(
        cup.array("entry_limit_skill_level").map(<[_]>::len),
        Some(6)
    );

    let past = net.ask(a, "CMD_GET_COMPLG_LIST", 3, |m| {
        m.set_text("compe_list_kind", "OLD_ALL");
        m.set_text("compe_kind", "KONAMI_CHAMPIONSHIP");
        m.set_text("compe_mode", "NORMAL");
    });
    assert_eq!(
        (past.num("compe_num"), past.text("compe_list_kind")),
        (Some(0), Some("OLD_ALL"))
    );

    let info = net.ask(a, "CMD_GET_COMPLG_INFO", 4, |m| {
        m.set_num("compe_id", 1);
    });
    let data = info.record("compe_data").expect("compe_data");
    assert_eq!(data.num("compe_id"), Some(1));
    let teams = data.array("useable_team_id").map(<[_]>::len);
    assert!(
        teams.is_some_and(|n| n > 0) && teams == data.num("useable_team_size").map(|n| n as usize)
    );
    assert_eq!(data.array("gametime").map(<[_]>::len), Some(3));
    assert!(
        data.get("ad_file_name").is_none(),
        "an ad file name makes the client download it"
    );
    let missing = net.ask(a, "CMD_GET_COMPLG_INFO", 5, |m| {
        m.set_num("compe_id", 99);
    });
    assert_eq!(missing.text("result"), Some("ERR_COMPE_NOTFOUND"));

    assert_eq!(
        net.ask(a, "CMD_GET_COMPLG_MYENTRY_COMPEID", 6, |_| {})
            .num("compe_id"),
        Some(0)
    );
    let entered = net.join(a, 1, 7);
    assert_eq!(
        (entered.text("result"), entered.text("is_select_team")),
        (Some("NOERR"), Some("NO")),
        "no team yet: the client must choose one"
    );
    assert_eq!(
        net.ask(a, "CMD_GET_COMPLG_MYENTRY_COMPEID", 8, |_| {})
            .num("compe_id"),
        Some(1)
    );
    let none_yet = net.ask(a, "CMD_GET_COMPLG_TEAM_DATA", 9, |m| {
        m.set_num("pid", 9101);
    });
    assert_eq!(
        (
            none_yet.num("team_id"),
            none_yet.num("member_num"),
            none_yet.text("name")
        ),
        (Some(0), Some(0), Some("p9101"))
    );
    net.set_team(a, 101, 10);
    assert_eq!(
        one(&net.take(a), "CMD_SET_COMPLG_TEAM").text("result"),
        Some("NOERR")
    );
    let count = net.ask(a, "CMD_REQWATCH_COMPLG_PLAYERNUM", 11, |_| {});
    assert_eq!(count.num("player_num"), Some(1));

    // A second entrant: the first is pushed the new count under its watch.
    assert_eq!(net.join(b, 1, 20).text("is_select_team"), Some("NO"));
    let pushed = net.take(a);
    let pushed = one(&pushed, "CMD_REQWATCH_COMPLG_PLAYERNUM");
    assert_eq!(
        (pushed.num("player_num"), pushed.num("rqid")),
        (Some(2), Some(11))
    );
    net.set_team(b, 102, 21);
    // Both teams named: the qualifying round is under way, and nobody is
    // started on a playoff or told they are out before they play.
    for c in [a, b] {
        let got = net.take(c);
        for push in ["CMD_WATCH_COMPLG_MATCH_START", "CMD_WATCH_COMPLG_END"] {
            assert!(
                got.iter().all(|m| m.command() != Some(push)),
                "{push}: {got:?}"
            );
        }
    }
    let own = net.pre_results(a, 1, 0, 1, 9101, 24);
    assert_eq!(
        (
            own.num("rank_num"),
            own.num("rank_count"),
            own.text("compe_name")
        ),
        (Some(1), Some(2), Some("Two-Player Cup"))
    );
    let line = &own.list("rank_list").unwrap()[0];
    assert_eq!(
        (line.num("pid"), line.num("rank"), line.num("point")),
        (Some(9101), Some(1), Some(0))
    );
    assert_eq!(
        (
            line.text("is_qualifier"),
            line.num("team_id"),
            line.text("name")
        ),
        (Some("YES"), Some(101), Some("p9101"))
    );
    let info = net.ask(a, "CMD_GET_COMPLG_INFO", 25, |m| {
        m.set_num("compe_id", 1);
    });
    assert_eq!(
        info.record("compe_data").and_then(|d| d.text("status")),
        Some("ENTRY")
    );

    // Three qualifying matches through "To Next Match": a wins, a draw, b
    // wins 2-0. Level on points, b is ahead on goal difference.
    net.qualifier(a, b, (1, 0), 100);
    net.qualifier(a, b, (1, 1), 110);
    for c in [a, b] {
        assert!(
            net.take(c)
                .iter()
                .all(|m| m.command() != Some("CMD_WATCH_COMPLG_END")),
            "not over after two"
        );
    }
    let page = net.pre_results(b, 1, 1, 10, 0, 120);
    let lines = page.list("rank_list").unwrap();
    assert_eq!(pids(lines, "pid"), [9101, 9102]);
    assert_eq!(
        (
            lines[0].num("win_count"),
            lines[0].num("draw_count"),
            lines[0].num("point")
        ),
        (Some(1), Some(1), Some(4))
    );
    assert_eq!(
        (
            lines[1].num("score"),
            lines[1].num("loss"),
            lines[1].num("scorediff")
        ),
        (Some(1), Some(2), Some(-1))
    );
    net.qualifier(b, a, (2, 0), 130);
    for c in [a, b] {
        let got = net.take(c);
        assert_eq!(
            one(&got, "CMD_WATCH_COMPLG_END").text("end_kind"),
            Some("FINAL_ADVANCEMENT"),
            "{c:?}"
        );
        assert_eq!(
            one(&got, "CMD_WATCH_COMPLG_MATCH_START_TIME").text("is_waiting_time"),
            Some("FALSE")
        );
        assert_eq!(
            one(&got, "CMD_WATCH_COMPLG_MATCH_START").text("is_match_start"),
            Some("TRUE")
        );
    }
    let info = net.ask(a, "CMD_GET_COMPLG_INFO", 140, |m| {
        m.set_num("compe_id", 1);
    });
    assert_eq!(
        info.record("compe_data").and_then(|d| d.text("status")),
        Some("STARTED")
    );
    let unknown = net.join(b, 99, 23);
    assert_eq!(
        (unknown.text("result"), unknown.text("is_select_team")),
        (Some("ERR_COMPE_AFTER_ENTRYTIME"), Some("NO"))
    );
    let entered_again = net.join(a, 2, 22);
    assert_eq!(
        (
            entered_again.text("result"),
            entered_again.text("is_select_team")
        ),
        (Some("ERR_COMPE_JOIN_OTHERCOMPE"), Some("NO"))
    );

    let bracket = net.ask(a, "CMD_GET_COMPLG_TOURNAMENT", 30, |m| {
        m.set_num("compe_id", 1);
    });
    assert_eq!(
        (bracket.text("match_count"), bracket.num("player_list_num")),
        (Some("MATCH_4"), Some(2))
    );
    let players = bracket.list("player_list").unwrap();
    // Drawn by seed: b, first on the table, is home.
    assert_eq!(pids(players, "pid"), [9102, 9101]);
    assert_eq!(players[1].text("team_name"), Some("Team 101"));
    for (k, n) in [(1, 8), (2, 4), (3, 2), (4, 1)] {
        assert_eq!(
            bracket.list(&format!("game_result_{k}")).map(<[_]>::len),
            Some(n),
            "game_result_{k}"
        );
    }
    let last = &bracket.list("game_result_4").unwrap()[0];
    assert_eq!(
        (
            last.num("home_pid"),
            last.num("away_pid"),
            last.text("is_end")
        ),
        (Some(9102), Some(9101), Some("FALSE"))
    );

    let pairing = net.ask(b, "CMD_GET_COMPLG_PLAYOFF_MATCH_NTL", 31, |_| {});
    // The round is named at the top of the reply, where `0x5c0520` reads it.
    assert_eq!(
        (pairing.num("match_table_num"), pairing.text("match_count")),
        (Some(1), Some("MATCH_4"))
    );
    let tie = &pairing.list("match_table").unwrap()[0];
    let (home, away) = (tie.record("home").unwrap(), tie.record("away").unwrap());
    assert_eq!((home.num("pid"), away.num("pid")), (Some(9102), Some(9101)));
    assert_eq!(
        (home.num("team_id"), home.text("team_name")),
        (Some(102), Some("Team 102"))
    );
    for key in ["host_addr", "reflexive_addr", "relayed_addr"] {
        assert!(
            away.record(key)
                .and_then(|r| r.num("address_family"))
                .is_some(),
            "{key}"
        );
    }

    let squad = net.ask(a, "CMD_GET_COMPLG_TEAM_DATA", 32, |m| {
        m.set_num("pid", 9102);
    });
    assert_eq!(
        (squad.num("team_id"), squad.num("member_num")),
        (Some(102), Some(2))
    );
    let members = squad.list("member").unwrap();
    assert_eq!(pids(members, "gameplayer_id"), [7102, 8102]);
    assert_eq!(
        members[1]
            .record("injury_data")
            .and_then(|r| r.num("level")),
        Some(0)
    );

    // The final is played in the room the World opened for it: the away
    // side, a, scores once.
    net.play(a, "AWAY", 40);
    for c in [a, b] {
        let got = net.take(c);
        let end = one(&got, "CMD_WATCH_COMPLG_END_MATCH");
        assert_eq!(
            (end.text("end_kind"), end.num("win_pid")),
            (Some("NORMAL_END"), Some(9101)),
            "{c:?}"
        );
        assert_eq!(
            (end.text("is_draw"), end.text("is_pk")),
            (Some("FALSE"), Some("FALSE"))
        );
        assert_eq!(
            one(&got, "CMD_WATCH_COMPLG_END").text("end_kind"),
            Some("END_PLAYOFF"),
            "{c:?}"
        );
    }
    assert!(
        net.world.competitions().is_empty(),
        "the cup has its champion"
    );
    assert!(net.events.contains(&Event::CompetitionSaved {
        title: pes_proto::Title::Pes2013.as_str().to_string(),
        compe: 1,
        record: None
    }));
    // The room went with the tie.
    net.send(a, "CMD_ADD_SCORE", 50, |m| {
        m.set_text("goal_side", "HOME");
    });
    assert!(net
        .take(a)
        .iter()
        .all(|m| m.command() != Some("CMD_WATCH_COMPLG_END_MATCH")));

    // The closing screens, for the winner (a, 9101) and the player beaten in
    // a final decided by a goal (b, 9102), first live and then on a World
    // restarted with only what storage keeps of a finished cup.
    finished_cup_views(&mut net, a, b);
    let kept = net.world.finished_competitions().to_vec();
    assert_eq!(kept.len(), 1, "the finished cup is kept");
    let mut restarted = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open Community".into(),
        capacity: 20,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: Title::Pes2013,
    }]);
    restarted.restore_finished_competitions(kept);
    let mut net = Net::with_world(restarted);
    let (a, b) = (net.seat(9101), net.seat(9102));
    finished_cup_views(&mut net, a, b);
}

/// What PES 2013's closing screens ask a finished cup, and what each of the
/// two finalists is told. Field names and enumerations are READ from the
/// client (`pes2013_compe_views`); which value each shows is CHOSEN there.
fn finished_cup_views(net: &mut Net, winner: ConnId, loser: ConnId) {
    for (who, mine, rqid) in [(winner, "VICTORY", 60), (loser, "SECOND_PLACE", 70)] {
        let results = net.ask(who, "CMD_GET_COMPLG_PLAYOFF_RESULTS", rqid, |m| {
            m.set_num("compe_id", 1);
        });
        assert_eq!(results.text("result"), Some("NOERR"), "{who:?}");
        assert_eq!(results.text("my_result"), Some(mine), "{who:?}");
        assert_eq!(results.num("player_list_num"), Some(2), "{who:?}");
        for row in results.list("player_list").unwrap() {
            assert!(
                !row.text("name").unwrap_or("").is_empty()
                    && !row.text("team_name").unwrap_or("").is_empty(),
                "a result row names its player and team: {row:?}"
            );
        }
        let mine_rows = net.ask(who, "CMD_GET_COMPLG_MYRESULTS", rqid + 1, |_| {});
        assert_eq!(mine_rows.text("result"), Some("NOERR"), "{who:?}");
        assert!(mine_rows.num("match_result_num").is_some_and(|n| n >= 1));
        let bracket = net.ask(who, "CMD_GET_COMPLG_TOURNAMENT", rqid + 2, |m| {
            m.set_num("compe_id", 1);
        });
        assert_eq!(bracket.text("result"), Some("NOERR"), "{who:?}");
        let left = net.ask(who, "CMD_LEAVE_COMPLG", rqid + 3, |_| {});
        assert_eq!(left.text("result"), Some("NOERR"), "{who:?}");
    }
    // The commendation names the champion to both finalists; the scene
    // compares its pid with the asker's own to decide what to show.
    for (who, rqid) in [(winner, 80), (loser, 81)] {
        let honours = net.ask(who, "CMD_GET_COMPLG_COMMENDATION_DATA", rqid, |m| {
            m.set_num("compe_id", 1);
        });
        assert_eq!(honours.text("result"), Some("NOERR"), "{who:?}");
        assert_eq!(honours.num("pid"), Some(9101), "{who:?}");
        assert!(!honours.text("team_name").unwrap_or("").is_empty());
    }
    // The titleholder list has one to 79 entries or the scene shows an error
    // dialog (`0x610cf0`).
    let holders = net.ask(loser, "CMD_GET_COMPLG_TITLEHOLDER", 90, |m| {
        m.set_text("is_ml_compe", "NO");
    });
    assert_eq!(holders.text("result"), Some("NOERR"));
    assert_eq!(holders.num("titleholder_num"), Some(1));
    let top = &holders.list("titleholder_list").unwrap()[0];
    assert_eq!(top.num("pid"), Some(9101));
    assert!(!top.text("name").unwrap_or("").is_empty());
    assert!(!top.text("team_name").unwrap_or("").is_empty());
    assert!(!top.text("compe_name").unwrap_or("").is_empty());
}

#[test]
fn leaving_gives_the_place_up_and_is_refused_twice() {
    let mut net = Net::new();
    let (a, b) = (net.seat(9201), net.seat(9202));
    net.join(a, 2, 1);
    net.join(b, 2, 2);
    net.ask(a, "CMD_REQWATCH_COMPLG_PLAYERNUM", 3, |_| {});
    assert_eq!(
        net.ask(b, "CMD_LEAVE_COMPLG", 4, |_| {}).text("result"),
        Some("NOERR")
    );
    let pushed = net.take(a);
    assert_eq!(
        one(&pushed, "CMD_REQWATCH_COMPLG_PLAYERNUM").num("player_num"),
        Some(1)
    );
    assert_eq!(
        net.ask(b, "CMD_LEAVE_COMPLG", 5, |_| {}).text("result"),
        Some("ERR_COMPE_NOTENTRY")
    );
    let no_round = net.ask(a, "CMD_GET_COMPLG_PLAYOFF_MATCH_NTL", 6, |_| {});
    assert_eq!(no_round.text("result"), Some("ERR_COMPE_STATUS"));
    let not_in = net.ask(b, "CMD_GET_COMPLG_TEAM_DATA", 7, |m| {
        m.set_num("pid", 9202);
    });
    assert_eq!(not_in.text("result"), Some("ERR_PLAYERNOTINCOMPE"));
}

#[test]
fn a_cup_half_played_survives_a_restart() {
    let mut net = Net::new();
    let c: Vec<ConnId> = (9301..=9308).map(|n| net.seat(n)).collect();
    for (i, conn) in c.iter().enumerate() {
        net.join(*conn, 3, 10 + i as i64);
    }
    for (i, conn) in c.iter().enumerate() {
        net.set_team(*conn, 200 + i as u16, 20 + i as i64);
    }
    // Qualifying: neighbours play each other three times, the first of each
    // pair winning. The four winners are level, so entry order seeds them.
    for (p, pair) in c.chunks(2).enumerate() {
        for m in 0..3 {
            net.qualifier(pair[0], pair[1], (1, 0), 1000 + 100 * p as i64 + 10 * m);
        }
    }
    let ended = net.take(c[1]);
    assert_eq!(
        one(&ended, "CMD_WATCH_COMPLG_END").text("end_kind"),
        Some("SECOND_ROUND_EXIT")
    );
    assert!(ended
        .iter()
        .all(|m| m.command() != Some("CMD_WATCH_COMPLG_MATCH_START")));
    let out = net.pre_results(c[1], 3, 1, 8, 9302, 1500);
    assert_eq!(
        out.list("rank_list").unwrap()[0].text("is_qualifier"),
        Some("NO")
    );
    for conn in &c {
        net.take(*conn);
    }
    // The first semi-final (9301 against 9307) is played; the second (9303
    // against 9305) is not.
    net.play(c[0], "HOME", 30);
    let got = net.take(c[6]);
    assert_eq!(
        one(&got, "CMD_WATCH_COMPLG_END_MATCH").num("win_pid"),
        Some(9301)
    );

    let path = std::env::temp_dir().join(format!("pes-compe-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    {
        let mut db = SqliteStorage::open(&path).expect("a database");
        db.apply(net.events.len() as u64, &net.events)
            .expect("stored");
    }
    let stored = SqliteStorage::open(&path)
        .expect("the database again")
        .all_competitions()
        .expect("read back");
    let _ = std::fs::remove_file(&path);
    assert_eq!(stored.len(), 1);
    assert_eq!(
        stored[0].qualifying.len(),
        12,
        "the qualifying table is stored"
    );

    let mut world = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open Community".into(),
        capacity: 20,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: Title::Pes2013,
    }]);
    world.restore_competitions(stored);
    let mut net = Net::with_world(world);
    let c: Vec<ConnId> = (9301..=9308).map(|n| net.seat(n)).collect();

    let back = net.ask(c[2], "CMD_JOIN_COMPLG", 40, |m| {
        m.set_num("compe_id", 3);
        m.set_text("is_entry", "NO");
    });
    assert_eq!(
        (back.text("result"), back.text("is_select_team")),
        (Some("NOERR"), Some("YES"))
    );
    let bracket = net.ask(c[2], "CMD_GET_COMPLG_TOURNAMENT", 41, |m| {
        m.set_num("compe_id", 3);
    });
    assert_eq!(
        (bracket.text("match_count"), bracket.num("player_list_num")),
        (Some("MATCH_3"), Some(4))
    );
    let round = bracket.list("game_result_3").unwrap();
    assert_eq!(
        (round[0].num("win_pid"), round[0].text("is_end")),
        (Some(9301), Some("TRUE"))
    );
    assert_eq!(
        round[0]
            .record("home_score")
            .and_then(|s| s.num("score_1st")),
        Some(1)
    );
    assert_eq!(
        (
            round[1].num("home_pid"),
            round[1].num("away_pid"),
            round[1].num("win_pid")
        ),
        (Some(9303), Some(9305), Some(0))
    );

    // Both players of the unplayed tie come back; asking for the count is
    // what tells each of them again that their tie is ready.
    net.join(c[4], 3, 42);
    net.send(c[2], "CMD_REQWATCH_COMPLG_PLAYERNUM", 43, |_| {});
    let got = net.take(c[2]);
    assert_eq!(
        one(&got, "CMD_REQWATCH_COMPLG_PLAYERNUM").num("player_num"),
        Some(8)
    );
    assert_eq!(
        one(&got, "CMD_WATCH_COMPLG_MATCH_START").text("is_match_start"),
        Some("TRUE")
    );
    net.play(c[4], "AWAY", 50);
    let got = net.take(c[2]);
    assert_eq!(
        one(&got, "CMD_WATCH_COMPLG_END_MATCH").num("win_pid"),
        Some(9305)
    );
    assert_eq!(
        one(&got, "CMD_WATCH_COMPLG_END").text("end_kind"),
        Some("END_PLAYOFF")
    );
    // The final is drawn from both halves of the bracket.
    let final_round = net.world.competitions()[0].rounds[1].clone();
    assert_eq!(
        (final_round[0].home, final_round[0].away),
        (ProfileId(9301), ProfileId(9305))
    );
}

/// A cup's qualifying search and a plain Quick Match search never pair, even
/// at the same match length; the two cup entrants do pair with each other.
#[test]
fn a_qualifying_search_and_a_quick_match_never_mix() {
    let mut net = Net::new();
    let (a, b, c) = (net.seat(9101), net.seat(9102), net.seat(9103));
    net.join(a, 1, 1);
    net.set_team(a, 101, 2);
    net.join(b, 1, 3);
    net.set_team(b, 102, 4);
    net.apply(Command::JoinLobby {
        conn: c,
        lobby: LobbyId(1),
    });
    net.take(a);
    net.take(b);
    net.take(c);

    net.send(a, "MSG_QUICK_REQ_MATCHING_START_NTL", 10, |m| {
        m.set_text("type", "COMPE");
        m.set_text("game_time", "GT05");
        m.set_num("player_num", 2);
    });
    net.send(c, "MSG_QUICK_REQ_MATCHING_START_NTL", 11, |m| {
        m.set_text("game_time", "GT05");
        m.set_num("player_num", 2);
    });
    for conn in [a, c] {
        let got = net.take(conn);
        assert!(
            got.iter()
                .all(|m| m.command() != Some("MSG_QUICK_MATCH_MEMBER_NOTICE_NTL")),
            "{conn:?} was paired across kinds: {got:?}"
        );
    }

    net.send(b, "MSG_QUICK_REQ_MATCHING_START_NTL", 12, |m| {
        m.set_text("type", "COMPE");
        m.set_text("game_time", "GT05");
        m.set_num("player_num", 2);
    });
    for conn in [a, b] {
        let got = net.take(conn);
        one(&got, "MSG_QUICK_MATCH_MEMBER_NOTICE_NTL");
    }
    assert!(net
        .take(c)
        .iter()
        .all(|m| m.command() != Some("MSG_QUICK_MATCH_MEMBER_NOTICE_NTL")));
}
