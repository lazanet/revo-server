//! Who may report a key-value-era match, and how many results one match gets.
//!
//! Every report ends up in two players' records, so a report nobody in the
//! match could have made is refused. The legitimate flow here is the observed
//! PES 2013 one: each player enters (`CMD_ENTRY_GAME entry=TRUE`), then the
//! host names the sides, the periods and goals follow, and `END` closes it.

use pes_world::command::{Effect, Event, MatchEndReason, MatchReport, Message};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Participation, Period, Profile, RelayPolicy, Side};
use pes_world::{Command, LobbyConfig, Outcome, World};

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

/// Host 1 and guest 2 in room 1, with 3 watching from the same room.
fn room() -> (World, ConnId, ConnId, ConnId) {
    let mut w = world();
    let (a, b, c) = (seated(&mut w, 1), seated(&mut w, 2), seated(&mut w, 3));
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
    w.apply(Command::JoinRoom {
        conn: c,
        room: RoomId(1),
        password: None,
    });
    (w, a, b, c)
}

fn enter(w: &mut World, conn: ConnId) {
    w.apply(Command::SetParticipation {
        conn,
        participation: Participation::Playing,
    });
}

fn report(w: &mut World, conn: ConnId, report: MatchReport) -> Outcome {
    w.apply(Command::ReportMatch {
        conn,
        report,
        at: 1_790_000_000,
    })
}

fn sides(home: i32, away: i32) -> MatchReport {
    MatchReport::Sides {
        home: Some(ProfileId(home)),
        away: Some(ProfileId(away)),
        extras: Vec::new(),
    }
}

const END: MatchReport = MatchReport::Ended {
    reason: MatchEndReason::Normal,
};

fn result(out: &Outcome) -> Option<(Option<Side>, u32, u32)> {
    out.effects.iter().find_map(|e| match e {
        Effect::Broadcast {
            message: Message::MatchResult { winner, score, .. },
            ..
        } => Some((*winner, score.home, score.away)),
        _ => None,
    })
}

fn recorded(out: &Outcome) -> bool {
    out.events
        .iter()
        .any(|e| matches!(e, Event::MatchCompleted { .. }))
}

/// Both players enter, the host names the sides, and the match is played.
fn kick_off(w: &mut World, a: ConnId, b: ConnId) {
    enter(w, a);
    enter(w, b);
    report(w, a, sides(1, 2));
    report(w, a, MatchReport::Period(Period::FirstHalf));
}

#[test]
fn the_observed_flow_is_recorded() {
    let (mut w, a, b, _) = room();
    kick_off(&mut w, a, b);
    report(&mut w, a, MatchReport::Goal { side: Side::Home });
    let out = report(&mut w, a, END);
    assert_eq!(result(&out), Some((Some(Side::Home), 1, 0)));
    assert!(recorded(&out));
}

/// A PES 2017 room match is unranked and moves no rating, but its result
/// carries a line per player saying so, so the result screen shows each
/// player's own rating on both sides of the change and not a made-up starting
/// rating. PES 2013 keeps no lines for it (`pes2013_match.rs`).
#[test]
fn an_unranked_2017_match_gives_each_player_a_no_change_line() {
    let title = pes_proto::Title::Pes2017;
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title,
    }]);
    let mut conns = Vec::new();
    for n in [1u32, 2] {
        let conn = ConnId(n as u64);
        w.apply(Command::Connected { conn, title });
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
        conns.push(conn);
    }
    let (a, b) = (conns[0], conns[1]);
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
    kick_off(&mut w, a, b);
    report(&mut w, a, MatchReport::Goal { side: Side::Home });
    let out = report(&mut w, a, END);
    let lines = out
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Broadcast {
                message: Message::MatchResult { lines, .. },
                ..
            } => Some(lines.clone()),
            _ => None,
        })
        .expect("a result is sent");
    assert_eq!(lines.len(), 2, "{lines:?}");
    for l in &lines {
        assert_eq!(l.progress.rating_before, l.progress.rating_after);
        assert_eq!(l.progress.points, 0);
    }
}

