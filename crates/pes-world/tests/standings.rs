//! Ratings, league points and Online Divisions moving with finished matches,
//! through a real World.

use pes_world::command::{Effect, Event, MatchEndReason, MatchReport, Message};
use pes_world::ids::{ConnId, LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Period, Profile, RelayPolicy, Side};
use pes_world::records::MatchRecord;
use pes_world::standings::{
    DivisionReport, DivisionRules, DivisionView, Finish, ResultLine, START_RATING,
};
use pes_world::{Command, LobbyConfig, Outcome, World};

fn world() -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes2021,
    }])
}

fn seated(w: &mut World, n: u32) -> ConnId {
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
    w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    conn
}

/// Two players a ranked search paired, so their matches count: a Friendly
/// Match lobby room's do not.
fn two_in_a_room(w: &mut World) -> (ConnId, ConnId) {
    let (a, b) = (seated(w, 1), seated(w, 2));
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
    (a, b)
}

fn report(w: &mut World, conn: ConnId, report: MatchReport) -> Outcome {
    w.apply(Command::ReportMatch {
        conn,
        report,
        at: 1_790_000_000,
    })
}

/// One match, 1 at home, with these goals, ended normally by the host.
fn play(w: &mut World, a: ConnId, home: u8, away: u8) -> Outcome {
    report(
        w,
        a,
        MatchReport::Sides {
            home: Some(ProfileId(1)),
            away: Some(ProfileId(2)),
            extras: Vec::new(),
        },
    );
    report(w, a, MatchReport::Period(Period::FirstHalf));
    for _ in 0..home {
        report(w, a, MatchReport::Goal { side: Side::Home });
    }
    for _ in 0..away {
        report(w, a, MatchReport::Goal { side: Side::Away });
    }
    report(
        w,
        a,
        MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
    )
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

fn lines(out: &Outcome, conn: ConnId) -> Vec<ResultLine> {
    sent_to(out, conn)
        .into_iter()
        .find_map(|m| match m {
            Message::MatchResult { lines, .. } => Some(lines),
            _ => None,
        })
        .expect("a result")
}

fn completed(out: &Outcome) -> MatchRecord {
    out.events
        .iter()
        .find_map(|e| match e {
            Event::MatchCompleted {
                record: Some(r), ..
            } => Some((**r).clone()),
            _ => None,
        })
        .expect("a recorded match")
}

fn division(w: &mut World, conn: ConnId, profile: i32, view: DivisionView) -> DivisionReport {
    let out = w.apply(Command::GetDivision {
        conn,
        profile: ProfileId(profile),
        view,
    });
    match sent_to(&out, conn).pop() {
        Some(Message::Division(r)) => *r,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_win_moves_both_ratings_and_the_result_says_by_how_much() {
    let mut w = world();
    let (a, b) = two_in_a_room(&mut w);
    let end = play(&mut w, a, 2, 0);

    let l = lines(&end, b);
    assert_eq!(l.len(), 2);
    let (home, away) = (&l[0], &l[1]);
    assert_eq!(
        (home.profile, home.side, away.profile, away.side),
        (ProfileId(1), Side::Home, ProfileId(2), Side::Away)
    );
    assert_eq!(
        (home.progress.rating_before, home.progress.rating_after),
        (START_RATING, START_RATING + 16)
    );
    assert_eq!(
        (away.progress.rating_before, away.progress.rating_after),
        (START_RATING, START_RATING - 16)
    );
    assert_eq!((home.progress.points, away.progress.points), (3, 0));
    assert_eq!(
        (home.stats.points(), home.stats.current_rating()),
        (3, START_RATING + 16)
    );

    // The record the event carries holds the same outcome, so storage can
    // copy it rather than work it out again.
    let r = completed(&end);
    assert_eq!(
        r.home.progress.map(|p| p.rating_after),
        Some(START_RATING + 16)
    );
    assert_eq!(r.away.progress.map(|p| p.finish), Some(Finish::Loss));

    // Every later read sees it: the record, the card, the profile.
    let card = w.apply(Command::GetPlayerCard {
        conn: a,
        profile: ProfileId(2),
    });
    match sent_to(&card, a).pop() {
        Some(Message::PlayerCard(c)) => assert_eq!(c.stats.current_rating(), START_RATING - 16),
        other => panic!("{other:?}"),
    }
    let detail = w.apply(Command::GetProfileDetail {
        conn: a,
        profile: ProfileId(1),
    });
    match sent_to(&detail, a).pop() {
        Some(Message::ProfileDetail(p)) => {
            assert_eq!((p.rating, p.points), (START_RATING as u16 + 16, 3))
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_draw_between_equals_changes_no_rating() {
    let mut w = world();
    let (a, b) = two_in_a_room(&mut w);
    let l = lines(&play(&mut w, a, 1, 1), b);
    assert!(l
        .iter()
        .all(|x| x.progress.rating_after == START_RATING && x.progress.points == 1));
}

#[test]
fn a_player_who_gives_up_loses_rating_whatever_the_score() {
    let mut w = world();
    let (a, b) = two_in_a_room(&mut w);
    report(
        &mut w,
        a,
        MatchReport::Sides {
            home: Some(ProfileId(1)),
            away: Some(ProfileId(2)),
            extras: Vec::new(),
        },
    );
    report(&mut w, a, MatchReport::Period(Period::FirstHalf));
    report(&mut w, a, MatchReport::Goal { side: Side::Home });
    let end = report(&mut w, a, MatchReport::GaveUp);
    let l = lines(&end, b);
    assert_eq!(
        l[0].progress.finish,
        Finish::Loss,
        "the quitter was leading and still lost"
    );
    assert!(l[0].progress.rating_after < START_RATING);
    assert!(l[1].progress.rating_after > START_RATING);
}

#[test]
fn a_no_contest_moves_nobody() {
    let mut w = world();
    let (a, b) = two_in_a_room(&mut w);
    report(
        &mut w,
        a,
        MatchReport::Sides {
            home: Some(ProfileId(1)),
            away: Some(ProfileId(2)),
            extras: Vec::new(),
        },
    );
    report(&mut w, a, MatchReport::Period(Period::FirstHalf));
    let end = report(
        &mut w,
        a,
        MatchReport::Ended {
            reason: MatchEndReason::Abnormal,
        },
    );
    assert!(lines(&end, b).is_empty());
    assert_eq!(completed(&end).home.progress, None);
    let d = division(&mut w, a, 0, DivisionView::Info);
    assert_eq!((d.standing.season_played, d.stats.rating), (0, 0));
}

#[test]
fn a_season_of_wins_promotes_and_a_season_of_losses_relegates() {
    let mut w = world();
    w.records_mut().set_division_rules(DivisionRules {
        divisions: 5,
        start_division: 4,
        season_matches: 3,
        promotion_points: 6,
        double_promotion_points: 9,
        relegation_points: 2,
        buffer: 0,
        ..DivisionRules::default()
    });
    let (a, b) = two_in_a_room(&mut w);

    let fresh = division(&mut w, b, 2, DivisionView::Info);
    assert_eq!(
        (fresh.standing.division, fresh.standing.season_played),
        (4, 0),
        "placed at the start"
    );

    play(&mut w, a, 1, 0);
    let mid = division(&mut w, a, 0, DivisionView::Info);
    assert_eq!(
        (
            mid.standing.division,
            mid.standing.season_played,
            mid.standing.season_points
        ),
        (4, 1, 3)
    );
    assert_eq!(mid.season.len(), 1);
    assert_eq!(
        (
            mid.season[0].points,
            mid.season[0].side,
            mid.season[0].opponent_name.as_str()
        ),
        (3, Side::Home, "p2")
    );
    assert_eq!((mid.season[0].home_score, mid.season[0].away_score), (1, 0));

    play(&mut w, a, 2, 0);
    let end = play(&mut w, a, 3, 0);
    let l = lines(&end, a);
    assert_eq!(
        (
            l[0].progress.standing.division,
            l[0].progress.standing.last_change
        ),
        (2, 2),
        "nine points goes up two"
    );
    assert_eq!(
        (
            l[1].progress.standing.division,
            l[1].progress.standing.last_change
        ),
        (5, -1),
        "none goes down one"
    );

    let winner = division(&mut w, a, 1, DivisionView::Info);
    assert_eq!(
        (
            winner.standing.division,
            winner.standing.season,
            winner.standing.season_played
        ),
        (2, 1, 0)
    );
    assert!(winner.season.is_empty(), "a new season has no matches yet");
    let loser = division(&mut w, a, 2, DivisionView::Points);
    assert_eq!(
        (loser.view, loser.standing.division, loser.rank),
        (DivisionView::Points, 5, 1)
    );
    assert_eq!(loser.stats.lost, 3);
}

#[test]
fn an_admin_moves_a_profile_between_divisions_within_the_rules() {
    let mut w = world();
    let rules = DivisionRules {
        divisions: 5,
        start_division: 5,
        ..DivisionRules::default()
    };
    w.records_mut().set_division_rules(rules);
    let p = ProfileId(40);

    let out = w.apply(Command::AdminSetStanding {
        profile: p,
        division: Some(2),
        season_points: Some(9),
        ladder: None,
    });
    let stored = out.events.iter().find_map(|e| match e {
        Event::StatsRecounted { profile, stats } if *profile == p => Some(**stats),
        _ => None,
    });
    let stored = stored.expect("the change is stored");
    assert_eq!(
        (stored.standing.division, stored.standing.season_points),
        (2, 9)
    );
    assert_eq!(w.records_mut().standing(p).division, 2);

    // A division past the last is held to it, zero to the first; a field
    // left out is kept.
    w.apply(Command::AdminSetStanding {
        profile: p,
        division: Some(99),
        season_points: None,
        ladder: None,
    });
    let s = w.records_mut().standing(p);
    assert_eq!((s.division, s.season_points), (5, 9));
    w.apply(Command::AdminSetStanding {
        profile: p,
        division: Some(0),
        season_points: None,
        ladder: Some(5000),
    });
    assert_eq!(w.records_mut().standing(p).division, 1);
    assert_eq!(w.records_mut().stats(p).ladder, 1000);
}
