//! `[ranking] points = "ladder"`, item 55 of the PES5/PES6 superset list.
//! The rule is process-wide, so it is held in this file's single test.

use pes_era_fixedbinary::profile_pes5::Pes5Profile;
use pes_proto::{Packet, Title};
use pes_runtime::{Parsed, TitleProfile};
use pes_world::command::{Event, ReadyState};
use pes_world::ids::{LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy, Side};
use pes_world::records::{PointsRule, RankingRules};
use pes_world::world::{LobbyConfig, LOBBY_TYPE_DEFAULT};
use pes_world::{Command, ConnId, World};

fn arrive(w: &mut World, n: i32) -> ConnId {
    let conn = ConnId(n as u64);
    w.apply(Command::Connected {
        conn,
        title: Title::Pes5,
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

fn team(w: &mut World, conn: ConnId, team: u16) {
    match Pes5Profile::new().parse(conn, &Packet::new(0x4366, 1, team.to_be_bytes().to_vec())) {
        Parsed::Command(c) => {
            w.apply(c);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_ladder_scores_regular_time_with_a_team_bonus() {
    let mut w = World::new(vec![LobbyConfig {
        id: LobbyId(1),
        name: "Lobby".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: LOBBY_TYPE_DEFAULT,
        title: Title::Pes5,
    }]);
    w.set_ranking_rules(RankingRules {
        points: PointsRule::Ladder,
        ..Default::default()
    });
    // Team 20 is in a weaker category than team 10.
    pes_world::records::set_ladder_teams([(10u16, 1u8), (20, 4)].into_iter().collect());
    let (owner, guest) = (arrive(&mut w, 1), arrive(&mut w, 2));
    w.apply(Command::CreateRoom {
        conn: owner,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: guest,
        room: RoomId(1),
        password: None,
    });
    team(&mut w, owner, 10);
    team(&mut w, guest, 20);
    w.apply(Command::SetReady {
        conn: guest,
        state: ReadyState::from_code(1),
    });
    w.apply(Command::SetReady {
        conn: owner,
        state: ReadyState::from_code(1),
    });
    // The away side wins 1-0 in regular time; the home side's extra-time
    // goals do not count.
    w.apply(Command::ReportGoal {
        conn: owner,
        side: Side::Away,
    });
    w.apply(Command::ReportMatchState {
        conn: owner,
        playing: true,
        state: 5,
    });
    w.apply(Command::ReportGoal {
        conn: owner,
        side: Side::Home,
    });
    w.apply(Command::ReportGoal {
        conn: owner,
        side: Side::Home,
    });
    w.apply(Command::ReportMatchExit {
        conn: owner,
        abnormal: false,
    });
    let out = w.apply(Command::ReportMatchExit {
        conn: guest,
        abnormal: false,
    });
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
    let (home, away) = (record.home.progress.unwrap(), record.away.progress.unwrap());
    // Equal sides trade 32; the weaker team's win adds (24 - 6) x 1.07.
    assert_eq!(
        (home.ladder_delta, away.ladder_delta),
        (-32, 32 + 19),
        "{:?}",
        record.home.goals
    );
    let s = |p: i32, w: &mut World| w.records_mut().stats(ProfileId(p));
    assert_eq!(
        (s(1, &mut w).ladder, s(2, &mut w).ladder),
        (0, 51),
        "nobody falls below zero"
    );
    assert_eq!(
        s(2, &mut w).fixed_points(),
        51,
        "the ladder is the points shown"
    );

    // With a cap of one scored match a day per pair, the same pair's second
    // match today moves nobody.
    w.set_ranking_rules(RankingRules {
        points: PointsRule::Ladder,
        ladder_daily_pair_cap: 1,
        ..Default::default()
    });
    for conn in [guest, owner] {
        w.apply(Command::SetReady {
            conn,
            state: ReadyState::from_code(1),
        });
    }
    w.apply(Command::ReportGoal {
        conn: owner,
        side: Side::Away,
    });
    w.apply(Command::ReportMatchExit {
        conn: owner,
        abnormal: false,
    });
    let out = w.apply(Command::ReportMatchExit {
        conn: guest,
        abnormal: false,
    });
    let again = out
        .events
        .iter()
        .find_map(|e| match e {
            Event::MatchCompleted {
                record: Some(r), ..
            } => Some(r.clone()),
            _ => None,
        })
        .expect("recorded again");
    assert_eq!(
        again.away.progress.map(|p| p.ladder_delta),
        Some(0),
        "capped"
    );
    assert_eq!(s(2, &mut w).ladder, 51);

    // Deleting the first match takes back the 51 it moved.
    w.apply(Command::AdminEditMatch {
        edit: pes_world::world::MatchEdit::Delete {
            match_id: record.match_id,
        },
        history: vec![(*record).clone(), (*again).clone()],
    });
    assert_eq!(
        s(2, &mut w).ladder,
        0,
        "the deleted match's points are gone"
    );
    pes_world::records::set_scoring(RankingRules::default());
}
