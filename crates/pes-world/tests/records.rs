//! Finished matches becoming statistics and history, and the reads that
//! report them, through a real World.

use pes_world::command::{Effect, Event, MatchEndReason, MatchReport, Message};
use pes_world::ids::{ConnId, LobbyId, MatchId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Period, Profile, RelayPolicy, Side};
use pes_world::records::{
    MatchRecord, MatchSide, PlayerRecord, PlayerStats, RankOrder, RecordView,
};
use pes_world::{Command, LobbyConfig, Outcome, World};

const AT: i64 = 1_790_000_000;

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

/// Players 1 and 2 in one room, 1 at home, paired by quick match - Ranking
/// Match rather than a Friendly Match lobby join, the only PES 2013 room kind
/// this project's evidence says is ranked (see `pes_world::records`'s module
/// doc). Everything built on this helper is testing ranked counting.
fn two_in_a_room() -> (World, ConnId, ConnId) {
    let mut w = world();
    let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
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
    report(
        &mut w,
        a,
        MatchReport::Sides {
            home: Some(ProfileId(1)),
            away: Some(ProfileId(2)),
            extras: Vec::new(),
        },
    );
    (w, a, b)
}

fn report(w: &mut World, conn: ConnId, report: MatchReport) -> Outcome {
    w.apply(Command::ReportMatch {
        conn,
        report,
        at: AT,
    })
}

fn sent_to(out: &Outcome, target: ConnId) -> Vec<Message> {
    out.effects
        .iter()
        .flat_map(|e| match e {
            Effect::Send { conn, message } if *conn == target => vec![message.clone()],
            Effect::Broadcast { conns, message } if conns.contains(&target) => {
                vec![message.clone()]
            }
            _ => vec![],
        })
        .collect()
}

