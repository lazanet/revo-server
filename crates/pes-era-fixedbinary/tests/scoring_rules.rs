//! The selectable points, rating and division rules (`[ranking]`), item 54
//! of the PES5/PES6 superset list. They are one process-wide setting, so
//! they are held in this file's single test, a process of its own, where
//! setting them cannot change what another test reads.

use pes_era_fixedbinary::Pes6Profile;
use pes_proto::{Packet, Title};
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Event, Message};
use pes_world::ids::{LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy, Side};
use pes_world::records::{
    performance_points, DivisionBasis, PlayerStats, PointsRule, RankingRules, RatingRule,
};
use pes_world::world::{LobbyConfig, LOBBY_TYPE_DEFAULT};
use pes_world::{Command, ConnId, World};

fn world() -> World {
    World::new(vec![LobbyConfig {
        id: LobbyId(1),
        name: "Lobby".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: LOBBY_TYPE_DEFAULT,
        title: Title::Pes6,
    }])
}

fn arrive(w: &mut World, n: i32) -> ConnId {
    let conn = ConnId(n as u64);
    w.apply(Command::Connected {
        conn,
        title: Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(n as u32),
            display_name: Name::new(format!("u{n}")),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(
            ProfileId(n),
            UserId(n as u32),
            Name::new(format!("player{n}")),
        )],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n),
    });
    w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    conn
}

fn parse(conn: ConnId, id: u16, body: &[u8]) -> Command {
    match Pes6Profile::new().parse(conn, &Packet::new(id, 1, body.to_vec())) {
        Parsed::Command(c) => c,
        other => panic!("{id:#x}: {other:?}"),
    }
}

fn sides(slots: [(i32, u8); 4]) -> Vec<u8> {
    let mut body = vec![0u8; 32];
    for (i, (p, s)) in slots.iter().enumerate() {
        body[i * 8..i * 8 + 4].copy_from_slice(&p.to_be_bytes());
        body[i * 8 + 4] = *s;
    }
    body
}