/// The guest's own reports count too: a give-up, or the abnormal end the
/// guest sent in the captured match.
#[test]
fn the_guest_is_a_participant() {
    let (mut w, a, b, _) = room();
    kick_off(&mut w, a, b);
    let out = report(&mut w, b, MatchReport::GaveUp);
    assert_eq!(result(&out).map(|r| r.0), Some(Some(Side::Home)));
}

#[test]
fn sides_naming_someone_outside_the_room_are_refused() {
    let (mut w, a, b, _) = room();
    let outsider = seated(&mut w, 9);
    enter(&mut w, a);
    enter(&mut w, b);
    let out = report(&mut w, a, sides(1, 9));
    assert!(
        matches!(
            out.effects.as_slice(),
            [Effect::Send {
                message: Message::Rejected { .. },
                ..
            }]
        ),
        "{out:?}"
    );
    // The match has no sides, so the end records nothing against the outsider.
    let out = report(&mut w, a, END);
    assert!(!recorded(&out));
    let _ = outsider;
}

#[test]
fn one_player_on_both_sides_is_refused() {
    let (mut w, a, b, _) = room();
    enter(&mut w, a);
    enter(&mut w, b);
    report(&mut w, a, sides(1, 1));
    assert!(!recorded(&report(&mut w, a, END)));
}

/// Someone in the room who is neither a side nor entered cannot score, end
/// or name the sides of a match.
#[test]
fn a_spectator_s_reports_are_refused() {
    let (mut w, a, b, c) = room();
    report(&mut w, c, sides(1, 2));
    kick_off(&mut w, a, b);
    report(&mut w, c, MatchReport::Goal { side: Side::Away });
    assert!(result(&report(
        &mut w,
        c,
        MatchReport::Ended {
            reason: MatchEndReason::Forfeited
        }
    ))
    .is_none());
    let out = report(&mut w, a, END);
    assert_eq!(
        result(&out),
        Some((None, 0, 0)),
        "the spectator's goal did not count"
    );
}

#[test]
fn one_match_gets_one_result() {
    let (mut w, a, b, _) = room();
    kick_off(&mut w, a, b);
    assert!(recorded(&report(&mut w, a, END)));
    // A second end, a period to reopen it, and new sides without anybody
    // entering again: none of them makes another result.
    assert!(result(&report(
        &mut w,
        b,
        MatchReport::Ended {
            reason: MatchEndReason::Forfeited
        }
    ))
    .is_none());
    report(&mut w, a, MatchReport::Period(Period::SecondHalf));
    assert!(result(&report(&mut w, a, END)).is_none());
    report(&mut w, a, sides(1, 2));
    assert!(result(&report(
        &mut w,
        a,
        MatchReport::Ended {
            reason: MatchEndReason::Forfeited
        }
    ))
    .is_none());
}

/// A rematch starts the way every observed attempt does, with both players
/// entering again.
#[test]
fn a_rematch_after_both_enter_again_is_recorded() {
    let (mut w, a, b, _) = room();
    kick_off(&mut w, a, b);
    assert!(recorded(&report(&mut w, a, END)));
    // Only the host entering again is not enough to name the guest.
    enter(&mut w, a);
    report(&mut w, a, sides(1, 2));
    assert!(result(&report(&mut w, a, END)).is_none());
    kick_off(&mut w, a, b);
    report(&mut w, a, MatchReport::Goal { side: Side::Away });
    let out = report(&mut w, a, END);
    assert_eq!(result(&out), Some((Some(Side::Away), 0, 1)));
    assert!(recorded(&out));
}

/// New sides in the middle of a match would wipe its score.
#[test]
fn sides_cannot_be_renamed_once_the_match_kicked_off() {
    let (mut w, a, b, _) = room();
    kick_off(&mut w, a, b);
    report(&mut w, a, MatchReport::Goal { side: Side::Away });
    report(&mut w, a, sides(1, 2));
    assert_eq!(
        result(&report(&mut w, a, END)),
        Some((Some(Side::Away), 0, 1))
    );
}