fn record_of(w: &mut World, conn: ConnId, profile: i32, view: RecordView) -> PlayerRecord {
    let out = w.apply(Command::GetPlayerRecord {
        conn,
        profile: ProfileId(profile),
        view,
    });
    match sent_to(&out, conn).pop() {
        Some(Message::PlayerRecord(r)) => *r,
        other => panic!("{other:?}"),
    }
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

#[test]
fn a_played_match_is_recorded_counted_and_listed() {
    let (mut w, a, b) = two_in_a_room();
    report(
        &mut w,
        a,
        MatchReport::Teams {
            home: Some(101),
            away: Some(202),
        },
    );
    report(&mut w, a, MatchReport::Period(Period::FirstHalf));
    report(&mut w, a, MatchReport::Goal { side: Side::Home });
    report(&mut w, a, MatchReport::Period(Period::SecondHalf));
    report(&mut w, a, MatchReport::Goal { side: Side::Home });
    report(&mut w, a, MatchReport::Goal { side: Side::Away });
    let end = report(
        &mut w,
        a,
        MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
    );

    let recorded = completed(&end);
    assert_eq!(recorded.len(), 1, "{:?}", end.events);
    let r = &recorded[0];
    assert_eq!(
        (r.home.goals[0], r.home.goals[1], r.away.goals[1]),
        (1, 1, 1)
    );
    assert_eq!((r.home.team, r.away.team), (Some(101), Some(202)));
    assert_eq!((r.home.name.as_str(), r.away.name.as_str()), ("p1", "p2"));
    assert_eq!(
        (r.date, r.winner, r.last_period),
        (AT, Some(Side::Home), Period::SecondHalf)
    );
    assert!(matches!(
        end.events[0],
        Event::MatchCompleted { score: (2, 1), .. }
    ));
    assert!(!end
        .events
        .iter()
        .any(|e| matches!(e, Event::MatchAbandoned { .. })));

    // The result the players are sent is unchanged.
    assert!(sent_to(&end, b).iter().any(|m| matches!(
        m,
        Message::MatchResult {
            winner: Some(Side::Home),
            ..
        }
    )));

    let home = record_of(&mut w, b, 1, RecordView::Profile);
    assert_eq!(
        (
            home.stats.played,
            home.stats.won,
            home.stats.goals_for,
            home.stats.goals_against
        ),
        (1, 1, 2, 1)
    );
    assert_eq!((home.name.as_str(), home.rank), ("p1", 1));
    let away = record_of(&mut w, b, 0, RecordView::MatchResults);
    assert_eq!(
        (away.profile, away.stats.lost, away.rank),
        (ProfileId(2), 1, 2)
    );
    assert_eq!(away.matches.len(), 1);
    assert_eq!(away.matches[0].match_id, r.match_id);

    // The profile a read of the player's own record renders carries it too.
    let detail = w.apply(Command::GetProfileDetail {
        conn: a,
        profile: ProfileId(1),
    });
    match sent_to(&detail, a).pop() {
        Some(Message::ProfileDetail(p)) => assert_eq!((p.stats.won, p.games), (1, 1)),
        other => panic!("{other:?}"),
    }

    // A second end, from the other client, records nothing more.
    let again = report(
        &mut w,
        b,
        MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
    );
    assert!(completed(&again).is_empty());
}

#[test]
fn giving_up_loses_and_counts_a_disconnection_against_the_quitter() {
    let (mut w, a, b) = two_in_a_room();
    report(&mut w, a, MatchReport::Goal { side: Side::Away });
    let out = report(&mut w, b, MatchReport::GaveUp);
    let r = &completed(&out)[0];
    assert_eq!(
        (r.winner, r.reason, r.abandoned_by),
        (Some(Side::Home), MatchEndReason::GaveUp, Some(ProfileId(2)))
    );
    let order: Vec<&str> = out
        .events
        .iter()
        .filter(|e| !matches!(e, Event::MatchEndedEarly { .. }))
        .map(|e| match e {
            Event::MatchCompleted { .. } => "completed",
            Event::MatchAbandoned { .. } => "abandoned",
            _ => "other",
        })
        .collect();
    assert_eq!(
        order,
        vec!["completed", "abandoned"],
        "the match's row comes before its abandonment"
    );
    let quitter = record_of(&mut w, a, 2, RecordView::FinishRate).stats;
    assert_eq!(
        (quitter.lost, quitter.disconnects, quitter.disconnect_losses),
        (1, 1, 1)
    );
    assert_eq!(quitter.goals_for, 1, "the goal stands");
    assert_eq!(
        record_of(&mut w, a, 1, RecordView::Profile)
            .stats
            .disconnect_wins,
        1
    );
}

#[test]
fn a_forfeit_counts_against_the_player_who_was_lost() {
    let (mut w, a, _b) = two_in_a_room();
    let out = report(
        &mut w,
        a,
        MatchReport::Ended {
            reason: MatchEndReason::Forfeited,
        },
    );
    let r = &completed(&out)[0];
    assert_eq!(
        (r.winner, r.abandoned_by),
        (Some(Side::Home), Some(ProfileId(2)))
    );
    assert!(out
        .events
        .iter()
        .any(|e| matches!(e, Event::MatchAbandoned { by, .. } if *by == ProfileId(2))));
}

#[test]
fn an_abnormal_end_is_kept_and_counts_for_nobody() {
    let (mut w, a, b) = two_in_a_room();
    report(&mut w, a, MatchReport::Goal { side: Side::Home });
    let out = report(
        &mut w,
        b,
        MatchReport::Ended {
            reason: MatchEndReason::Abnormal,
        },
    );
    assert!(completed(&out)[0].is_no_contest());
    let r = record_of(&mut w, a, 1, RecordView::MatchResults);
    assert_eq!(r.stats, PlayerStats::default());
    assert_eq!(r.matches.len(), 1, "history still lists it");
    assert_eq!(r.rank, 0);
}

#[test]
fn teams_reported_after_the_result_complete_the_recorded_match() {
    let (mut w, a, b) = two_in_a_room();
    report(
        &mut w,
        a,
        MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
    );
    let out = report(
        &mut w,
        b,
        MatchReport::Teams {
            home: Some(7),
            away: Some(8),
        },
    );
    let id = record_of(&mut w, a, 1, RecordView::MatchResults).matches[0].match_id;
    assert_eq!(
        out.events,
        vec![Event::MatchTeamsRecorded {
            match_id: id,
            home: Some(7),
            away: Some(8)
        }]
    );
    let listed = &record_of(&mut w, a, 2, RecordView::MatchResults).matches[0];
    assert_eq!((listed.home.team, listed.away.team), (Some(7), Some(8)));
    // Said once: the same teams again change nothing.
    assert!(report(
        &mut w,
        a,
        MatchReport::Teams {
            home: Some(7),
            away: Some(8)
        }
    )
    .events
    .is_empty());
}

#[test]
fn a_match_with_no_reported_sides_is_not_recorded() {
    let mut w = world();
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
    // A participant by entering, since no sides name one.
    w.apply(Command::SetParticipation {
        conn: a,
        participation: pes_world::model::Participation::Playing,
    });
    let out = report(
        &mut w,
        a,
        MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
    );
    assert!(out.events.is_empty());
    assert!(sent_to(&out, b)
        .iter()
        .any(|m| matches!(m, Message::MatchResult { .. })));
}

#[test]
fn match_ids_continue_past_a_restored_one() {
    let (mut w, a, _b) = two_in_a_room();
    w.restore_match_ids(41);
    let out = report(
        &mut w,
        a,
        MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
    );
    assert_eq!(completed(&out)[0].match_id, MatchId(42));
}

/// The live case: a player rated 498 with more league points was ranked
/// above one rated 502. PES 2013's ranking and the rank its records show
/// follow the rating; the points order is still there to be asked for.
#[test]
fn pes2013_ranks_by_rating() {
    let mut w = world();
    let a = seated(&mut w, 1);
    w.records_mut().restore_stats([
        (
            ProfileId(1),
            PlayerStats {
                played: 3,
                won: 3,
                rating: 498,
                ..Default::default()
            },
        ),
        (
            ProfileId(2),
            PlayerStats {
                played: 3,
                won: 1,
                rating: 502,
                ..Default::default()
            },
        ),
        (
            ProfileId(3),
            PlayerStats {
                played: 3,
                won: 2,
                rating: 500,
                ..Default::default()
            },
        ),
    ]);
    tag(&mut w, 1..=3, pes_proto::Title::Pes2013);
    let order = |w: &mut World, order| {
        let out = w.apply(Command::GetRanking {
            conn: a,
            from: 0,
            count: 100,
            around: None,
            order,
        });
        match sent_to(&out, a).pop() {
            Some(Message::Ranking(r)) => {
                r.entries.iter().map(|e| e.profile.0).collect::<Vec<i32>>()
            }
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(order(&mut w, RankOrder::Rating), vec![2, 3, 1]);
    assert_eq!(order(&mut w, RankOrder::Points), vec![1, 3, 2]);
    assert_eq!(order(&mut w, RankOrder::Won), vec![1, 3, 2]);
    assert_eq!(
        record_of(&mut w, a, 2, RecordView::LastLogin).rank,
        1,
        "the record's rank is the rating's"
    );
    assert_eq!(record_of(&mut w, a, 1, RecordView::LastLogin).rank, 3);
}

/// Tag stored profiles with a title, as a restart reads them back from
/// `Event::ProfileTitled`.
fn tag(w: &mut World, profiles: std::ops::RangeInclusive<i32>, title: pes_proto::Title) {
    w.records_mut()
        .restore_titles(profiles.map(|p| (ProfileId(p), title.as_str().to_string())));
}

fn ranking_of(w: &mut World, conn: ConnId) -> Vec<i32> {
    let out = w.apply(Command::GetRanking {
        conn,
        from: 0,
        count: 100,
        around: None,
        order: RankOrder::Rating,
    });
    match sent_to(&out, conn).pop() {
        Some(Message::Ranking(r)) => r.entries.iter().map(|e| e.profile.0).collect(),
        other => panic!("{other:?}"),
    }
}

/// The live case: a PES 2021 profile rated 527 ranked first on PES 2013.
/// Each title's ranking, and the rank a record shows, count only that
/// title's players; WE2007 is ranked with PES6.
#[test]
fn each_title_ranks_its_own_players() {
    let mut w = world();
    let a = seated(&mut w, 1);
    let rated = |rating| PlayerStats {
        played: 3,
        won: 1,
        rating,
        ..Default::default()
    };
    w.records_mut().restore_stats([
        (ProfileId(1), rated(500)),
        (ProfileId(2), rated(510)),
        (ProfileId(3), rated(527)),
        (ProfileId(4), rated(530)),
        (ProfileId(5), rated(540)),
        (ProfileId(6), rated(560)),
    ]);
    tag(&mut w, 2..=2, pes_proto::Title::Pes2013);
    tag(&mut w, 3..=3, pes_proto::Title::Pes2021);
    tag(&mut w, 4..=4, pes_proto::Title::Pes6);
    tag(&mut w, 5..=5, pes_proto::Title::We2007);
    // Profile 6 was never tagged: it is in no title's ranking.
    assert_eq!(ranking_of(&mut w, a), vec![2, 1], "PES 2013 players only");
    assert_eq!(record_of(&mut w, a, 1, RecordView::LastLogin).rank, 2);
    assert_eq!(
        record_of(&mut w, a, 3, RecordView::Profile).rank,
        1,
        "a PES 2021 profile placed among PES 2013's"
    );

    // A PES 2021 login is tagged as it arrives and ranked with PES 2021.
    let c = ConnId(30);
    w.apply(Command::Connected {
        conn: c,
        title: pes_proto::Title::Pes2021,
    });
    w.apply(Command::Authenticated {
        conn: c,
        account: Account {
            id: UserId(30),
            display_name: Name::new("user30"),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(ProfileId(30), UserId(30), Name::new("p30"))],
    });
    w.records_mut().restore_stats([(ProfileId(30), rated(600))]);
    assert_eq!(ranking_of(&mut w, c), vec![30, 3]);
    assert_eq!(ranking_of(&mut w, a), vec![2, 1], "still PES 2013's alone");

    let d = ConnId(40);
    w.apply(Command::Connected {
        conn: d,
        title: pes_proto::Title::Pes6,
    });
    assert_eq!(
        ranking_of(&mut w, d),
        vec![5, 4],
        "PES6 and WE2007 together"
    );
}

#[test]
fn the_ranking_pages_and_finds_a_player() {
    let mut w = world();
    let a = seated(&mut w, 1);
    let stats = |won| PlayerStats {
        played: 3,
        won,
        ..Default::default()
    };
    w.records_mut()
        .restore_stats((1..=5).map(|p| (ProfileId(p), stats(p as u32 % 4))));
    tag(&mut w, 1..=5, pes_proto::Title::Pes2013);
    w.restore_profiles([(ProfileId(3), "three".to_string())]);
    let page = |w: &mut World, from, count, around| {
        let out = w.apply(Command::GetRanking {
            conn: a,
            from,
            count,
            around,
            order: RankOrder::Points,
        });
        match sent_to(&out, a).pop() {
            Some(Message::Ranking(r)) => *r,
            other => panic!("{other:?}"),
        }
    };
    let all = page(&mut w, 0, 100, None);
    assert_eq!(all.total, 5);
    let order: Vec<i32> = all.entries.iter().map(|e| e.profile.0).collect();
    assert_eq!(order, vec![3, 2, 1, 5, 4]);
    assert_eq!(
        (all.entries[0].rank, all.entries[0].name.as_str()),
        (1, "three")
    );
    let second = page(&mut w, 2, 2, None);
    assert_eq!((second.from, second.entries[0].rank), (2, 3));
    let mine = page(&mut w, 0, 2, Some(ProfileId(5)));
    assert_eq!(mine.from, 2, "the page holding player 5, fourth");
}

#[test]
fn restored_statistics_and_history_are_what_a_read_reports() {
    let mut w = world();
    let a = seated(&mut w, 1);
    let side = |p: i32, name: &str| MatchSide {
        profile: ProfileId(p),
        name: name.into(),
        team: Some(9),
        goals: [1, 0, 0, 0, 0],
        progress: None,
    };
    let old = MatchRecord {
        match_id: MatchId(3),
        date: 100,
        home: side(1, "p1"),
        away: side(7, "seven"),
        winner: None,
        reason: MatchEndReason::Normal,
        abandoned_by: None,
        last_period: Period::SecondHalf,
        duration: 0,
        started_at: 0,
        extras: Vec::new(),
        ranked: true,
        coop: None,
        season: 0,
        extra: None,
    };
    w.records_mut().restore_stats([(
        ProfileId(7),
        PlayerStats {
            played: 12,
            drawn: 12,
            ..Default::default()
        },
    )]);
    w.records_mut().restore_matches([old.clone()]);
    let seven = record_of(&mut w, a, 7, RecordView::Profile);
    assert_eq!(
        (
            seven.name.as_str(),
            seven.stats.played,
            seven.matches.clone()
        ),
        ("seven", 12, vec![old])
    );
}

#[test]
fn a_fixed_binary_match_is_counted_by_the_same_rule() {
    let mut w = world();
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
    w.apply(Command::StartMatch { conn: a });
    w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    w.apply(Command::ReportGoal {
        conn: a,
        side: Side::Away,
    });
    let out = w.apply(Command::Disconnected { conn: b });
    let r = &completed(&out)[0];
    assert_eq!(
        (r.winner, r.abandoned_by),
        (Some(Side::Away), Some(ProfileId(2))),
        "the score decides this era's result"
    );
    let leaver = record_of(&mut w, a, 2, RecordView::Profile).stats;
    assert_eq!((leaver.won, leaver.disconnects), (1, 1));
}

/// A fixed-binary drop at 0-0 under the default policy is a draw in every
/// count, the rating included, with the leaver's disconnect counted (observed
/// with two PES6 clients: the profile showed a draw beside a loss's rating).
#[test]
fn a_drop_at_level_scores_is_a_draw_everywhere_with_the_disconnect_counted() {
    let mut w = world();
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
    w.apply(Command::StartMatch { conn: a });
    w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    w.apply(Command::Disconnected { conn: b });
    let leaver = record_of(&mut w, a, 2, RecordView::Profile).stats;
    let stayer = record_of(&mut w, a, 1, RecordView::Profile).stats;
    assert_eq!((leaver.drawn, leaver.lost, leaver.disconnects), (1, 0, 1));
    assert_eq!(
        leaver.rating, stayer.rating,
        "a draw between equals moves neither rating"
    );
}

/// A PES 2013 Friendly Match lobby room - an ordinary `CreateRoom`/`JoinRoom`,
/// with no quick-match pairing - moves no rating and no win/draw/loss:
/// OBSERVED, the lobby's own in-room help text says such a match "will have
/// no effect on your overall rankings" (see `pes_world::records`'s module
/// doc). The match is still kept in history, and a walkout still counts a
/// disconnection (chosen: the profile's Courtesy Rating section is separate
/// from its Ranking Match page).
#[test]
fn a_friendly_match_lobby_room_is_kept_but_not_ranked() {
    let mut w = world();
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
    report(
        &mut w,
        a,
        MatchReport::Sides {
            home: Some(ProfileId(1)),
            away: Some(ProfileId(2)),
            extras: Vec::new(),
        },
    );
    report(&mut w, a, MatchReport::Goal { side: Side::Home });
    let end = report(
        &mut w,
        a,
        MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
    );
    let recorded = completed(&end);
    assert_eq!(recorded.len(), 1, "kept in history");
    assert!(!recorded[0].ranked);

    let home = record_of(&mut w, b, 1, RecordView::Profile).stats;
    assert_eq!(
        (home.played, home.won, home.rating),
        (0, 0, 0),
        "no ranking effect"
    );
    assert_eq!(
        record_of(&mut w, b, 1, RecordView::MatchResults)
            .matches
            .len(),
        1,
        "history keeps it anyway"
    );

    // A walkout from a friendly match still counts a disconnection.
    report(
        &mut w,
        a,
        MatchReport::Sides {
            home: Some(ProfileId(1)),
            away: Some(ProfileId(2)),
            extras: Vec::new(),
        },
    );
    let out = report(&mut w, b, MatchReport::GaveUp);
    assert!(!completed(&out)[0].ranked);
    let quitter = record_of(&mut w, a, 2, RecordView::Profile).stats;
    assert_eq!(
        (quitter.disconnects, quitter.lost),
        (1, 0),
        "courtesy counts it, ranking does not"
    );
}

/// A search whose mode leaves records alone (PES 2017's Quick Match) is kept
/// in history and counts toward nothing.
#[test]
fn an_unranked_mode_s_pairing_is_kept_but_not_ranked() {
    let mut w = world();
    let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
    let criteria = pes_world::model::QuickMatchCriteria {
        unranked: true,
        ..Default::default()
    };
    w.apply(Command::QuickMatch { conn: a, criteria });
    w.apply(Command::QuickMatch { conn: b, criteria });
    w.apply(Command::AcceptQuickMatch { conn: a });
    w.apply(Command::AcceptQuickMatch { conn: b });
    report(
        &mut w,
        a,
        MatchReport::Sides {
            home: Some(ProfileId(1)),
            away: Some(ProfileId(2)),
            extras: Vec::new(),
        },
    );
    report(&mut w, a, MatchReport::Goal { side: Side::Away });
    let end = report(
        &mut w,
        a,
        MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
    );
    let recorded = completed(&end);
    assert_eq!(recorded.len(), 1, "kept in history");
    assert!(!recorded[0].ranked);
    let away = record_of(&mut w, a, 2, RecordView::Profile).stats;
    assert_eq!(
        (away.played, away.won, away.rating),
        (0, 0, 0),
        "no ranking effect"
    );
}

#[test]
fn a_player_with_no_matches_is_in_no_ranking() {
    let mut w = world();
    w.records_mut().restore_stats([
        (
            ProfileId(1),
            PlayerStats {
                played: 1,
                won: 1,
                ..Default::default()
            },
        ),
        (ProfileId(2), PlayerStats::default()),
    ]);
    let r = w.records_mut();
    let ids: Vec<_> = r
        .ranking_by(RankOrder::Points)
        .iter()
        .map(|(p, _)| *p)
        .collect();
    assert_eq!(ids, vec![ProfileId(1)]);
    assert_eq!(r.rank_of_by(ProfileId(2), RankOrder::Points), 0);
}
