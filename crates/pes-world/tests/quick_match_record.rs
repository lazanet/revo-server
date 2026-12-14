//! A paired PES6 quick match is recorded like a room match.
//!
//! The command sequence is the one two retail PES6 clients sent for a played
//! match (observed, 2026-10-01): team selection and a ready byte from each,
//! one goal reported by the home client, then both back at the menu asking
//! what the match did. The pairing never put either player in a room, so the
//! reports attach to the room that holds their reservations.

use pes_world::command::{Effect, Message, QuickMatchReport};
use pes_world::ids::{ConnId, LobbyId, ProfileId, UserId};
use pes_world::model::{
    Account, DisconnectPolicy, Name, Profile, QuickMatchCriteria, RelayPolicy, Side,
};
use pes_world::{Command, Event, LobbyConfig, Outcome, World};

fn world() -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "England".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }])
}

fn seated(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(u64::from(n));
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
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
            Name::new(format!("player{n}")),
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

/// Two players paired by a search. The first to search holds the first seat,
/// which is home.
fn paired(w: &mut World) -> (ConnId, ConnId) {
    let criteria = QuickMatchCriteria {
        minutes: 10,
        similar_rating: false,
        chat: true,
        mode: 0,
        unranked: false,
    };
    let (a, b) = (seated(w, 3), seated(w, 4));
    w.apply(Command::QuickMatch { conn: a, criteria });
    w.apply(Command::QuickMatch { conn: b, criteria });
    (a, b)
}

fn report(w: &mut World, conn: ConnId, report: QuickMatchReport) -> Outcome {
    w.apply(Command::ReportQuickMatch { conn, report })
}

/// The observed order: teams, ready, then play.
fn kick_off(w: &mut World, a: ConnId, b: ConnId) {
    report(w, a, QuickMatchReport::TeamSelected { team: 0 });
    report(w, b, QuickMatchReport::TeamSelected { team: 1 });
    report(w, a, QuickMatchReport::Ready { state: 1 });
    report(w, b, QuickMatchReport::Ready { state: 1 });
}

fn table_for(
    outcome: &Outcome,
    conn: ConnId,
) -> (Vec<ProfileId>, Vec<pes_world::standings::ResultLine>) {
    outcome
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                conn: c,
                message:
                    Message::QuickMatchEnded {
                        participants,
                        lines,
                    },
            } if *c == conn => Some((participants.clone(), lines.clone())),
            _ => None,
        })
        .expect("a points table")
}

fn completed(outcome: &Outcome) -> Option<(ProfileId, ProfileId, (u8, u8))> {
    outcome.events.iter().find_map(|e| match e {
        Event::MatchCompleted {
            home, away, score, ..
        } => Some((*home, *away, *score)),
        _ => None,
    })
}

#[test]
fn every_report_is_acknowledged_even_without_a_pairing() {
    let mut w = world();
    let a = seated(&mut w, 3);
    let out = report(&mut w, a, QuickMatchReport::Goal { side: Side::Home });
    assert!(out.effects.iter().any(|e| matches!(
        e,
        Effect::Send {
            message: Message::QuickMatchReported(QuickMatchReport::Goal { .. }),
            ..
        }
    )));
    let out = w.apply(Command::EndQuickMatch { conn: a });
    let (participants, lines) = table_for(&out, a);
    assert!(participants.is_empty() && lines.is_empty());
}

#[test]
fn the_observed_match_is_recorded_with_a_rating_change_for_both() {
    let mut w = world();
    let (a, b) = paired(&mut w);

    let started = report(&mut w, a, QuickMatchReport::TeamSelected { team: 0 });
    assert!(started
        .events
        .iter()
        .any(|e| matches!(e, Event::MatchStarted { home, away, .. }
        if *home == ProfileId(3) && *away == ProfileId(4))));
    report(&mut w, b, QuickMatchReport::TeamSelected { team: 1 });
    report(&mut w, a, QuickMatchReport::Ready { state: 1 });
    let kickoff = report(&mut w, b, QuickMatchReport::Ready { state: 1 });
    assert!(completed(&kickoff).is_none());

    // The home client's one goal; the away client reports none.
    report(&mut w, a, QuickMatchReport::Goal { side: Side::Home });

    // The first back at the menu closes the match out and is answered with
    // the table.
    let first = w.apply(Command::EndQuickMatch { conn: a });
    assert_eq!(
        completed(&first),
        Some((ProfileId(3), ProfileId(4), (1, 0)))
    );
    let (participants, lines) = table_for(&first, a);
    assert_eq!(participants, vec![ProfileId(3), ProfileId(4)]);
    let home = lines
        .iter()
        .find(|l| l.profile == ProfileId(3))
        .expect("home line");
    let away = lines
        .iter()
        .find(|l| l.profile == ProfileId(4))
        .expect("away line");
    assert_eq!((home.side, away.side), (Side::Home, Side::Away));
    assert_eq!(home.team, Some(0));
    assert_eq!(away.team, Some(1));
    assert_eq!(home.progress.points, 3);
    assert_eq!(away.progress.points, 0);
    assert!(
        home.progress.rating_after > home.progress.rating_before,
        "the winner's rating rises"
    );
    assert!(
        away.progress.rating_after < away.progress.rating_before,
        "the loser's rating falls"
    );

    // The second is answered with the same table and records nothing again.
    let second = w.apply(Command::EndQuickMatch { conn: b });
    assert!(completed(&second).is_none());
    assert_eq!(table_for(&second, b), (participants, lines));

    // Both asked, so the search room is gone and both may search again.
    assert!(second
        .events
        .iter()
        .any(|e| matches!(e, Event::RoomClosed { .. })));
}