/// Leaving the result screens ends a player's part in the match: after one,
/// a player entering again is the only one entered, so the entry gate waits
/// for the other.
#[test]
fn leaving_the_result_screens_ends_taking_part() {
    let (mut w, a, b, _) = room();
    kick_off(&mut w, a, b);
    report(&mut w, a, END);
    report(&mut w, a, MatchReport::LeftGame);
    report(&mut w, b, MatchReport::LeftGame);
    let out = w.apply(Command::SetParticipation {
        conn: a,
        participation: Participation::Playing,
    });
    let entered = out.effects.iter().find_map(|e| match e {
        Effect::Send {
            message: Message::PeerAddresses { peers, .. },
            ..
        } => Some(
            peers
                .iter()
                .filter(|p| p.participant_slot.is_some())
                .count(),
        ),
        _ => None,
    });
    assert_eq!(entered, Some(1));
}

/// A player who drops mid-match loses it to the one left, whether or not the
/// survivor's client reports it.
#[test]
fn a_player_who_drops_mid_match_loses_it() {
    let (mut w, a, b, _) = room();
    kick_off(&mut w, a, b);
    report(&mut w, a, MatchReport::Goal { side: Side::Home });
    let out = w.apply(Command::Disconnected { conn: a });
    assert_eq!(
        result(&out).map(|(winner, ..)| winner),
        Some(Some(Side::Away))
    );
    assert!(recorded(&out));
    assert!(out.events.iter().any(|e| matches!(
        e,
        Event::MatchAbandoned {
            by: ProfileId(1),
            ..
        }
    )));
    // The survivor's own forfeit report, arriving after, changes nothing.
    assert!(result(&report(
        &mut w,
        b,
        MatchReport::Ended {
            reason: MatchEndReason::Forfeited
        }
    ))
    .is_none());
}

/// Leaving the room mid-match, with the connection still up, posts the result
/// as a drop does.
#[test]
fn a_player_leaving_the_room_mid_match_loses_it() {
    let (mut w, a, b, _) = room();
    kick_off(&mut w, a, b);
    let out = w.apply(Command::LeaveRoom { conn: b });
    assert_eq!(
        result(&out).map(|(winner, ..)| winner),
        Some(Some(Side::Home))
    );
    assert!(recorded(&out));
    assert!(out.events.iter().any(|e| matches!(
        e,
        Event::MatchAbandoned {
            by: ProfileId(2),
            ..
        }
    )));
}

/// A match that ended abnormally before kickoff (a failed load or sync) was
/// never played: both players are told, and nothing is recorded.
#[test]
fn an_abnormal_end_before_kickoff_records_nothing() {
    let (mut w, a, b, _) = room();
    enter(&mut w, a);
    enter(&mut w, b);
    report(&mut w, a, sides(1, 2));
    let out = report(
        &mut w,
        b,
        MatchReport::Ended {
            reason: MatchEndReason::Abnormal,
        },
    );
    assert!(result(&out).is_some());
    assert!(!recorded(&out));
    // Counted as ended before kickoff, apart from a match cut off in play.
    assert!(out.events.iter().any(|e| matches!(
        e,
        Event::MatchEndedEarly {
            kicked_off: false,
            ..
        }
    )));
}

/// A client that missed its result asks again and is sent the same one.
#[test]
fn a_result_asked_for_again_is_sent_again() {
    let (mut w, a, b, _) = room();
    kick_off(&mut w, a, b);
    let first = report(&mut w, a, END);
    let again = w.apply(Command::ResendMatchResult { conn: b });
    assert_eq!(
        result(&first),
        again.effects.iter().find_map(|e| match e {
            Effect::Send {
                conn,
                message: Message::MatchResult { winner, score, .. },
            } if *conn == b => Some((*winner, score.home, score.away)),
            _ => None,
        })
    );
}

