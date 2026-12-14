//! Finished matches as the World records them: counted by the World's own
//! rule, kept with their detail, and read back whole after a restart.

use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::{Event, MatchEndReason, MatchReport, Message};
use pes_world::ids::{ConnId, LobbyId, MatchId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Period, Profile, RelayPolicy, Side};
use pes_world::records::{MatchRecord, MatchSide, RecordView};
use pes_world::{Command, Effect, LobbyConfig, World};

fn side(profile: i32, goals: [u8; 5]) -> MatchSide {
    MatchSide {
        profile: ProfileId(profile),
        name: format!("p{profile}"),
        team: None,
        goals,
        progress: None,
    }
}

fn record(
    id: u64,
    winner: Option<Side>,
    reason: MatchEndReason,
    abandoned_by: Option<i32>,
) -> MatchRecord {
    MatchRecord {
        match_id: MatchId(id),
        date: 1_790_000_000 + id as i64,
        home: side(10, [2, 0, 0, 0, 0]),
        away: side(20, [0, 1, 0, 0, 0]),
        winner,
        reason,
        abandoned_by: abandoned_by.map(ProfileId),
        last_period: Period::SecondHalf,
        duration: 0,
        started_at: 0,
        extras: Vec::new(),
        ranked: true,
        coop: None,
        season: 0,
        extra: None,
    }
}

fn completed(r: &MatchRecord) -> Event {
    Event::MatchCompleted {
        match_id: r.match_id,
        home: r.home.profile,
        away: r.away.profile,
        score: (r.home.total() as u8, r.away.total() as u8),
        record: Some(Box::new(r.clone())),
    }
}

#[test]
fn the_record_decides_not_the_score() {
    let mut db = SqliteStorage::in_memory().unwrap();
    // Home led 2-1 and gave up.
    let gave_up = record(1, Some(Side::Away), MatchEndReason::GaveUp, Some(10));
    db.apply(
        1,
        &[
            completed(&gave_up),
            Event::MatchAbandoned {
                match_id: MatchId(1),
                room: RoomId(1),
                by: ProfileId(10),
            },
        ],
    )
    .unwrap();
    let home = db.stats(10).unwrap();
    assert_eq!(
        (
            home.won,
            home.lost,
            home.disconnects,
            home.disconnect_losses
        ),
        (0, 1, 1, 1)
    );
    assert_eq!((home.goals_for, home.goals_against), (2, 1));
    let away = db.stats(20).unwrap();
    assert_eq!((away.won, away.win_streak, away.disconnect_wins), (1, 1, 1));
}

#[test]
fn a_no_contest_is_stored_and_counted_for_nobody() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[completed(&record(1, None, MatchEndReason::Abnormal, None))],
    )
    .unwrap();
    assert_eq!(db.match_count().unwrap(), 1);
    assert_eq!(db.stats(10).unwrap(), Default::default());
    assert_eq!(db.recent_matches(5).unwrap().len(), 1);
}

