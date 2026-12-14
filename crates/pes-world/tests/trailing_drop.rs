//! Cutting the connection while losing must not pay: whatever the
//! deployment's disconnect policy, the trailing player who drops is the loser
//! of the match, in every PES 2013 mode. The leaver is the one a walkout is
//! charged to, so a drop that ended with the trailing player winning, or with
//! no result, is the bug these tests exist to catch.

use pes_proto::Title;
use pes_world::command::{Event, MatchEndReason, MatchReport};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{
    Account, DisconnectPolicy, Name, Participation, Period, Profile, QuickMatchCriteria,
    RelayPolicy, Side,
};
use pes_world::records::MatchRecord;
use pes_world::session_room::{SessionKey, SessionKind};
use pes_world::{Command, LobbyConfig, Outcome, World};

const POLICIES: [DisconnectPolicy; 3] = [
    DisconnectPolicy::Score,
    DisconnectPolicy::Loss {
        player: 0,
        opponent: 3,
    },
    DisconnectPolicy::Arbitrated,
];

fn world(policy: DisconnectPolicy) -> World {
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: Title::Pes2013,
    }]);
    w.set_disconnect_policy(policy);
    w
}

fn seated(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(u64::from(n));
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

fn report(w: &mut World, conn: ConnId, report: MatchReport) {
    w.apply(Command::ReportMatch {
        conn,
        report,
        at: 1_790_000_000,
    });
}

/// Home (`1`) has reported the sides, kicked off and conceded a goal.
fn trailing_home(w: &mut World, host: ConnId, home: i32, away: i32) {
    report(
        w,
        host,
        MatchReport::Sides {
            home: Some(ProfileId(home)),
            away: Some(ProfileId(away)),
            extras: Vec::new(),
        },
    );
    report(w, host, MatchReport::Period(Period::FirstHalf));
    report(w, host, MatchReport::Goal { side: Side::Away });
}

fn completed(out: &Outcome) -> Option<MatchRecord> {
    out.events.iter().find_map(|e| match e {
        Event::MatchCompleted { record, .. } => record.as_deref().cloned(),
        _ => None,
    })
}

/// The record a drop by the trailing home player produced, and who lost.
fn assert_home_lost(out: &Outcome, policy: DisconnectPolicy, mode: &str) {
    let record = completed(out).unwrap_or_else(|| panic!("{mode}, {policy:?}: no result"));
    assert_eq!(
        record.winner,
        Some(Side::Away),
        "{mode}, {policy:?}: the leaver must lose"
    );
    assert!(
        record.abandoned_by.is_some(),
        "{mode}, {policy:?}: the walkout is charged"
    );
    assert_ne!(record.reason, MatchEndReason::Normal, "{mode}, {policy:?}");
}

#[test]
fn ranked_one_v_one() {
    for policy in POLICIES {
        let mut w = world(policy);
        let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
        let criteria = QuickMatchCriteria {
            minutes: 10,
            ..Default::default()
        };
        w.apply(Command::QuickMatch { conn: a, criteria });
        w.apply(Command::QuickMatch { conn: b, criteria });
        w.apply(Command::AcceptQuickMatch { conn: a });
        w.apply(Command::AcceptQuickMatch { conn: b });
        trailing_home(&mut w, a, 1, 2);
        let out = w.apply(Command::Disconnected { conn: a });
        assert_home_lost(&out, policy, "ranked 1v1");
    }
}

#[test]
fn free_and_community_room_one_v_one() {
    for policy in POLICIES {
        let mut w = world(policy);
        let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
        w.apply(Command::CreateRoom {
            conn: a,
            name: "r".into(),
            password: None,
            capacity: None,
        });
        w.apply(Command::JoinRoom {
            conn: b,
            room: RoomId(1),
            password: None,
        });
        for c in [a, b] {
            w.apply(Command::SetParticipation {
                conn: c,
                participation: Participation::Playing,
            });
        }
        trailing_home(&mut w, a, 1, 2);
        let out = w.apply(Command::Disconnected { conn: a });
        assert_home_lost(&out, policy, "room 1v1");
    }
}

/// A two-a-side session: 1 and 2 at home against 3 and 4. The match ends
/// only when a whole team is gone, so both trailing players drop.
#[test]
fn two_v_two_session() {
    for policy in POLICIES {
        let mut w = world(policy);
        let conns: Vec<ConnId> = (1..=4).map(|n| seated(&mut w, n)).collect();
        let key = SessionKey {
            kind: SessionKind::TeamFreeMatch,
            friends: false,
            community: 1,
        };
        for c in &conns {
            w.apply(Command::JoinSessionRoom { conn: *c, key });
        }
        w.apply(Command::StartSessionRoom { conn: conns[0] });
        for (i, c) in conns.iter().enumerate() {
            w.apply(Command::ChooseSessionSide {
                conn: *c,
                side: if i < 2 { Side::Home } else { Side::Away },
            });
            w.apply(Command::ReadySessionRoom { conn: *c });
        }
        trailing_home(&mut w, conns[0], 1, 3);
        let first = w.apply(Command::Disconnected { conn: conns[0] });
        assert!(
            completed(&first).is_none(),
            "{policy:?}: a teammate is still playing"
        );
        let out = w.apply(Command::Disconnected { conn: conns[1] });
        assert_home_lost(&out, policy, "2v2");
        let record = completed(&out).expect("recorded");
        assert!(
            record
                .extras
                .iter()
                .any(|(p, s)| *p == ProfileId(2) && *s == Side::Home),
            "{policy:?}: the second trailing player shares the loss"
        );
    }
}