/// The room's record as the last `RoomUpdated` in an outcome showed it.
fn room_shown(out: &Outcome) -> Option<pes_world::model::MatchState> {
    out.effects.iter().rev().find_map(|e| match e {
        Effect::Broadcast {
            message: Message::RoomUpdated(d),
            ..
        } => Some(d.match_state.clone()),
        _ => None,
    })
}

/// A match its owner started from the room (PES 2017's Team Play,
/// `CMD_SET_GAMEMEMBER`): after the result the room waits for its players to
/// come back from their post-match screens, and waits again only when the
/// last one has: left the game (`CMD_LEAVE_GAME`), then asked who has entered
/// (`CMD_GET_ENTRY_GAME`), whose answer comes before the room is shown
/// waiting. A room told it waits at the result had the PES 2017 owner start
/// the next countdown while both players were still on those screens.
#[test]
fn a_room_match_waits_again_when_its_players_are_back() {
    use pes_world::model::MatchPhase;
    let (mut w, a, b, _) = room();
    enter(&mut w, a);
    enter(&mut w, b);
    let out = w.apply(Command::BeginRoomMatch { conn: a });
    assert_eq!(
        room_shown(&out).map(|m| m.phase),
        Some(MatchPhase::TeamSelect)
    );
    report(&mut w, a, sides(1, 2));
    report(&mut w, a, MatchReport::Period(Period::FirstHalf));
    let out = report(&mut w, a, END);
    assert!(result(&out).is_some());
    let shown = room_shown(&out).expect("the room is shown at the result");
    assert_eq!(shown.phase, MatchPhase::TeamSelect, "not waiting yet");
    assert_eq!(
        shown.returning,
        vec![ProfileId(1), ProfileId(2)],
        "the spectator is not waited for"
    );

    w.set_now(1_000);
    let out = w.apply(Command::RequestPeerAddresses { conn: b });
    assert!(
        room_shown(&out).is_none(),
        "still in the game: the post-game flow asks before it leaves"
    );
    report(&mut w, b, MatchReport::LeftGame);
    let out = w.apply(Command::RequestPeerAddresses { conn: b });
    assert!(
        room_shown(&out).is_none(),
        "the owner is still on its screens"
    );
    let out = report(&mut w, a, MatchReport::LeftGame);
    assert!(room_shown(&out).is_none(), "left the game, not yet asked");
    let out = w.apply(Command::RequestPeerAddresses { conn: a });
    assert!(
        room_shown(&out).is_none(),
        "the last return waits for its answer to be handled"
    );
    w.set_now(1_001);
    assert!(
        room_shown(&w.apply(Command::Tick)).is_none(),
        "not within the settle time"
    );
    w.set_now(1_002);
    let shown = room_shown(&w.apply(Command::Tick)).expect("the room waits again on a tick");
    assert_eq!((shown.phase, shown.returning.len()), (MatchPhase::Idle, 0));
    assert!(room_shown(&w.apply(Command::Tick)).is_none(), "once");

    // And the room's next match starts as the first did.
    enter(&mut w, a);
    enter(&mut w, b);
    let out = w.apply(Command::BeginRoomMatch { conn: a });
    assert_eq!(
        room_shown(&out).map(|m| m.phase),
        Some(MatchPhase::TeamSelect)
    );
}

/// What each member of the room is told about who has entered: the slot of
/// every peer record in the answer to a peer-address request.
fn entered_slots(w: &mut World, asker: ConnId) -> Vec<(ProfileId, Option<u8>)> {
    w.apply(Command::RequestPeerAddresses { conn: asker })
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::PeerAddresses { peers, .. },
                ..
            } => Some(
                peers
                    .iter()
                    .map(|p| (p.profile, p.participant_slot))
                    .collect(),
            ),
            _ => None,
        })
        .expect("a peer record list")
}

