//! A PES 2013 match reported by its host becomes a record in the World, and
//! every read of a player's record answers from it: the results list, the
//! player's own record, the last-login numbers, the finish rate and the
//! ranking. Each runs through the lobby service's own encoder and decoder, so
//! what is checked is what the client would be sent.

use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Effect, Event, Message};
use pes_world::ids::{LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, QuickMatchCriteria, RelayPolicy};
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
        title: Title::Pes2013,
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
fn a_reported_match_is_answered_by_every_record_read() {
    let s = LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default());
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "England".into(),
        capacity: 10,
        max_rooms: 4,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: Title::Pes2013,
    }]);
    let (host, guest) = (seat(&mut w, 1), seat(&mut w, 2));
    // Quick match, not a Friendly Match lobby join: only a quick-match pairing
    // is Ranking Match (see `pes_world::records`'s module doc), and every
    // counter this test checks below is a ranked one.
    w.apply(Command::QuickMatch {
        conn: host,
        criteria: QuickMatchCriteria::default(),
    });
    w.apply(Command::QuickMatch {
        conn: guest,
        criteria: QuickMatchCriteria::default(),
    });
    w.apply(Command::AcceptQuickMatch { conn: host });
    w.apply(Command::AcceptQuickMatch { conn: guest });

    // What the host reports, in the order a played match sends it (observed).
    let entry = |pid: i64, side: &str| {
        let mut e = KvMessage::new();
        e.set_text("sideLeader", "YES")
            .set_text("side", side)
            .set_num("pid", pid);
        e
    };
    let mut env = request("CMD_SET_GAMEMEMBERENV");
    env.set_list("envlist", vec![entry(1, "HOME"), entry(2, "AWAY")]);
    let mut teams = request("CMD_SET_GAMETEAM");
    teams
        .set_num("home_team_id", 101)
        .set_num("away_team_id", 202);
    let phase = |p: &str| {
        let mut m = request("CMD_CHANGE_GAMEPHASE");
        m.set_text("phase", p);
        m
    };
    let goal = |side: &str| {
        let mut m = request("CMD_ADD_SCORE");
        m.set_text("goal_side", side);
        m
    };
    let mut events = Vec::new();
    for m in [
        env,
        teams,
        phase("1ST"),
        goal("HOME"),
        phase("BREAK1"),
        phase("2ND"),
        goal("AWAY"),
        goal("HOME"),
        phase("END"),
    ] {
        if let Some(command) = s.side_effect(host, &packet(&m)) {
            events.extend(w.apply(command).events);
        }
    }
    assert!(
        matches!(
            events.as_slice(),
            [Event::MatchCompleted {
                score: (2, 1),
                record: Some(_),
                ..
            }]
        ),
        "{events:?}"
    );

    // The results list, with the guest asking about the host.
    let mut results = request("CMD_GET_GAMERESULTS");
    results.set_num("pid", 1);
    let reply = ask(&s, &mut w, guest, &results);
    assert_eq!(
        (reply.command(), reply.num(envelope::RQID)),
        (Some("CMD_GET_GAMERESULTS"), Some(9))
    );
    assert_eq!(reply.num("rlist_num"), Some(1));
    let row = &reply.list("rlist").expect("rlist")[0];
    assert_eq!(row.text("gameend_reason"), Some("NORMAL_END"));
    assert_eq!(
        (row.text("no_match"), row.text("ex_type")),
        (Some("NO"), Some("NO"))
    );
    let score = row.list("score").expect("score");
    assert_eq!(
        (
            score[0].num("score_1st"),
            score[0].num("score_2nd"),
            score[1].num("score_2nd")
        ),
        (Some(1), Some(1), Some(1))
    );
    assert_eq!(
        row.array("team")
            .unwrap()
            .iter()
            .filter_map(|v| v.as_i64())
            .collect::<Vec<_>>(),
        vec![101, 202]
    );
    let players = row.list("player").expect("player");
    assert_eq!(
        players
            .iter()
            .map(|p| (
                p.text("name").unwrap().to_string(),
                p.text("side").unwrap().to_string()
            ))
            .collect::<Vec<_>>(),
        vec![
            ("p1".to_string(), "HOME".to_string()),
            ("p2".to_string(), "AWAY".to_string())
        ]
    );

    // The host's own record.
    let mut info = request("CMD_GET_PLAYERINFO");
    info.set_num("pid", 1);
    let reply = ask(&s, &mut w, host, &info);
    assert_eq!(
        (
            reply.num("match_num"),
            reply.num("win_num"),
            reply.num("lose_num")
        ),
        (Some(1), Some(1), Some(0))
    );
    assert_eq!(
        (
            reply.num("goal"),
            reply.num("lostGoal"),
            reply.num("contWin_num")
        ),
        (Some(2), Some(1), Some(1))
    );

    // The guest's numbers at login, and how often it finishes.
    let mut last = request("CMD_GET_LASTLOGINMATCHESRESULT");
    last.set_num("pid", 2);
    let reply = ask(&s, &mut w, guest, &last);
    assert_eq!(
        (
            reply.num("match_before"),
            reply.num("lose_before"),
            reply.num("rank_after")
        ),
        (Some(1), Some(1), Some(2))
    );
    let reply = ask(&s, &mut w, guest, &request("CMD_GET_NORMALEND_RATE"));
    assert_eq!(
        (
            reply.num("normalend_10_rate"),
            reply.num("normalend_all_rate")
        ),
        (Some(100), Some(100))
    );

    // The ranking the guest asks for its own place in.
    let mut ranking = request("CMD_GET_RANKING");
    ranking.set_text("data", "type=1&division=4&from=0&records=100&pid=2&flag=1");
    let reply = ask(&s, &mut w, guest, &ranking);
    let data = reply
        .text("ranking_data")
        .expect("ranking_data")
        .to_string();
    let lines: Vec<&str> = data.split('\n').collect();
    assert_eq!(
        lines[1], "2,2",
        "two ranked players, after a separator the client reads past"
    );
    let rows: Vec<Vec<&str>> = lines[11..].iter().map(|l| l.split(',').collect()).collect();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.len() == 18));
    assert_eq!(
        (rows[0][0], rows[0][1], rows[0][2], rows[0][5]),
        ("1", "1", "p1", "1")
    );
    assert_eq!((rows[1][0], rows[1][1], rows[1][7]), ("2", "2", "1"));
}

/// Without a World behind the service the reads keep their configured
/// answers, so a stateless deployment still answers every one of them.
#[test]
fn a_stateless_lobby_still_answers_the_record_reads() {
    let s = LobbyProfile::stateless(Title::Pes2013, MenuHandler::default());
    for command in [
        "CMD_GET_GAMERESULTS",
        "CMD_GET_NORMALEND_RATE",
        "CMD_GET_RANKING",
        "CMD_GET_LASTLOGINMATCHESRESULT",
    ] {
        let mut out = PacketBuf::new();
        assert!(
            s.handle_directly(&packet(&request(command)), &mut out),
            "{command} unanswered"
        );
    }
}