/// A match that was under way when the server stopped has no row: the log
/// drops `MatchStarted`, and a record is written only when the match ends. So
/// nothing cut off by a restart can appear in the history, dated at the
/// restart or at all, and a match played after it sorts after the matches
/// before it.
#[test]
fn a_match_cut_off_by_a_restart_leaves_nothing_in_the_history() {
    let dir = std::env::temp_dir().join(format!("pes-cutoff-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("db.sqlite");
    {
        let mut db = SqliteStorage::open(&path).unwrap();
        db.apply(
            1,
            &[
                completed(&record(1, Some(Side::Home), MatchEndReason::Normal, None)),
                Event::MatchStarted {
                    match_id: MatchId(2),
                    room: RoomId(1),
                    home: ProfileId(10),
                    away: ProfileId(20),
                },
            ],
        )
        .unwrap();
    }
    let mut db = SqliteStorage::open(&path).unwrap();
    assert_eq!(db.match_count().unwrap(), 1);
    assert!(db.match_record(2).unwrap().is_none());
    db.apply(
        2,
        &[completed(&record(
            3,
            Some(Side::Home),
            MatchEndReason::Normal,
            None,
        ))],
    )
    .unwrap();
    let ids: Vec<u64> = db
        .recent_matches(5)
        .unwrap()
        .iter()
        .map(|m| m.match_id.get())
        .collect();
    assert_eq!(ids, vec![1, 3]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A result applied while another connection is mid-write waits for it and
/// reads the totals it left, instead of counting from a stale snapshot. The
/// write lock is taken before the totals are read, so two results saved at
/// the same moment both count.
#[test]
fn a_result_saved_beside_another_writer_loses_no_update() {
    let dir = std::env::temp_dir().join(format!("pes-lock-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("db.sqlite");
    let mut db = SqliteStorage::open(&path).unwrap();
    db.apply(
        1,
        &[completed(&record(
            1,
            Some(Side::Home),
            MatchEndReason::Normal,
            None,
        ))],
    )
    .unwrap();

    let other = path.clone();
    let (locked, locked_rx) = std::sync::mpsc::channel();
    let writer = std::thread::spawn(move || {
        let conn = rusqlite::Connection::open(other).unwrap();
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        conn.execute(
            "UPDATE profile_stats SET played = played + 1, won = won + 1 WHERE profile = 10",
            [],
        )
        .unwrap();
        locked.send(()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        conn.execute_batch("COMMIT").unwrap();
    });
    locked_rx.recv().unwrap();
    db.apply(
        2,
        &[completed(&record(
            2,
            Some(Side::Home),
            MatchEndReason::Normal,
            None,
        ))],
    )
    .unwrap();
    writer.join().unwrap();
    assert_eq!(db.stats(10).unwrap().played, 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn streaks_and_teams_survive_reopening_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pes.db");
    let wins: Vec<MatchRecord> = (1..=3)
        .map(|id| record(id, Some(Side::Home), MatchEndReason::Normal, None))
        .collect();
    {
        let mut db = SqliteStorage::open(&path).unwrap();
        for (seq, r) in wins.iter().enumerate() {
            db.apply(seq as u64 + 1, &[completed(r)]).unwrap();
        }
        db.apply(
            4,
            &[Event::MatchTeamsRecorded {
                match_id: MatchId(3),
                home: Some(5),
                away: None,
            }],
        )
        .unwrap();
        // Replayed after a crash: nothing may double.
        db.apply(2, &[completed(&wins[1])]).unwrap();
    }
    let db = SqliteStorage::open(&path).unwrap();
    let all = db.all_profile_stats().unwrap();
    let home = all.iter().find(|(p, _)| *p == 10).unwrap().1;
    assert_eq!(
        (home.played, home.won, home.win_streak, home.best_win_streak),
        (3, 3, 3, 3)
    );
    let recent = db.recent_matches(2).unwrap();
    assert_eq!(
        recent.iter().map(|r| r.match_id.0).collect::<Vec<_>>(),
        vec![2, 3],
        "the last two, oldest first"
    );
    assert_eq!((recent[1].home.team, recent[1].away.team), (Some(5), None));
    assert_eq!(recent[0], wins[1]);
}

#[test]
fn a_match_logged_before_its_record_was_carried_still_reads() {
    let json = r#"{"MatchCompleted":{"match_id":4,"home":1,"away":2,"score":[0,3]}}"#;
    let event: Event = serde_json::from_str(json).expect("an old log line reads");
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(1, &[event]).unwrap();
    assert_eq!(db.stats(2).unwrap().won, 1);
    assert!(
        db.recent_matches(5).unwrap().is_empty(),
        "nothing to list without its detail"
    );
}

fn world() -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes2013,
    }])
}

fn seated(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(n as u64);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes2013,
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

/// Seats `a` and `b` in a quick-match-paired room, Ranking Match rather than
/// a Friendly Match lobby join - the only kind of PES 2013 room match this
/// project's evidence says is ranked (see `pes_world::records`'s module doc).
fn paired(w: &mut World, a: ConnId, b: ConnId) {
    w.apply(Command::QuickMatch {
        conn: a,
        criteria: pes_world::model::QuickMatchCriteria::default(),
    });
    w.apply(Command::QuickMatch {
        conn: b,
        criteria: pes_world::model::QuickMatchCriteria::default(),
    });
    w.apply(Command::AcceptQuickMatch { conn: a });
    w.apply(Command::AcceptQuickMatch { conn: b });
}

fn player_record(w: &mut World, conn: ConnId, profile: i32) -> pes_world::records::PlayerRecord {
    let out = w.apply(Command::GetPlayerRecord {
        conn,
        profile: ProfileId(profile),
        view: RecordView::Profile,
    });
    out.effects
        .into_iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::PlayerRecord(r),
                ..
            } => Some(*r),
            _ => None,
        })
        .expect("a record")
}

/// The World that played the matches and a World seeded from what storage
/// kept report the same thing.
#[test]
fn a_seeded_world_reports_what_the_playing_world_did() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pes.db");
    let mut played = world();
    let mut events = Vec::new();
    let (a, b) = (
        seated_logged(&mut played, 1, &mut events),
        seated_logged(&mut played, 2, &mut events),
    );
    paired(&mut played, a, b);
    let mut report = |w: &mut World, conn, report| {
        let out = w.apply(Command::ReportMatch {
            conn,
            report,
            at: 1_790_000_000,
        });
        events.extend(out.events);
    };
    for (goals, end) in [
        (
            1,
            MatchReport::Ended {
                reason: MatchEndReason::Normal,
            },
        ),
        (0, MatchReport::GaveUp),
    ] {
        report(
            &mut played,
            a,
            MatchReport::Sides {
                home: Some(ProfileId(1)),
                away: Some(ProfileId(2)),
                extras: Vec::new(),
            },
        );
        report(
            &mut played,
            a,
            MatchReport::Teams {
                home: Some(33),
                away: Some(44),
            },
        );
        for _ in 0..goals {
            report(&mut played, a, MatchReport::Goal { side: Side::Away });
        }
        report(&mut played, b, end);
    }
    let before = (
        player_record(&mut played, a, 1),
        player_record(&mut played, a, 2),
    );
    {
        let mut db = SqliteStorage::open(&path).unwrap();
        db.apply(1, &events).unwrap();
    }

    let db = SqliteStorage::open(&path).unwrap();
    let mut seeded = world();
    restore(&mut seeded, &db);
    let c = seated(&mut seeded, 3);
    let after = (
        player_record(&mut seeded, c, 1),
        player_record(&mut seeded, c, 2),
    );
    assert_eq!(before.0.stats, after.0.stats);
    assert_eq!(before.1.stats, after.1.stats);
    assert_eq!(before.0.matches, after.0.matches);
    // PES 2013 ranks by rating: profile 2 gave up its second match, which
    // costs more rating than profile 1's loss on goals, so it is second.
    assert_eq!((before.1.rank, after.1.rank), (2, 2));
    let s = after.1.stats;
    assert_eq!(
        (s.won, s.lost, s.disconnects),
        (1, 1, 1),
        "a win on goals, then giving up"
    );
}

/// A World's seat that keeps the events its login wrote, as the gate's log
/// would, so a restart reads its profile's title tag back.
fn seated_logged(w: &mut World, n: u32, events: &mut Vec<Event>) -> ConnId {
    let conn = ConnId(n as u64);
    let mut run = |cmd| events.extend(w.apply(cmd).events);
    run(Command::Connected {
        conn,
        title: pes_proto::Title::Pes2013,
    });
    run(Command::Authenticated {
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
    run(Command::SelectProfile {
        conn,
        profile: ProfileId(n as i32),
    });
    run(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    conn
}

/// Seed a World's records from storage as `pes_server::durability` does.
fn restore(w: &mut World, db: &SqliteStorage) {
    w.restore_match_ids(db.max_match_id().unwrap());
    w.records_mut().restore_stats(
        db.all_profile_stats()
            .unwrap()
            .into_iter()
            .map(|(p, s)| (ProfileId(p), s)),
    );
    w.records_mut()
        .restore_matches(db.recent_matches(pes_world::records::HISTORY_LEN).unwrap());
    w.records_mut().restore_titles(
        db.profile_titles()
            .unwrap()
            .into_iter()
            .map(|(p, t)| (ProfileId(p), t)),
    );
}

/// After a restart PES 2013's ranking still counts only PES 2013's players:
/// a PES 2021 player with a better record, tagged as it logged in, is in
/// neither the ranking nor the rank a PES 2013 record shows.
#[test]
fn a_restored_ranking_keeps_each_title_to_its_own_players() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pes.db");
    let mut played = world();
    let mut events = Vec::new();
    let (a, b) = (
        seated_logged(&mut played, 1, &mut events),
        seated_logged(&mut played, 2, &mut events),
    );
    paired(&mut played, a, b);
    for report in [
        MatchReport::Sides {
            home: Some(ProfileId(1)),
            away: Some(ProfileId(2)),
            extras: Vec::new(),
        },
        MatchReport::Goal { side: Side::Away },
        MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
    ] {
        events.extend(
            played
                .apply(Command::ReportMatch {
                    conn: a,
                    report,
                    at: 1_790_000_000,
                })
                .events,
        );
    }
    // A PES 2021 player: its login tags it, and two stored wins over a third
    // PES 2021 profile give it the best record on the server.
    let mut other = world();
    let mut seat = |n: u32| {
        let conn = ConnId(u64::from(n));
        events.extend(
            other
                .apply(Command::Connected {
                    conn,
                    title: pes_proto::Title::Pes2021,
                })
                .events,
        );
        events.extend(
            other
                .apply(Command::Authenticated {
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
                })
                .events,
        );
    };
    seat(10);
    seat(20);
    events.push(completed(&record(
        50,
        Some(Side::Home),
        MatchEndReason::Normal,
        None,
    )));
    events.push(completed(&record(
        51,
        Some(Side::Home),
        MatchEndReason::Normal,
        None,
    )));
    let playing = (
        player_record(&mut played, a, 2).rank,
        player_record(&mut played, a, 1).rank,
    );
    assert_eq!(playing, (1, 2));
    {
        let mut db = SqliteStorage::open(&path).unwrap();
        db.apply(1, &events).unwrap();
    }

    let db = SqliteStorage::open(&path).unwrap();
    let mut seeded = world();
    restore(&mut seeded, &db);
    let c = seated(&mut seeded, 3);
    let out = seeded.apply(Command::GetRanking {
        conn: c,
        from: 0,
        count: 100,
        around: None,
        order: pes_world::records::RankOrder::Rating,
    });
    let ranked: Vec<i32> = out
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::Ranking(r),
                ..
            } => Some(r.entries.iter().map(|e| e.profile.0).collect()),
            _ => None,
        })
        .expect("a ranking");
    assert_eq!(ranked, vec![2, 1], "profile 10 is PES 2021's");
    assert_eq!(
        (
            player_record(&mut seeded, c, 2).rank,
            player_record(&mut seeded, c, 1).rank
        ),
        playing
    );
    assert_eq!(
        seeded.records_mut().stats(ProfileId(10)).won,
        2,
        "the best record on the server"
    );
}