/// Entering is each player's own act. A guest joining, and one leaving, neither
/// enter the host nor change the host's slot, and a guest is never entered by
/// the host entering.
#[test]
fn a_guest_joining_never_enters_the_host() {
    let mut w = world();
    let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    let join = w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });
    // Nothing the join sends names a participant.
    for e in &join.effects {
        match e {
            Effect::Send {
                message: Message::PeerAddresses { peers, .. },
                ..
            }
            | Effect::Broadcast {
                message: Message::PeerAddresses { peers, .. },
                ..
            } => assert!(peers.iter().all(|p| p.participant_slot.is_none()), "{e:?}"),
            Effect::Send {
                message: Message::ParticipationChanged { occupants },
                ..
            }
            | Effect::Broadcast {
                message: Message::ParticipationChanged { occupants },
                ..
            } => assert!(occupants.iter().all(|o| o.participant_slot.is_none())),
            _ => {}
        }
    }
    assert_eq!(
        entered_slots(&mut w, a),
        vec![(ProfileId(1), None), (ProfileId(2), None)]
    );
    // The host enters on its own; the guest stays out.
    enter(&mut w, a);
    assert_eq!(
        entered_slots(&mut w, b),
        vec![(ProfileId(1), Some(0)), (ProfileId(2), None)]
    );
    // A second guest joining and leaving leaves the host's entry as it was.
    let c = seated(&mut w, 3);
    w.apply(Command::JoinRoom {
        conn: c,
        room: RoomId(1),
        password: None,
    });
    w.apply(Command::LeaveRoom { conn: c });
    assert_eq!(
        entered_slots(&mut w, b),
        vec![(ProfileId(1), Some(0)), (ProfileId(2), None)]
    );
}

