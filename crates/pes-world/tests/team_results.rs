//! A match of several players a side is recorded for every one of them, in a
//! key-value title's Team Play room and in a ranked four-player pairing.

use pes_world::command::{Event, MatchEndReason, MatchReport, Message};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Profile, QuickMatchCriteria, RelayPolicy, Side};
use pes_world::records::{MatchRecord, RecordView};
use pes_world::{Command, LobbyConfig, Outcome, World};

const AT: i64 = 1_790_000_000;
const TITLE: pes_proto::Title = pes_proto::Title::Pes2016;

fn world() -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: TITLE,
    }])
}

fn seated(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(u64::from(n));
    w.apply(Command::Connected { conn, title: TITLE });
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

fn report(w: &mut World, conn: ConnId, report: MatchReport) -> Outcome {
    w.apply(Command::ReportMatch {
        conn,
        report,
        at: AT,
    })
}

fn p(n: i32) -> ProfileId {
    ProfileId(n)
}

/// A friendly room of `n` players, the sides reported by player 1 as a Team
/// Play client reports them: leaders 1 (home) and `away_leader`, the rest
/// listed on their sides.
fn friendly_room(n: u32, away: &[i32]) -> (World, Vec<ConnId>) {
    let mut w = world();
    let conns: Vec<ConnId> = (1..=n).map(|i| seated(&mut w, i)).collect();
    w.apply(Command::CreateRoom {
        conn: conns[0],
        name: "tp".into(),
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
    let extras = (1..=n as i32)
        .filter(|i| *i != 1 && *i != away[0])
        .map(|i| {
            (
                p(i),
                if away.contains(&i) {
                    Side::Away
                } else {
                    Side::Home
                },
            )
        })
        .collect();
    report(
        &mut w,
        conns[0],
        MatchReport::Sides {
            home: Some(p(1)),
            away: Some(p(away[0])),
            extras,
        },
    );
    (w, conns)
}

fn finish(w: &mut World, conn: ConnId, home_goals: u8) -> Outcome {
    report(
        w,
        conn,
        MatchReport::Period(pes_world::model::Period::FirstHalf),
    );
    for _ in 0..home_goals {
        report(w, conn, MatchReport::Goal { side: Side::Home });
    }
    report(
        w,
        conn,
        MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
    )
}

fn completed(out: &Outcome) -> Vec<MatchRecord> {
    out.events
        .iter()
        .filter_map(|e| match e {
            Event::MatchCompleted {
                record: Some(r), ..
            } => Some((**r).clone()),
            _ => None,
        })
        .collect()
}

fn result_lines(out: &Outcome) -> Vec<(ProfileId, Side)> {
    let mut lines = Vec::new();
    for e in &out.effects {
        let message = match e {
            pes_world::command::Effect::Send { message, .. }
            | pes_world::command::Effect::Broadcast { message, .. } => message,
            _ => continue,
        };
        if let Message::MatchResult { lines: l, .. } = message {
            lines = l.iter().map(|l| (l.profile, l.side)).collect();
        }
    }
    lines.sort_by_key(|(p, _)| p.0);
    lines
}

fn history_len(w: &mut World, conn: ConnId, profile: i32) -> usize {
    let out = w.apply(Command::GetPlayerRecord {
        conn,
        profile: p(profile),
        view: RecordView::MatchResults,
    });
    out.effects
        .iter()
        .find_map(|e| match e {
            pes_world::command::Effect::Send {
                message: Message::PlayerRecord(r),
                ..
            } => Some(r.matches.len()),
            _ => None,
        })
        .expect("a record answer")
}

#[test]
fn two_against_one_is_stored_and_told_for_every_player() {
    let (mut w, conns) = friendly_room(3, &[3]);
    let out = finish(&mut w, conns[0], 1);
    let records = completed(&out);
    assert_eq!(records.len(), 1);
    let r = &records[0];
    assert_eq!((r.home.profile, r.away.profile), (p(1), p(3)));
    assert_eq!(r.extras, vec![(p(2), Side::Home)]);
    assert_eq!(r.participants(), vec![p(1), p(3), p(2)]);
    assert_eq!(
        result_lines(&out),
        vec![(p(1), Side::Home), (p(2), Side::Home), (p(3), Side::Away)]
    );
    for (conn, pid) in [(conns[0], 1), (conns[0], 2), (conns[0], 3)] {
        assert_eq!(
            history_len(&mut w, conn, pid),
            1,
            "player {pid} has the match"
        );
    }
}

#[test]
fn two_against_two_is_stored_and_told_for_every_player() {
    let (mut w, conns) = friendly_room(4, &[3, 4]);
    let out = finish(&mut w, conns[0], 2);
    let r = &completed(&out)[0];
    assert_eq!(r.participants().len(), 4);
    assert_eq!(
        result_lines(&out),
        vec![
            (p(1), Side::Home),
            (p(2), Side::Home),
            (p(3), Side::Away),
            (p(4), Side::Away)
        ]
    );
    for pid in 1..=4 {
        assert_eq!(history_len(&mut w, conns[0], pid), 1);
    }
}

#[test]
fn a_listed_player_with_no_seat_is_not_recorded() {
    let mut w = world();
    let conns: Vec<ConnId> = (1..=2).map(|i| seated(&mut w, i)).collect();
    w.apply(Command::CreateRoom {
        conn: conns[0],
        name: "tp".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: conns[1],
        room: RoomId(1),
        password: None,
    });
    report(
        &mut w,
        conns[0],
        MatchReport::Sides {
            home: Some(p(1)),
            away: Some(p(2)),
            extras: vec![(p(99), Side::Home)],
        },
    );
    let out = finish(&mut w, conns[0], 0);
    assert!(completed(&out)[0].extras.is_empty());
}

/// A ranked four-player pairing counts the result for all four: played, won
/// or lost, and the league points that follow from them.
#[test]
fn a_ranked_two_against_two_counts_for_all_four() {
    use pes_world::model::FOUR_PLAYER_SEARCH;
    let mut w = world();
    let conns: Vec<ConnId> = (1..=4).map(|i| seated(&mut w, i)).collect();
    for c in &conns {
        w.apply(Command::QuickMatch {
            conn: *c,
            criteria: QuickMatchCriteria {
                mode: FOUR_PLAYER_SEARCH,
                ..QuickMatchCriteria::default()
            },
        });
    }
    for c in &conns {
        w.apply(Command::AcceptQuickMatch { conn: *c });
    }
    report(
        &mut w,
        conns[0],
        MatchReport::Sides {
            home: Some(p(1)),
            away: Some(p(3)),
            extras: vec![(p(2), Side::Home), (p(4), Side::Away)],
        },
    );
    let out = finish(&mut w, conns[0], 1);
    let r = &completed(&out)[0];
    assert!(r.ranked, "a four-player pairing is ranked");
    let stats = |w: &mut World, pid: i32| {
        let out = w.apply(Command::GetPlayerRecord {
            conn: conns[0],
            profile: p(pid),
            view: RecordView::Profile,
        });
        out.effects
            .iter()
            .find_map(|e| match e {
                pes_world::command::Effect::Send {
                    message: Message::PlayerRecord(r),
                    ..
                } => Some(r.stats),
                _ => None,
            })
            .expect("a record answer")
    };
    for pid in [1, 2] {
        let s = stats(&mut w, pid);
        assert_eq!((s.played, s.won, s.lost), (1, 1, 0), "player {pid}");
    }
    for pid in [3, 4] {
        let s = stats(&mut w, pid);
        assert_eq!((s.played, s.won, s.lost), (1, 0, 1), "player {pid}");
    }
    assert_eq!(stats(&mut w, 2).points(), stats(&mut w, 1).points());
    assert!(stats(&mut w, 2).points() > stats(&mut w, 4).points());
}