fn division_of(w: &mut World, conn: ConnId, profile: i32) -> pes_world::standings::DivisionReport {
    let out = w.apply(Command::GetDivision {
        conn,
        profile: ProfileId(profile),
        view: pes_world::standings::DivisionView::Info,
    });
    out.effects
        .into_iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::Division(r),
                ..
            } => Some(*r),
            _ => None,
        })
        .expect("a division")
}

/// Ratings and divisions come back after a restart as the playing World left
/// them: storage copies the outcome the World wrote into each record, and a
/// season that ended part way through the log ends the same way read back.
#[test]
fn ratings_and_divisions_survive_a_restart() {
    let rules = pes_world::standings::DivisionRules {
        divisions: 4,
        start_division: 4,
        season_matches: 2,
        promotion_points: 4,
        double_promotion_points: 7,
        relegation_points: 1,
        buffer: 0,
        ..pes_world::standings::DivisionRules::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pes.db");
    let mut played = world();
    played.records_mut().set_division_rules(rules);
    let mut events = Vec::new();
    let (a, b) = (
        seated_logged(&mut played, 1, &mut events),
        seated_logged(&mut played, 2, &mut events),
    );
    paired(&mut played, a, b);
    for _ in 0..3 {
        for report in [
            MatchReport::Sides {
                home: Some(ProfileId(1)),
                away: Some(ProfileId(2)),
                extras: Vec::new(),
            },
            MatchReport::Goal { side: Side::Home },
            MatchReport::Ended {
                reason: MatchEndReason::Normal,
            },
        ] {
            events.extend(
                played
                    .apply(Command::ReportMatch {
                        conn: a,
                        report,
                        at: 1_790_000_000,
                    })
                    .events,
            );
        }
    }
    let before = (
        division_of(&mut played, a, 1),
        division_of(&mut played, a, 2),
    );
    assert_eq!(
        (before.0.standing.division, before.0.standing.season_played),
        (3, 1),
        "promoted after two wins"
    );
    assert_eq!(before.1.standing.division, 4, "the bottom holds");
    assert!(before.0.stats.rating > pes_world::standings::START_RATING);
    assert!(before.1.stats.rating < pes_world::standings::START_RATING);
    {
        let mut db = SqliteStorage::open(&path).unwrap();
        db.apply(1, &events).unwrap();
    }

    let db = SqliteStorage::open(&path).unwrap();
    let stored = db.stats(1).unwrap();
    assert_eq!(
        (stored.rating, stored.standing),
        (before.0.stats.rating, before.0.standing)
    );
    let mut seeded = world();
    seeded.records_mut().set_division_rules(rules);
    restore(&mut seeded, &db);
    let c = seated(&mut seeded, 3);
    let after = (
        division_of(&mut seeded, c, 1),
        division_of(&mut seeded, c, 2),
    );
    assert_eq!(before.0.stats, after.0.stats);
    assert_eq!(before.1.stats, after.1.stats);
    assert_eq!(
        before.0.season, after.0.season,
        "the season under way lists the same match"
    );
    assert_eq!(before.0.season.len(), 1);
    assert_eq!((before.0.rank, after.0.rank), (1, 1));
}

/// A PES 2021 player in no lobby: the co-op menus never enter one.
fn coop_player(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(n as u64);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes2021,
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
    conn
}

fn coop_card(w: &mut World, conn: ConnId, profile: i32) -> pes_world::model::PlayerCard {
    let out = w.apply(Command::GetCoopProfile {
        conn,
        profile: ProfileId(profile),
    });
    out.effects
        .into_iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::CoopProfile(card),
                ..
            } => Some(*card),
            _ => None,
        })
        .expect("a co-op profile")
}