#[test]
fn a_state_report_ends_the_match_when_a_client_sends_one() {
    let mut w = world();
    let (a, b) = paired(&mut w);
    report(&mut w, a, QuickMatchReport::TeamSelected { team: 0 });
    report(&mut w, b, QuickMatchReport::TeamSelected { team: 1 });
    report(
        &mut w,
        a,
        QuickMatchReport::State {
            playing: true,
            state: 1,
        },
    );
    report(&mut w, b, QuickMatchReport::Goal { side: Side::Away });
    let out = report(
        &mut w,
        a,
        QuickMatchReport::State {
            playing: false,
            state: 10,
        },
    );
    assert_eq!(completed(&out), Some((ProfileId(3), ProfileId(4), (0, 1))));
}

#[test]
fn a_goal_before_kickoff_counts_for_nothing() {
    let mut w = world();
    let (a, b) = paired(&mut w);
    report(&mut w, a, QuickMatchReport::TeamSelected { team: 0 });
    report(&mut w, a, QuickMatchReport::Goal { side: Side::Home });
    report(&mut w, b, QuickMatchReport::TeamSelected { team: 1 });
    report(&mut w, a, QuickMatchReport::Ready { state: 1 });
    report(&mut w, b, QuickMatchReport::Ready { state: 1 });
    let out = w.apply(Command::EndQuickMatch { conn: a });
    assert_eq!(completed(&out), Some((ProfileId(3), ProfileId(4), (0, 0))));
}

#[test]
fn a_ready_withdrawn_does_not_kick_off() {
    let mut w = world();
    let (a, b) = paired(&mut w);
    report(&mut w, a, QuickMatchReport::TeamSelected { team: 0 });
    report(&mut w, b, QuickMatchReport::TeamSelected { team: 1 });
    report(&mut w, a, QuickMatchReport::Ready { state: 1 });
    report(&mut w, a, QuickMatchReport::Ready { state: 0 });
    report(&mut w, b, QuickMatchReport::Ready { state: 1 });
    let out = w.apply(Command::EndQuickMatch { conn: a });
    assert!(completed(&out).is_none(), "one player ready is not a match");
}

#[test]
fn coming_back_from_team_selection_records_nothing() {
    let mut w = world();
    let (a, _b) = paired(&mut w);
    report(&mut w, a, QuickMatchReport::TeamSelected { team: 0 });
    let out = w.apply(Command::EndQuickMatch { conn: a });
    assert!(completed(&out).is_none());
    let (participants, lines) = table_for(&out, a);
    assert!(lines.is_empty());
    assert!(
        participants.is_empty(),
        "the abandoned setup left no sides behind"
    );
}

#[test]
fn a_link_lost_before_kickoff_drops_the_setup() {
    let mut w = world();
    let (a, b) = paired(&mut w);
    report(&mut w, a, QuickMatchReport::TeamSelected { team: 0 });
    report(&mut w, a, QuickMatchReport::LinkLost);
    // The pairing can start a fresh setup: teams chosen again and a ready
    // from each play through.
    kick_off(&mut w, a, b);
    let out = w.apply(Command::EndQuickMatch { conn: a });
    assert_eq!(completed(&out), Some((ProfileId(3), ProfileId(4), (0, 0))));
}

#[test]
fn a_match_both_clients_lost_each_other_in_is_not_recorded() {
    let mut w = world();
    let (a, b) = paired(&mut w);
    kick_off(&mut w, a, b);
    report(&mut w, a, QuickMatchReport::Goal { side: Side::Home });
    report(&mut w, a, QuickMatchReport::LinkLost);
    report(&mut w, b, QuickMatchReport::LinkLost);
    let out = w.apply(Command::EndQuickMatch { conn: a });
    assert!(completed(&out).is_none());
    assert!(table_for(&out, a).1.is_empty());
}