/// PES 2014 asks for the entry and room lists before `CMD_LEAVE_GAME` and
/// nothing after it (OBSERVED, three clients), so leaving the game is the
/// return: the room waits again on a tick once everyone has left.
#[test]
fn a_pes2014_room_match_waits_again_once_its_players_have_left_the_game() {
    use pes_world::model::MatchPhase;
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes2014,
    }]);
    let mut conns = Vec::new();
    for n in 1..=3u32 {
        let conn = ConnId(n as u64);
        w.apply(Command::Connected {
            conn,
            title: pes_proto::Title::Pes2014,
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
        conns.push(conn);
    }
    let (a, b, c) = (conns[0], conns[1], conns[2]);
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    for conn in [b, c] {
        w.apply(Command::JoinRoom {
            conn,
            room: RoomId(1),
            password: None,
        });
    }
    for conn in [a, b, c] {
        enter(&mut w, conn);
    }
    w.apply(Command::BeginRoomMatch { conn: a });
    report(&mut w, a, sides(1, 3));
    report(&mut w, a, MatchReport::Period(Period::FirstHalf));
    let out = report(&mut w, a, END);
    assert!(result(&out).is_some());
    for (t, conn) in [(1_000, b), (1_001, a), (1_002, c)] {
        w.set_now(t);
        w.apply(Command::RequestPeerAddresses { conn });
        report(&mut w, conn, MatchReport::LeftGame);
    }
    w.set_now(1_010);
    let shown = room_shown(&w.apply(Command::Tick)).expect("the room waits again on a tick");
    assert_eq!((shown.phase, shown.returning.len()), (MatchPhase::Idle, 0));
}

/// A room match can be played, finished and played again in the same room,
/// each with its own sides, score, result and record, and a guest who joined
/// for the second is not carrying the first's state.
#[test]
fn a_room_plays_two_matches_with_a_new_guest_for_the_second() {
    use pes_world::model::MatchPhase;
    let (mut w, a, b, c) = room();
    enter(&mut w, a);
    enter(&mut w, b);
    w.apply(Command::BeginRoomMatch { conn: a });
    report(&mut w, a, sides(1, 2));
    report(&mut w, a, MatchReport::Period(Period::FirstHalf));
    report(&mut w, a, MatchReport::Goal { side: Side::Home });
    let first = report(&mut w, a, END);
    assert_eq!(result(&first), Some((Some(Side::Home), 1, 0)));
    assert!(recorded(&first));
    for conn in [a, b] {
        report(&mut w, conn, MatchReport::LeftGame);
        w.apply(Command::RequestPeerAddresses { conn });
    }
    // The first guest leaves and the watcher takes the seat.
    w.apply(Command::LeaveRoom { conn: b });
    w.set_now(2_000);
    w.apply(Command::Tick);
    w.set_now(2_003);
    let shown = room_shown(&w.apply(Command::Tick));
    if let Some(shown) = shown {
        assert_eq!((shown.phase, shown.returning.len()), (MatchPhase::Idle, 0));
    }
    // Neither the host nor the new guest is counted as entered yet.
    assert_eq!(
        entered_slots(&mut w, a),
        vec![(ProfileId(1), None), (ProfileId(3), None)]
    );
    enter(&mut w, a);
    enter(&mut w, c);
    let out = w.apply(Command::BeginRoomMatch { conn: a });
    assert_eq!(
        room_shown(&out).map(|m| m.phase),
        Some(MatchPhase::TeamSelect)
    );
    report(&mut w, a, sides(1, 3));
    report(&mut w, a, MatchReport::Period(Period::FirstHalf));
    report(&mut w, c, MatchReport::Goal { side: Side::Away });
    report(&mut w, a, MatchReport::Goal { side: Side::Away });
    let second = report(&mut w, a, END);
    assert_eq!(
        result(&second),
        Some((Some(Side::Away), 0, 2)),
        "the first match's goal is not in the second"
    );
    assert!(recorded(&second));
}

/// The last player still on its post-match screens leaving the room ends the
/// wait as its return would.
#[test]
fn leaving_the_room_ends_the_wait_for_a_return() {
    use pes_world::model::MatchPhase;
    let (mut w, a, b, _) = room();
    enter(&mut w, a);
    enter(&mut w, b);
    w.apply(Command::BeginRoomMatch { conn: a });
    report(&mut w, a, sides(1, 2));
    report(&mut w, a, MatchReport::Period(Period::FirstHalf));
    report(&mut w, a, END);
    report(&mut w, a, MatchReport::LeftGame);
    let out = w.apply(Command::LeaveRoom { conn: b });
    let shown = room_shown(&out).expect("the room is shown after a leaver");
    assert_eq!((shown.phase, shown.returning.len()), (MatchPhase::Idle, 0));
}

/// Once a match has started its room is not offered in the lobby's room list
/// and takes no new joiner; before it started it did both.
#[test]
fn a_room_with_a_match_under_way_is_not_offered_to_join() {
    let (mut w, a, b, _c) = room();
    let d = seated(&mut w, 4);
    let listed = |w: &mut World, conn: ConnId| -> usize {
        w.apply(Command::ListRooms { conn })
            .effects
            .iter()
            .find_map(|e| match e {
                Effect::Send {
                    message: Message::RoomList(rooms),
                    ..
                } => Some(rooms.len()),
                _ => None,
            })
            .expect("a room list")
    };
    assert_eq!(listed(&mut w, d), 1, "offered while waiting");
    enter(&mut w, a);
    enter(&mut w, b);
    report(&mut w, a, sides(1, 2));
    report(&mut w, a, MatchReport::Period(Period::FirstHalf));
    assert_eq!(listed(&mut w, d), 0, "not offered once the match starts");
    let out = w.apply(Command::JoinRoom {
        conn: d,
        room: RoomId(1),
        password: None,
    });
    assert!(
        !out.effects.iter().any(|e| matches!(
            e,
            Effect::Send {
                message: Message::RoomJoined { .. },
                ..
            }
        )),
        "joined a room mid-match: {out:?}"
    );
}

const FORFEIT: MatchReport = MatchReport::Ended {
    reason: MatchEndReason::Forfeited,
};

fn reason_of(out: &Outcome) -> Option<MatchEndReason> {
    out.effects.iter().find_map(|e| match e {
        Effect::Broadcast {
            message: Message::MatchResult { reason, .. },
            ..
        } => Some(*reason),
        _ => None,
    })
}

fn completed_record(out: &Outcome) -> Option<pes_world::records::MatchRecord> {
    out.events.iter().find_map(|e| match e {
        Event::MatchCompleted { record, .. } => record.as_deref().cloned(),
        _ => None,
    })
}

/// A forfeit report says its sender lost the peer, not which machine failed.
/// It is judged by whose server connection goes: here the reporter's own
/// drops, so the other player, who reported nothing, wins.
#[test]
fn a_forfeit_goes_against_the_connection_that_dropped_not_the_first_reporter() {
    let (mut w, a, b, _) = room();
    kick_off(&mut w, a, b);
    assert!(
        result(&report(&mut w, a, FORFEIT)).is_none(),
        "a lone forfeit report is not believed on its own"
    );
    let out = w.apply(Command::Disconnected { conn: a });
    assert_eq!(
        result(&out).map(|(winner, ..)| winner),
        Some(Some(Side::Away))
    );
    let record = completed_record(&out).expect("recorded");
    assert_eq!(record.abandoned_by, Some(ProfileId(1)));
}

/// The usual case: the reporter lost a peer whose connection then closes.
#[test]
fn a_forfeit_report_wins_when_the_other_side_then_drops() {
    let (mut w, a, b, _) = room();
    kick_off(&mut w, a, b);
    report(&mut w, a, FORFEIT);
    let out = w.apply(Command::Disconnected { conn: b });
    assert_eq!(
        result(&out).map(|(winner, ..)| winner),
        Some(Some(Side::Home))
    );
    assert_eq!(
        completed_record(&out).and_then(|r| r.abandoned_by),
        Some(ProfileId(2))
    );
}

/// Each lost the other and both are still connected: nobody can be blamed.
#[test]
fn forfeit_reports_from_both_sides_are_a_no_contest() {
    let (mut w, a, b, _) = room();
    kick_off(&mut w, a, b);
    report(&mut w, a, MatchReport::Goal { side: Side::Home });
    assert!(result(&report(&mut w, a, FORFEIT)).is_none());
    let out = report(&mut w, b, FORFEIT);
    assert_eq!(result(&out), Some((None, 1, 0)));
    assert_eq!(reason_of(&out), Some(MatchEndReason::Abnormal));
    let record = completed_record(&out).expect("kept");
    assert!(record.is_no_contest());
    assert_eq!(record.abandoned_by, None);
}

/// One report and then nothing: both connections stayed up, so the match
/// ended badly with nobody to blame once the grace has passed.
#[test]
fn a_forfeit_report_nobody_confirms_becomes_a_no_contest_after_the_grace() {
    let (mut w, a, b, _) = room();
    w.set_now(1_790_000_000);
    kick_off(&mut w, a, b);
    report(&mut w, a, FORFEIT);
    w.set_now(1_790_000_005);
    assert!(result(&w.apply(Command::Tick)).is_none(), "still waiting");
    w.set_now(1_790_000_011);
    let out = w.apply(Command::Tick);
    assert_eq!(reason_of(&out), Some(MatchEndReason::Abnormal));
    assert!(completed_record(&out).is_some_and(|r| r.is_no_contest()));
    // Nothing is left to settle.
    w.set_now(1_790_000_030);
    assert!(result(&w.apply(Command::Tick)).is_none());
}

/// The same judgement in a Ranking Match pairing.
#[test]
fn a_ranking_match_forfeit_is_judged_by_the_dropped_connection() {
    use pes_world::model::QuickMatchCriteria;
    let mut w = world();
    let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
    for c in [a, b] {
        w.apply(Command::QuickMatch {
            conn: c,
            criteria: QuickMatchCriteria::default(),
        });
    }
    for c in [a, b] {
        w.apply(Command::AcceptQuickMatch { conn: c });
    }
    kick_off(&mut w, a, b);
    report(&mut w, b, FORFEIT);
    let out = w.apply(Command::Disconnected { conn: b });
    assert_eq!(
        result(&out).map(|(winner, ..)| winner),
        Some(Some(Side::Home)),
        "the reporter dropped, so the other player wins"
    );
    assert_eq!(
        completed_record(&out).and_then(|r| r.abandoned_by),
        Some(ProfileId(2))
    );
}