#[test]
fn every_scoring_rule_reads_through_the_world_and_the_wire() {
    // Points: the performance rule, ten wins from nothing is 700.
    assert_eq!(performance_points(10, 0, 0, 0), 700);
    assert_eq!(performance_points(0, 0, 0, 0), 0);
    assert_eq!(
        performance_points(30, 0, 30, 0),
        475,
        "half won over 60 matches is 500 times 0.95"
    );
    assert_eq!(
        performance_points(50, 0, 50, 0),
        500,
        "from 100 matches the weight is 1"
    );
    pes_world::records::set_scoring(RankingRules {
        points: PointsRule::Performance,
        ..Default::default()
    });
    let ten = PlayerStats {
        played: 10,
        won: 10,
        ..Default::default()
    };
    assert_eq!(ten.fixed_points(), 700);
    // A recorded walkout is a loss and a disconnect; it counts as one match.
    let walked = PlayerStats {
        played: 10,
        won: 9,
        lost: 1,
        disconnects: 1,
        disconnect_losses: 1,
        ..Default::default()
    };
    assert_eq!(walked.fixed_points(), performance_points(9, 0, 1, 0));

    // An unplayed profile ranks after the ranked ones when asked.
    let mut records = pes_world::records::Records::default();
    records.restore_stats([(ProfileId(1), ten), (ProfileId(2), PlayerStats::default())]);
    assert_eq!(records.rank_of(ProfileId(2)), 0);
    pes_world::records::set_scoring(RankingRules {
        points: PointsRule::Performance,
        rank_unplayed: true,
        ..Default::default()
    });
    assert_eq!(records.rank_of(ProfileId(2)), 2);
    assert_eq!(records.rank_of(ProfileId(1)), 1);
    pes_world::records::set_scoring(RankingRules {
        points: PointsRule::Goals,
        ..Default::default()
    });
    let scored = PlayerStats {
        played: 2,
        won: 1,
        lost: 1,
        goals_for: 3,
        ..Default::default()
    };
    assert_eq!(scored.fixed_points(), 5 * 2 + 7 * 3);

    // Division from the rating.
    pes_world::records::set_scoring(RankingRules {
        rating: RatingRule::Elo1000,
        division: DivisionBasis::Rating,
        lobby_rating: true,
        ..Default::default()
    });
    let rated = |rating| PlayerStats {
        played: 1,
        won: 1,
        rating,
        ..Default::default()
    };
    assert_eq!(
        (
            rated(850).fixed_division(),
            rated(1000).fixed_division(),
            rated(1250).fixed_division()
        ),
        (0, 2, 4)
    );
    assert_eq!(
        PlayerStats::default().current_rating(),
        1000,
        "Elo1000 starts at 1000"
    );

    // A 2 v 2 under Elo1000: each side plays at its mean, and all four take
    // their side's new rating.
    let mut w = world();
    w.set_ranking_rules(RankingRules {
        rating: RatingRule::Elo1000,
        lobby_rating: true,
        ..Default::default()
    });
    w.records_mut().restore_stats([(
        ProfileId(3),
        PlayerStats {
            rating: 1200,
            ..Default::default()
        },
    )]);
    let conns: Vec<ConnId> = (1..=4).map(|n| arrive(&mut w, n)).collect();
    w.apply(Command::CreateRoom {
        conn: conns[0],
        name: "r".into(),
        password: None,
        capacity: None,
    });
    for c in &conns[1..] {
        w.apply(Command::JoinRoom {
            conn: *c,
            room: RoomId(1),
            password: None,
        });
    }
    for c in &conns {
        w.apply(parse(*c, 0x4363, &[1]));
    }
    w.apply(Command::StartMatch { conn: conns[0] });
    w.apply(parse(
        conns[0],
        0x4369,
        &sides([(1, 0), (2, 1), (3, 0), (4, 1)]),
    ));
    w.apply(Command::ReportMatchState {
        conn: conns[0],
        playing: true,
        state: 1,
    });
    w.apply(Command::ReportGoal {
        conn: conns[0],
        side: Side::Home,
    });
    let out = w.apply(Command::EndMatch { conn: conns[0] });
    let record = out
        .events
        .iter()
        .find_map(|e| match e {
            Event::MatchCompleted {
                record: Some(r), ..
            } => Some(r.clone()),
            _ => None,
        })
        .expect("recorded");
    let home = record.home.progress.expect("rated");
    assert_eq!(home.rating_before, 1100, "the mean of 1000 and 1200");
    assert!(home.shared);
    let ratings: Vec<u32> = (1..=4)
        .map(|p| w.records_mut().stats(ProfileId(p)).rating)
        .collect();
    assert_eq!(
        ratings[0], ratings[2],
        "both home players take the side's rating"
    );
    assert_eq!(ratings[1], ratings[3]);
    assert!(ratings[0] > 1100 && ratings[1] < 1000, "{ratings:?}");

    // The rating in the lobby player record at 114.
    let out = w.apply(Command::ListLobbyUsers { conn: conns[0] });
    let mut buf = PacketBuf::new();
    for m in out.effects.iter().filter_map(|e| match e {
        pes_world::command::Effect::Send { conn, message } if *conn == conns[0] => {
            Some(message.clone())
        }
        _ => None,
    }) {
        if matches!(m, Message::LobbyUserList { .. }) {
            Pes6Profile::new().render(&m, &mut buf);
        }
    }
    let record = buf
        .iter()
        .find(|(id, _)| *id == 0x4212)
        .map(|(_, b)| b.to_vec())
        .expect("0x4212");
    let rating = u16::from_be_bytes([record[114], record[115]]);
    assert!(rating >= 1000, "a rating, not zero: {rating}");

    pes_world::records::set_scoring(RankingRules::default());
}