#[test]
fn one_link_lost_report_alone_does_not_stop_the_match_being_scored() {
    let mut w = world();
    let (a, b) = paired(&mut w);
    kick_off(&mut w, a, b);
    report(&mut w, a, QuickMatchReport::Goal { side: Side::Home });
    report(&mut w, b, QuickMatchReport::LinkLost);
    let out = w.apply(Command::EndQuickMatch { conn: a });
    assert_eq!(completed(&out), Some((ProfileId(3), ProfileId(4), (1, 0))));
}

#[test]
fn a_player_who_drops_mid_match_loses_it_and_the_survivor_is_shown_the_result() {
    let mut w = world();
    let (a, b) = paired(&mut w);
    kick_off(&mut w, a, b);
    // The away player is ahead when its connection closes.
    report(&mut w, a, QuickMatchReport::Goal { side: Side::Away });
    let dropped = w.apply(Command::Disconnected { conn: b });
    assert!(dropped
        .events
        .iter()
        .any(|e| matches!(e, Event::MatchAbandoned { by, .. } if *by == ProfileId(4))));
    assert!(
        completed(&dropped).is_some(),
        "the default policy scores the match"
    );
    let early: Vec<_> = dropped
        .events
        .iter()
        .filter(|e| matches!(e, Event::MatchEndedEarly { .. }))
        .collect();
    assert_eq!(early.len(), 1, "{early:?}");
    assert!(matches!(
        early[0],
        Event::MatchEndedEarly { kicked_off: true, home, .. } if home == "player3"
    ));

    let survivor = w.apply(Command::EndQuickMatch { conn: a });
    let (_, lines) = table_for(&survivor, a);
    assert_eq!(lines.len(), 2);
}

#[test]
fn a_drop_before_kickoff_is_not_a_walkout() {
    let mut w = world();
    let (a, b) = paired(&mut w);
    report(&mut w, a, QuickMatchReport::TeamSelected { team: 0 });
    let dropped = w.apply(Command::Disconnected { conn: b });
    assert!(!dropped
        .events
        .iter()
        .any(|e| matches!(e, Event::MatchAbandoned { .. })));
    assert!(completed(&dropped).is_none());
    let early: Vec<_> = dropped
        .events
        .iter()
        .filter(|e| matches!(e, Event::MatchEndedEarly { .. }))
        .collect();
    assert_eq!(early.len(), 1, "{early:?}");
    assert!(matches!(
        early[0],
        Event::MatchEndedEarly { kicked_off: false, home, away, .. }
            if home == "player3" && away == "player4"
    ));
}

#[test]
fn the_discard_policy_records_nothing_for_a_dropped_match() {
    let mut w = world();
    w.set_disconnect_policy(DisconnectPolicy::Discard);
    let (a, b) = paired(&mut w);
    kick_off(&mut w, a, b);
    let dropped = w.apply(Command::Disconnected { conn: b });
    assert!(completed(&dropped).is_none());
    assert!(dropped
        .events
        .iter()
        .any(|e| matches!(e, Event::MatchAbandoned { by, .. } if *by == ProfileId(4))));
}

#[test]
fn a_shootout_after_a_goalless_match_is_kept_in_the_penalties_and_decides_the_winner() {
    let mut w = world();
    let (a, b) = paired(&mut w);
    report(&mut w, a, QuickMatchReport::TeamSelected { team: 0 });
    report(&mut w, b, QuickMatchReport::TeamSelected { team: 1 });
    report(&mut w, a, QuickMatchReport::Ready { state: 1 });
    report(&mut w, b, QuickMatchReport::Ready { state: 1 });
    // The observed order: away, home, away.
    report(
        &mut w,
        a,
        QuickMatchReport::ShootoutGoal { side: Side::Away },
    );
    report(
        &mut w,
        a,
        QuickMatchReport::ShootoutGoal { side: Side::Home },
    );
    report(
        &mut w,
        a,
        QuickMatchReport::ShootoutGoal { side: Side::Away },
    );
    let out = w.apply(Command::EndQuickMatch { conn: a });
    let record = out
        .events
        .iter()
        .find_map(|e| match e {
            Event::MatchCompleted { record, .. } => record.clone(),
            _ => None,
        })
        .expect("a stored match");
    assert_eq!(record.home.goals, [0, 0, 0, 0, 1]);
    assert_eq!(record.away.goals, [0, 0, 0, 0, 2]);
    assert_eq!(record.winner, Some(Side::Away));
    assert!(record.penalties());
    assert_eq!(record.extra.as_ref().map(|e| e.regular_time), Some((0, 0)));
}