/// A co-op match against the COM, played by a group of two, counts for both
/// players' co-op profiles, survives a restart, and lists the COM nowhere.
#[test]
fn a_coop_match_against_the_com_is_kept_for_both_players() {
    use pes_world::coop::{CoopCommand, CoopEntry};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pes.db");
    let lobby = LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes2021,
    };
    let mut played = World::new([lobby.clone()]);
    let (a, b) = (coop_player(&mut played, 1), coop_player(&mut played, 2));
    played.apply(Command::Coop(CoopCommand::GroupSearch { conn: a }));
    played.apply(Command::Coop(CoopCommand::GroupSearch { conn: b }));
    played.apply(Command::Coop(CoopCommand::VsCom {
        conn: a,
        entries: vec![
            CoopEntry::player(ProfileId(1)),
            CoopEntry::player(ProfileId(2)),
        ],
        level_min: 2,
        level_max: 2,
        my_team: None,
        vs_team: None,
    }));
    let mut events = Vec::new();
    for conn in [a, b] {
        events.extend(played.apply(Command::AcceptQuickMatch { conn }).events);
    }
    for (conn, report) in [
        (
            a,
            MatchReport::Sides {
                home: Some(ProfileId(1)),
                away: None,
                extras: Vec::new(),
            },
        ),
        (a, MatchReport::Period(Period::FirstHalf)),
        (b, MatchReport::Goal { side: Side::Away }),
        (
            b,
            MatchReport::Ended {
                reason: MatchEndReason::Normal,
            },
        ),
    ] {
        events.extend(
            played
                .apply(Command::ReportMatch {
                    conn,
                    report,
                    at: 1_790_000_000,
                })
                .events,
        );
    }
    let before = (coop_card(&mut played, a, 1), coop_card(&mut played, a, 2));
    assert_eq!(
        (before.0.stats.coop_vscom, before.0.stats.coop_points),
        (1, 10),
        "a loss to the COM"
    );
    assert_eq!(
        before.0.stats, before.1.stats,
        "the member counts as the leader does"
    );
    {
        let mut db = SqliteStorage::open(&path).unwrap();
        db.apply(1, &events).unwrap();
    }

    let db = SqliteStorage::open(&path).unwrap();
    assert_eq!(db.stats(2).unwrap(), before.1.stats);
    assert_eq!(
        db.stats(0).unwrap(),
        Default::default(),
        "the COM has no row of its own"
    );
    let mut seeded = World::new([lobby]);
    seeded.restore_match_ids(db.max_match_id().unwrap());
    seeded.records_mut().restore_stats(
        db.all_profile_stats()
            .unwrap()
            .into_iter()
            .map(|(p, s)| (ProfileId(p), s)),
    );
    seeded
        .records_mut()
        .restore_matches(db.recent_matches(pes_world::records::HISTORY_LEN).unwrap());
    let (a, b) = (coop_player(&mut seeded, 1), coop_player(&mut seeded, 2));
    let after = (coop_card(&mut seeded, a, 1), coop_card(&mut seeded, b, 2));
    assert_eq!(
        (before.0.stats, before.1.stats),
        (after.0.stats, after.1.stats)
    );
    assert_eq!(after.1.stats.coop_level(), 1);
    assert_eq!(
        seeded.records_mut().history(ProfileId(2)).len(),
        1,
        "the member's history has the match"
    );
}
