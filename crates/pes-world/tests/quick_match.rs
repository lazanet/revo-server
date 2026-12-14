//! Quick match and player search.
//!
//! Worth more scrutiny than the other domain tests, because this is the first
//! feature in the project with no known behaviour to copy, so there is no
//! behaviour to copy and these tests are asserting a
//! design rather than a finding. See `docs/coverage.md` phase E.
//!
//! The invariants that matter are the ones a stub cannot have: a reservation is
//! released on every path out, a room held by a search is not swept away as
//! empty, and a pairing asks every waiting player rather than only the first.

use pes_world::command::{Effect, Message, Operation, PlayerQuery, Reject};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::RelayPolicy;
use pes_world::model::{
    Account, AnyOpponentMatchmaker, Name, Profile, QuickMatchCriteria, SameLengthMatchmaker,
};
use pes_world::{Command, Event, LobbyConfig, Outcome, World};

fn lobbies() -> [LobbyConfig; 1] {
    lobbies_for(pes_proto::Title::Pes6)
}

fn lobbies_for(title: pes_proto::Title) -> [LobbyConfig; 1] {
    [LobbyConfig {
        id: LobbyId(1),
        name: "England".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title,
    }]
}

fn world() -> World {
    World::new(lobbies())
}

/// A key-value era world (PES 2021), where a client accepts a pairing itself
/// with its own wire command (`CMD_SEND_MATCHING_RESULT`) rather than being
/// seated automatically. Used by the tests below that exercise a pairing still
/// held as a reservation rather than already joined; see
/// `World::take_quick_match_seat` for why the fixed-binary era no longer
/// reaches that state.
fn world_kv() -> World {
    World::new(lobbies_for(pes_proto::Title::Pes2021))
}

fn profile(n: u32, rating: u16) -> Profile {
    let mut p = Profile::new(
        ProfileId(n as i32),
        UserId(n),
        Name::new(format!("player{n}")),
    );
    p.rating = rating;
    p
}

/// A connection sitting in lobby 1 with a selected profile.
fn seated(w: &mut World, n: u32, rating: u16) -> ConnId {
    seated_as(w, n, rating, pes_proto::Title::Pes6)
}

fn seated_kv(w: &mut World, n: u32, rating: u16) -> ConnId {
    seated_as(w, n, rating, pes_proto::Title::Pes2021)
}

fn seated_as(w: &mut World, n: u32, rating: u16, title: pes_proto::Title) -> ConnId {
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
        profiles: vec![profile(n, rating)],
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

fn criteria(minutes: u8) -> QuickMatchCriteria {
    QuickMatchCriteria {
        minutes,
        similar_rating: false,
        chat: true,
        mode: 0,
        unranked: false,
    }
}

fn search(w: &mut World, conn: ConnId, minutes: u8) -> Outcome {
    w.apply(Command::QuickMatch {
        conn,
        criteria: criteria(minutes),
    })
}

fn messages_to(outcome: &Outcome, target: ConnId) -> Vec<Message> {
    outcome
        .effects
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

fn found_room(w: &mut World, conn: ConnId) -> Option<RoomId> {
    let out = w.apply(Command::GetQuickMatch { conn });
    match messages_to(&out, conn).first() {
        Some(Message::QuickMatchRoom { room, .. }) => *room,
        other => panic!("expected a room report, got {other:?}"),
    }
}

fn rejection(outcome: &Outcome) -> Option<(Operation, Reject)> {
    outcome.effects.iter().find_map(|e| match e {
        Effect::Send {
            message: Message::Rejected { operation, reason },
            ..
        } => Some((*operation, *reason)),
        _ => None,
    })
}

fn room_count(w: &mut World, conn: ConnId) -> usize {
    let out = w.apply(Command::ListRooms { conn });
    out.effects
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::RoomList(rooms),
                ..
            } => Some(rooms.len()),
            _ => None,
        })
        .expect("a room list")
}

#[test]
fn a_first_searcher_opens_a_room_and_is_told_the_search_started() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);

    let out = search(&mut w, a, 10);
    assert_eq!(messages_to(&out, a), vec![Message::QuickMatchSearching]);
    assert!(
        out.events
            .iter()
            .any(|e| matches!(e, Event::RoomCreated { .. })),
        "opening a room is a durable fact, not just a reply"
    );
    assert!(
        found_room(&mut w, a).is_some(),
        "the search is holding a room"
    );
}

#[test]
fn the_room_a_search_opens_is_visible_and_joinable() {
    // The reservation is not a private channel. Quick match finds a room or
    // creates one (inferred), so what it creates is a room like any other and anyone browsing the list can walk into it.
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    let b = seated(&mut w, 2, 100);
    search(&mut w, a, 10);

    assert_eq!(room_count(&mut w, b), 1);
    let room = found_room(&mut w, a).expect("a room");
    let out = w.apply(Command::JoinRoom {
        conn: b,
        room,
        password: None,
    });
    assert!(
        messages_to(&out, b).contains(&Message::RoomJoined {
            room,
            match_time: None
        }),
        "a quick match room takes ordinary joins"
    );
}

#[test]
fn a_second_searcher_is_paired_into_the_same_room() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    let b = seated(&mut w, 2, 100);

    search(&mut w, a, 10);
    let room = found_room(&mut w, a).expect("a room");

    let out = search(&mut w, b, 10);
    // Only the quick-match packets' relative order is asserted here; the
    // member list follows both, see
    // `both_paired_players_are_told_every_member_in_search_order`.
    let quick_match_only = |conn| {
        messages_to(&out, conn)
            .into_iter()
            .filter(|m| {
                matches!(
                    m,
                    Message::QuickMatchSearching | Message::QuickMatchFound { .. }
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        quick_match_only(b),
        vec![
            Message::QuickMatchSearching,
            Message::QuickMatchFound { room }
        ],
        "the acknowledgement comes before the notice"
    );
    assert_eq!(
        quick_match_only(a),
        vec![Message::QuickMatchFound { room }],
        "the player already waiting is told too"
    );
    // Nobody is seated until they accept: seating a PES6 client itself left
    // it on its Quick Match menu with the server holding it in a room
    // (observed, 2026-09-30).
    assert!(!messages_to(&out, a)
        .iter()
        .any(|m| matches!(m, Message::RoomJoined { .. })));
    assert_eq!(
        found_room(&mut w, b),
        Some(room),
        "both are sent to one room"
    );
    assert_eq!(room_count(&mut w, a), 1, "no second room was opened");
}

#[test]
fn the_default_policy_will_not_pair_different_match_lengths() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    let b = seated(&mut w, 2, 100);

    search(&mut w, a, 10);
    let out = search(&mut w, b, 5);

    assert_eq!(
        messages_to(&out, b),
        vec![Message::QuickMatchSearching],
        "not a pairing"
    );
    assert_ne!(found_room(&mut w, a), found_room(&mut w, b));
    assert_eq!(room_count(&mut w, a), 2, "each got their own room");
}

#[test]
fn asking_for_a_similar_opponent_binds_both_players() {
    // Only one of the two set the flag. Honouring it for the asker alone would
    // put the other into a match they did not ask for, which is the case the
    // flag exists to prevent.
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    let b = seated(&mut w, 2, 5000);

    w.apply(Command::QuickMatch {
        conn: a,
        criteria: QuickMatchCriteria {
            minutes: 10,
            similar_rating: true,
            chat: false,
            mode: 0,
            unranked: false,
        },
    });
    let out = w.apply(Command::QuickMatch {
        conn: b,
        criteria: criteria(10),
    });

    assert_eq!(
        messages_to(&out, b),
        vec![Message::QuickMatchSearching],
        "ratings too far apart"
    );
    assert_ne!(found_room(&mut w, a), found_room(&mut w, b));
}

#[test]
fn a_close_rating_pairs_under_the_similar_opponent_flag() {
    let band = SameLengthMatchmaker::default().rating_band;
    let mut w = world();
    let a = seated(&mut w, 1, 1000);
    let b = seated(&mut w, 2, 1000 + band);

    w.apply(Command::QuickMatch {
        conn: a,
        criteria: QuickMatchCriteria {
            minutes: 10,
            similar_rating: true,
            chat: false,
            mode: 0,
            unranked: false,
        },
    });
    w.apply(Command::QuickMatch {
        conn: b,
        criteria: QuickMatchCriteria {
            minutes: 10,
            similar_rating: true,
            chat: false,
            mode: 0,
            unranked: false,
        },
    });

    assert_eq!(
        found_room(&mut w, a),
        found_room(&mut w, b),
        "exactly on the band still pairs"
    );
}

#[test]
fn the_policy_is_replaceable() {
    // The whole point of the seam. The default refuses this pairing on match
    // length; a policy that pairs anyone accepts it, and nothing else changes.
    let mut w = World::new(lobbies()).with_matchmaker(AnyOpponentMatchmaker);
    let a = seated(&mut w, 1, 100);
    let b = seated(&mut w, 2, 9999);

    search(&mut w, a, 10);
    search(&mut w, b, 5);

    assert_eq!(found_room(&mut w, a), found_room(&mut w, b));
}

#[test]
fn a_waiting_player_is_asked_before_a_newcomer_takes_their_seat() {
    // The waiting player's criteria are the room's, so a newcomer whose own
    // criteria are looser does not get to override them.
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    let b = seated(&mut w, 2, 9000);

    w.apply(Command::QuickMatch {
        conn: a,
        criteria: QuickMatchCriteria {
            minutes: 10,
            similar_rating: true,
            chat: false,
            mode: 0,
            unranked: false,
        },
    });
    let out = w.apply(Command::QuickMatch {
        conn: b,
        criteria: QuickMatchCriteria {
            minutes: 10,
            similar_rating: false,
            chat: false,
            mode: 0,
            unranked: false,
        },
    });
    assert_eq!(messages_to(&out, b), vec![Message::QuickMatchSearching]);
}

#[test]
fn a_full_room_takes_no_more_searchers() {
    let mut w = World::new(lobbies()).with_matchmaker(AnyOpponentMatchmaker);
    let a = seated(&mut w, 1, 100);
    let b = seated(&mut w, 2, 100);
    let c = seated(&mut w, 3, 100);

    search(&mut w, a, 10);
    search(&mut w, b, 10);
    let room = found_room(&mut w, a).expect("a room");
    search(&mut w, c, 10);

    assert_ne!(
        found_room(&mut w, c),
        Some(room),
        "quick match is one against one"
    );
    assert_eq!(room_count(&mut w, a), 2);
}

#[test]
fn cancelling_releases_the_seat_and_closes_an_empty_room() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    search(&mut w, a, 10);

    let out = w.apply(Command::CancelQuickMatch { conn: a });
    // The answer first; then the canceller, in the lobby too, is shown the
    // room gone like everyone else.
    let got = messages_to(&out, a);
    assert_eq!(got.first(), Some(&Message::QuickMatchCancelled));
    assert!(
        matches!(got[1..], [Message::RoomUpdated(ref d)] if d.occupants.is_empty()),
        "{got:?}"
    );
    assert!(out
        .events
        .iter()
        .any(|e| matches!(e, Event::RoomClosed { .. })));
    assert_eq!(found_room(&mut w, a), None);
    assert_eq!(
        room_count(&mut w, a),
        0,
        "no abandoned room is left in the list"
    );
}

#[test]
fn cancelling_with_no_search_running_is_refused_rather_than_ignored() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    let out = w.apply(Command::CancelQuickMatch { conn: a });
    assert_eq!(
        rejection(&out),
        Some((Operation::CancelQuickMatch, Reject::NotSearching))
    );
}

/// A client that gives up on a search itself says nothing (PES 2013 after
/// 190 s, PES 2021 after 300 s, read from both clients) and searches again.
/// The second search replaces the first, so the player is neither refused nor
/// left holding two seats.
#[test]
fn searching_again_replaces_the_first_search() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    search(&mut w, a, 10);
    let out = search(&mut w, a, 10);
    assert_eq!(rejection(&out), None);
    assert!(messages_to(&out, a).contains(&Message::QuickMatchSearching));
    assert_eq!(
        room_count(&mut w, a),
        1,
        "the first search's room was let go"
    );
    let b = seated(&mut w, 2, 100);
    search(&mut w, b, 10);
    assert!(
        found_room(&mut w, a).is_some(),
        "and the new search still pairs"
    );
}

/// A player still seated in a paired room whose match never happened can
/// search again; the old seat is let go.
#[test]
fn a_search_from_a_stale_paired_seat_starts_afresh() {
    let mut w = world();
    let (a, b) = (seated(&mut w, 1, 100), seated(&mut w, 2, 100));
    search(&mut w, a, 10);
    search(&mut w, b, 10);
    w.apply(Command::AcceptQuickMatch { conn: a });
    let out = search(&mut w, a, 10);
    assert_eq!(rejection(&out), None);
    assert!(
        messages_to(&out, a)
            .iter()
            .all(|m| !matches!(m, Message::RoomLeft { .. })),
        "no stray leave reply"
    );
}

#[test]
fn a_search_outside_a_lobby_is_refused() {
    let mut w = world();
    let conn = ConnId(1);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
    });
    let out = search(&mut w, conn, 10);
    assert_eq!(
        rejection(&out),
        Some((Operation::QuickMatch, Reject::NotInLobby))
    );
}

#[test]
fn asking_for_a_result_before_searching_reports_no_room() {
    // Not a refusal. The client asks this after being told a search started, and
    // an empty answer is a legitimate state rather than an error.
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    assert_eq!(found_room(&mut w, a), None);
}

#[test]
fn disconnecting_releases_the_seat() {
    // The case a reservation scheme gets wrong: a seat held by a connection that
    // is gone pairs a live player with a ghost, and the pairing rule cannot
    // notice because it asks about profiles rather than about liveness.
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    let b = seated(&mut w, 2, 100);
    search(&mut w, a, 10);

    let out = w.apply(Command::Disconnected { conn: a });
    assert!(out
        .events
        .iter()
        .any(|e| matches!(e, Event::RoomClosed { .. })));
    assert_eq!(room_count(&mut w, b), 0);

    search(&mut w, b, 10);
    assert_eq!(
        room_count(&mut w, b),
        1,
        "b opened a fresh room rather than joining a ghost"
    );
}

#[test]
fn leaving_the_lobby_releases_the_seat() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    let b = seated(&mut w, 2, 100);
    search(&mut w, a, 10);

    w.apply(Command::LeaveLobby { conn: a });
    assert_eq!(room_count(&mut w, b), 0);
    assert_eq!(found_room(&mut w, a), None);
}

#[test]
fn a_held_room_survives_its_only_occupant_leaving() {
    // `remove_from_room` closes a room the moment it empties. A quick match room
    // is empty between being opened and being joined, so that rule had to learn
    // about reservations or it would delete the room the client is about to be
    // sent to.
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    search(&mut w, a, 10);
    let room = found_room(&mut w, a).expect("a room");

    w.apply(Command::JoinRoom {
        conn: a,
        room,
        password: None,
    });
    w.apply(Command::LeaveRoom { conn: a });

    assert_eq!(room_count(&mut w, a), 1, "the seat is still held");
    assert_eq!(found_room(&mut w, a), Some(room));
}

#[test]
fn the_legacy_request_reports_nothing_and_drops_the_player_from_the_lobby() {
    // As captured, including the part that reads like a mistake: 0x4a00 is
    // answered with "no results" and then the player exits the lobby,
    // notifying everyone still in it.
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    let b = seated(&mut w, 2, 100);

    let out = w.apply(Command::QuickMatchLegacy { conn: a });
    let to_a = messages_to(&out, a);
    assert_eq!(to_a.first(), Some(&Message::QuickMatchLegacyEmpty));
    assert!(
        to_a.contains(&Message::LobbyLeft { lobby: LobbyId(1) }),
        "the recorded session drops the player out of the lobby"
    );
    assert_eq!(
        messages_to(&out, b),
        vec![Message::LobbyOccupantLeft {
            profile: ProfileId(1)
        }],
        "everyone still there is told"
    );
}

#[test]
fn the_legacy_request_outside_a_lobby_still_answers() {
    let mut w = world();
    let conn = ConnId(1);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
    });
    let out = w.apply(Command::QuickMatchLegacy { conn });
    assert_eq!(
        messages_to(&out, conn),
        vec![Message::QuickMatchLegacyEmpty]
    );
}

fn is_legacy(m: &Message) -> bool {
    matches!(m, Message::LegacyQuickMatch(_))
}

#[test]
fn two_legacy_searchers_are_paired_with_every_message_on_the_legacy_path() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    let b = seated(&mut w, 2, 100);

    let first = w.apply(Command::LegacyQuickMatch {
        conn: a,
        criteria: criteria(10),
    });
    assert_eq!(
        messages_to(&first, a),
        vec![Message::LegacyQuickMatch(Box::new(
            Message::QuickMatchSearching
        ))]
    );

    let second = w.apply(Command::LegacyQuickMatch {
        conn: b,
        criteria: criteria(10),
    });
    for conn in [a, b] {
        let got = messages_to(&second, conn);
        assert!(!got.is_empty());
        assert!(
            got.iter().all(is_legacy),
            "{conn:?} got a plain quick match message: {got:?}"
        );
        assert!(got.iter().any(|m| matches!(
            m,
            Message::LegacyQuickMatch(inner) if matches!(**inner, Message::QuickMatchPaired { .. })
        )));
    }

    let result = w.apply(Command::GetQuickMatch { conn: a });
    let got = messages_to(&result, a);
    assert!(matches!(
        got.as_slice(),
        [Message::LegacyQuickMatch(inner)]
            if matches!(**inner, Message::QuickMatchRoom { opponent: Some(_), .. })
    ));
}

#[test]
fn a_legacy_pairing_readied_in_its_room_is_played_and_recorded() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    let b = seated(&mut w, 2, 100);
    for conn in [a, b] {
        w.apply(Command::LegacyQuickMatch {
            conn,
            criteria: criteria(10),
        });
    }
    for conn in [a, b] {
        w.apply(Command::GetQuickMatch { conn });
    }
    // The settings relay is what seats a pairing in its room.
    w.apply(Command::RelayRoomSettings {
        conn: a,
        settings: vec![0; 72],
    });
    for conn in [a, b] {
        w.apply(Command::SelectTeam { conn, team: 52 });
    }
    for conn in [a, b] {
        w.apply(Command::SetReady {
            conn,
            state: pes_world::command::ReadyState::Ready,
        });
    }
    let back = w.apply(Command::EndMatch { conn: a });
    assert!(
        messages_to(&back, a).iter().any(|m| matches!(
            m,
            Message::MatchExited { participants, .. } if participants.len() == 2
        )),
        "{:?}",
        messages_to(&back, a)
    );
}

#[test]
fn a_legacy_qualifying_match_goes_on_the_competition_table() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    let b = seated(&mut w, 2, 100);
    for conn in [a, b] {
        w.apply(Command::EnterCompetition {
            conn,
            compe: 601,
            capacity: 2,
            keep_places: true,
            ends_at: None,
        });
        w.apply(Command::SetCompetitionTeam {
            conn,
            team: pes_world::competition::CompetitionTeam {
                id: 52,
                name: String::new(),
                members: vec!["52 53 54".into()],
            },
        });
    }
    let qualifying = QuickMatchCriteria {
        mode: pes_world::competition::QUALIFYING_SEARCH,
        ..criteria(10)
    };
    for conn in [a, b] {
        w.apply(Command::LegacyQuickMatch {
            conn,
            criteria: qualifying,
        });
    }
    for conn in [a, b] {
        w.apply(Command::GetQuickMatch { conn });
    }
    w.apply(Command::RelayRoomSettings {
        conn: a,
        settings: vec![0; 72],
    });
    for conn in [a, b] {
        w.apply(Command::SelectTeam { conn, team: 52 });
    }
    for conn in [a, b] {
        w.apply(Command::SetReady {
            conn,
            state: pes_world::command::ReadyState::Ready,
        });
    }
    w.apply(Command::EndMatch { conn: a });
    let table = &w.competitions()[0].qualifying;
    assert_eq!(table.len(), 1, "{table:?}");
    assert_eq!(table[0].winner, None);
}

#[test]
fn a_goalless_qualifying_match_with_both_results_is_filed_as_agreed() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    let b = seated(&mut w, 2, 100);
    for conn in [a, b] {
        w.apply(Command::EnterCompetition {
            conn,
            compe: 601,
            capacity: 2,
            keep_places: true,
            ends_at: None,
        });
        w.apply(Command::SetCompetitionTeam {
            conn,
            team: pes_world::competition::CompetitionTeam {
                id: 52,
                name: String::new(),
                members: vec!["52 53 54".into()],
            },
        });
    }
    let qualifying = QuickMatchCriteria {
        mode: pes_world::competition::QUALIFYING_SEARCH,
        ..criteria(10)
    };
    for conn in [a, b] {
        w.apply(Command::LegacyQuickMatch {
            conn,
            criteria: qualifying,
        });
    }
    for conn in [a, b] {
        w.apply(Command::GetQuickMatch { conn });
    }
    w.apply(Command::RelayRoomSettings {
        conn: a,
        settings: vec![0; 72],
    });
    for conn in [a, b] {
        w.apply(Command::SelectTeam { conn, team: 52 });
    }
    for conn in [a, b] {
        w.apply(Command::SetReady {
            conn,
            state: pes_world::command::ReadyState::Ready,
        });
    }
    for (conn, own, other) in [(a, 19, 21), (b, 21, 19)] {
        w.apply(Command::CompetitionReport {
            conn,
            report: pes_world::competition_reports::Report::Result {
                own_points: own,
                team_slot: 0,
                other_points: other,
            },
        });
    }
    w.apply(Command::ReportMatchState {
        conn: a,
        playing: false,
        state: 10,
    });
    w.apply(Command::EndMatch { conn: a });
    let reports = &w.competitions()[0].reports;
    assert_eq!(w.competitions()[0].qualifying.len(), 1, "table");
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(
        reports[0].verdict,
        pes_world::competition_reports::Verdict::Agreed
    );
}

#[test]
fn an_ordinary_search_after_a_legacy_one_is_not_wrapped() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    w.apply(Command::LegacyQuickMatch {
        conn: a,
        criteria: criteria(10),
    });
    w.apply(Command::CancelQuickMatch { conn: a });
    let again = search(&mut w, a, 10);
    assert_eq!(messages_to(&again, a), vec![Message::QuickMatchSearching]);
}

#[test]
fn a_legacy_cancel_and_a_refusal_stay_on_the_legacy_path() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    w.apply(Command::LegacyQuickMatch {
        conn: a,
        criteria: criteria(10),
    });
    let cancelled = w.apply(Command::CancelQuickMatch { conn: a });
    assert_eq!(
        messages_to(&cancelled, a).first(),
        Some(&Message::LegacyQuickMatch(Box::new(
            Message::QuickMatchCancelled
        )))
    );
    let refused = w.apply(Command::CancelQuickMatch { conn: a });
    assert!(matches!(
        messages_to(&refused, a).as_slice(),
        [Message::LegacyQuickMatch(inner)]
            if matches!(**inner, Message::Rejected { operation: Operation::CancelQuickMatch, .. })
    ));
}

// --- Player search ---------------------------------------------------------

fn search_players(w: &mut World, conn: ConnId, name: &str, exact: bool) -> Vec<Profile> {
    let out = w.apply(Command::SearchPlayers {
        conn,
        query: PlayerQuery {
            name: name.into(),
            exact,
        },
    });
    match messages_to(&out, conn).first() {
        Some(Message::PlayerSearchResults(found)) => {
            found.iter().map(|h| h.profile.clone()).collect()
        }
        other => panic!("expected results, got {other:?}"),
    }
}

#[test]
fn a_partial_search_matches_a_substring_of_the_name() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    seated(&mut w, 2, 100);

    let found = search_players(&mut w, a, "layer", false);
    assert_eq!(found.len(), 2, "both players contain the substring");
}

#[test]
fn an_exact_search_matches_the_whole_name_only() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    seated(&mut w, 2, 100);

    assert!(search_players(&mut w, a, "layer", true).is_empty());
    let found = search_players(&mut w, a, "player2", true);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name.as_str(), "player2");
}

#[test]
fn searching_is_case_insensitive_in_both_modes() {
    // Profile names are compared case-insensitively everywhere else in this
    // server, because the recorded session schema's unique index is.
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    assert_eq!(search_players(&mut w, a, "PLAYER1", true).len(), 1);
    assert_eq!(search_players(&mut w, a, "PLAY", false).len(), 1);
}

#[test]
fn an_empty_query_matches_nobody() {
    // Not everybody. A substring search for the empty string matches every name
    // there is, which would turn one packet into a broadcast of the whole server.
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    seated(&mut w, 2, 100);
    assert!(search_players(&mut w, a, "", false).is_empty());
}

#[test]
fn results_are_ordered_the_same_way_every_time() {
    // Sessions live in a hash map. Without an explicit order the same search
    // returns the same players in a different order on every call, which looks
    // like a bug to anyone reading the list.
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    for n in 2..8 {
        seated(&mut w, n, 100);
    }
    let first = search_players(&mut w, a, "player", false);
    for _ in 0..5 {
        assert_eq!(search_players(&mut w, a, "player", false), first);
    }
    let names: Vec<&str> = first.iter().map(|p| p.name.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
}

#[test]
fn results_are_bounded() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    for n in 2..(pes_world::world::MAX_SEARCH_RESULTS as u32 + 10) {
        seated(&mut w, n, 100);
    }
    let found = search_players(&mut w, a, "player", false);
    assert_eq!(found.len(), pes_world::world::MAX_SEARCH_RESULTS);
}

#[test]
fn a_player_who_has_not_selected_a_profile_is_not_findable() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    let b = ConnId(99);
    w.apply(Command::Connected {
        conn: b,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn: b,
        account: Account {
            id: UserId(99),
            display_name: Name::new("u99"),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![profile(99, 100)],
    });
    assert!(search_players(&mut w, a, "player99", true).is_empty());
}

/// Both players are told who they were paired with, in search order, so the
/// first searcher is the owner on every client.
#[test]
fn both_paired_players_are_told_every_member_in_search_order() {
    let mut w = world();
    let a = seated(&mut w, 1, 1000);
    let b = seated(&mut w, 2, 1000);
    search(&mut w, a, 10);
    let out = search(&mut w, b, 10);
    for conn in [a, b] {
        let members = messages_to(&out, conn).into_iter().find_map(|m| match m {
            Message::QuickMatchPaired { members, .. } => Some(members),
            _ => None,
        });
        let pids: Vec<i32> = members
            .expect("told the pairing")
            .iter()
            .map(|m| m.profile.id.0)
            .collect();
        assert_eq!(pids, vec![1, 2]);
    }
}

/// Accepting takes up the reserved seat: both paired players end up in the
/// room, the reservations are gone, and nobody else is paired into it.
///
/// A key-value era world (PES 2021 sends its own accept,
/// `CMD_SEND_MATCHING_RESULT`): the fixed-binary era seats both players the
/// moment they are paired, with no accept to wait for (see
/// `World::take_quick_match_seat`), so this scenario no longer arises there.
#[test]
fn accepting_joins_the_reserved_room_and_closes_it_to_new_searchers() {
    let mut w = world_kv();
    let (a, b, c) = (
        seated_kv(&mut w, 1, 1000),
        seated_kv(&mut w, 2, 1000),
        seated_kv(&mut w, 3, 1000),
    );
    search(&mut w, a, 10);
    search(&mut w, b, 10);
    let room = found_room(&mut w, a).expect("a has a room");
    for conn in [a, b] {
        let out = w.apply(Command::AcceptQuickMatch { conn });
        assert!(
            messages_to(&out, conn).contains(&Message::RoomJoined {
                room,
                match_time: None
            }),
            "{conn:?} joined: {out:?}",
        );
    }
    assert_eq!(found_room(&mut w, a), None, "the reservation is given up");
    search(&mut w, c, 10);
    assert_ne!(
        found_room(&mut w, c),
        Some(room),
        "an accepted room takes no new searcher"
    );
    let again = w.apply(Command::AcceptQuickMatch { conn: a });
    assert_eq!(
        rejection(&again),
        Some((Operation::AcceptQuickMatch, Reject::NotSearching))
    );
}

/// A pairing that lost a member is not offered to the next searcher, and its
/// remaining member learns it has no room.
///
/// A key-value era world: see `accepting_joins_the_reserved_room_and_closes_it_to_new_searchers`
/// for why the fixed-binary era, which seats both players on pairing, does
/// not have an unaccepted reservation to lose a member from.
#[test]
fn a_pairing_that_lost_a_member_is_not_reoffered() {
    let mut w = world_kv();
    let (a, b, c) = (
        seated_kv(&mut w, 1, 100),
        seated_kv(&mut w, 2, 100),
        seated_kv(&mut w, 3, 100),
    );
    search(&mut w, a, 10);
    search(&mut w, b, 10);
    w.apply(Command::CancelQuickMatch { conn: b });
    assert_eq!(found_room(&mut w, a), None, "the partner is gone");
    let out = search(&mut w, c, 10);
    assert!(
        !messages_to(&out, a)
            .iter()
            .any(|m| matches!(m, Message::QuickMatchPaired { .. })),
        "the newcomer opens its own room"
    );
}

/// A member leaving while the connection check is under way fails it for the
/// rest at once, and the same two are not paired straight back together.
///
/// A key-value era world: PES 2021's relay check runs between an accepted
/// pairing and kickoff (`docs/pes2021-matching-sequence.md`); the fixed-binary
/// era seats both players immediately (see
/// `accepting_joins_the_reserved_room_and_closes_it_to_new_searchers`) and has
/// no such check.
#[test]
fn a_member_leaving_mid_check_fails_it_and_the_pair_is_kept_apart() {
    let mut w = world_kv();
    let (a, b) = (seated_kv(&mut w, 1, 100), seated_kv(&mut w, 2, 100));
    search(&mut w, a, 10);
    search(&mut w, b, 10);
    w.apply(Command::ReportMatchCheck { conn: a, ok: true });
    let out = w.apply(Command::CancelQuickMatch { conn: b });
    assert!(messages_to(&out, a).contains(&Message::MatchCheckVerdict { ok: false }));
    search(&mut w, a, 10);
    let out = search(&mut w, b, 10);
    assert!(!messages_to(&out, b)
        .iter()
        .any(|m| matches!(m, Message::QuickMatchPaired { .. })));
}

/// Searches for different kinds of match (a PES 2021 Quick Match and a myClub
/// one) never pair.
#[test]
fn searches_for_different_modes_do_not_pair() {
    let mut w = world();
    let (a, b) = (seated(&mut w, 1, 100), seated(&mut w, 2, 100));
    w.apply(Command::QuickMatch {
        conn: a,
        criteria: QuickMatchCriteria {
            mode: 1,
            ..criteria(10)
        },
    });
    let out = w.apply(Command::QuickMatch {
        conn: b,
        criteria: QuickMatchCriteria {
            mode: 2,
            ..criteria(10)
        },
    });
    assert!(!messages_to(&out, b)
        .iter()
        .any(|m| matches!(m, Message::QuickMatchPaired { .. })));
}

/// A cancelled search's room is removed from everyone's room list: the lobby
/// is sent it with nobody in it.
#[test]
fn a_cancelled_search_tells_the_lobby_its_room_is_gone() {
    let mut w = world();
    let (a, b) = (seated(&mut w, 1, 100), seated(&mut w, 2, 100));
    search(&mut w, a, 10);
    let out = w.apply(Command::CancelQuickMatch { conn: a });
    assert!(messages_to(&out, b)
        .iter()
        .any(|m| matches!(m, Message::RoomUpdated(d) if d.occupants.is_empty())));
}

#[test]
fn each_paired_player_is_told_the_other_and_the_seats_are_opposite() {
    let mut w = world();
    let (a, b) = (seated(&mut w, 1, 100), seated(&mut w, 2, 100));
    search(&mut w, a, 10);
    search(&mut w, b, 10);
    let opponent =
        |w: &mut World, conn| match messages_to(&w.apply(Command::GetQuickMatch { conn }), conn)
            .first()
        {
            Some(Message::QuickMatchRoom {
                opponent: Some(o), ..
            }) => o.clone(),
            other => panic!("expected an opponent, got {other:?}"),
        };
    let (of_a, of_b) = (opponent(&mut w, a), opponent(&mut w, b));
    assert_eq!(of_a.member.profile.id, ProfileId(2));
    assert_eq!(of_b.member.profile.id, ProfileId(1));
    assert!(
        of_a.first && !of_b.first,
        "the player who searched first is the first seat"
    );
}

#[test]
fn a_player_whose_partner_left_is_told_of_no_opponent() {
    let mut w = world();
    let (a, b) = (seated(&mut w, 1, 100), seated(&mut w, 2, 100));
    search(&mut w, a, 10);
    search(&mut w, b, 10);
    w.apply(Command::Disconnected { conn: b });
    match messages_to(&w.apply(Command::GetQuickMatch { conn: a }), a).first() {
        Some(Message::QuickMatchRoom { opponent: None, .. }) => {}
        other => panic!("expected no opponent, got {other:?}"),
    }
}

/// A search made with local guests (PES 2013's ranked 2 vs 2) pairs only with
/// another such search, and every member of the pairing is marked as having
/// guests; a one-player search is left waiting.
#[test]
fn guest_searches_pair_only_with_guest_searches_and_say_so() {
    use pes_world::model::GUEST_SEARCH;
    let mut w = world();
    let (a, b, c) = (
        seated(&mut w, 1, 100),
        seated(&mut w, 2, 100),
        seated(&mut w, 3, 100),
    );
    let guest = QuickMatchCriteria {
        mode: GUEST_SEARCH,
        ..criteria(10)
    };
    w.apply(Command::QuickMatch {
        conn: a,
        criteria: guest,
    });
    let out = w.apply(Command::QuickMatch {
        conn: c,
        criteria: criteria(10),
    });
    assert!(!messages_to(&out, c)
        .iter()
        .any(|m| matches!(m, Message::QuickMatchPaired { .. })));
    let out = w.apply(Command::QuickMatch {
        conn: b,
        criteria: guest,
    });
    let members = messages_to(&out, b)
        .into_iter()
        .find_map(|m| match m {
            Message::QuickMatchPaired { members, .. } => Some(members),
            _ => None,
        })
        .expect("the two guest searches pair");
    let pids: Vec<i32> = members.iter().map(|m| m.profile.id.0).collect();
    assert_eq!(pids, vec![1, 2]);
    assert!(members.iter().all(|m| m.guests));
}

/// A search for four consoles (PES 2011's Ranking Match 2 vs 2) is paired
/// only when the fourth searcher arrives, tells all four so in one member
/// list, and never takes a one-against-one searcher.
#[test]
fn a_four_player_search_pairs_when_the_fourth_arrives() {
    use pes_world::model::FOUR_PLAYER_SEARCH;
    let mut w = world();
    let conns: Vec<_> = (1..=5).map(|i| seated(&mut w, i, 100)).collect();
    let four = QuickMatchCriteria {
        mode: FOUR_PLAYER_SEARCH,
        ..criteria(10)
    };
    let paired = |out: &pes_world::command::Outcome, c| {
        messages_to(out, c).into_iter().find_map(|m| match m {
            Message::QuickMatchPaired { members, .. } => Some(members),
            _ => None,
        })
    };
    for c in &conns[..3] {
        let out = w.apply(Command::QuickMatch {
            conn: *c,
            criteria: four,
        });
        assert!(paired(&out, *c).is_none());
        assert!(messages_to(&out, *c)
            .iter()
            .any(|m| matches!(m, Message::QuickMatchSearching)));
    }
    // A one-against-one search does not fill the fourth seat.
    let out = w.apply(Command::QuickMatch {
        conn: conns[4],
        criteria: criteria(10),
    });
    assert!(paired(&out, conns[4]).is_none());
    let out = w.apply(Command::QuickMatch {
        conn: conns[3],
        criteria: four,
    });
    for c in &conns[..4] {
        let members = paired(&out, *c).expect("all four are told");
        let pids: Vec<i32> = members.iter().map(|m| m.profile.id.0).collect();
        assert_eq!(pids, vec![1, 2, 3, 4]);
        assert!(members.iter().all(|m| !m.guests));
    }
}

/// Two accounts whose pairing failed are not paired again for the configured
/// time, and are once it has passed.
#[test]
fn a_failed_pair_is_kept_apart_for_the_configured_time_only() {
    let mut w = world_kv();
    w.set_repair_after_secs(30);
    w.set_now(1000);
    let (a, b) = (seated_kv(&mut w, 1, 100), seated_kv(&mut w, 2, 100));
    search(&mut w, a, 10);
    search(&mut w, b, 10);
    w.apply(Command::ReportMatchCheck { conn: a, ok: true });
    w.apply(Command::CancelQuickMatch { conn: b });
    let paired = |o: &Outcome, c: ConnId| {
        messages_to(o, c)
            .iter()
            .any(|m| matches!(m, Message::QuickMatchPaired { .. }))
    };
    w.set_now(1029);
    search(&mut w, a, 10);
    assert!(
        !paired(&search(&mut w, b, 10), b),
        "still inside the window"
    );
    w.apply(Command::CancelQuickMatch { conn: a });
    w.apply(Command::CancelQuickMatch { conn: b });
    w.set_now(1030);
    search(&mut w, a, 10);
    assert!(paired(&search(&mut w, b, 10), b), "the window has passed");
}

/// A pairing in its offer stage loses a member: the one who stays is told
/// there is no opponent when it asks, and is refused when it accepts, so it
/// is never put in a room alone. Its search is then free to start again.
#[test]
fn a_pairing_that_loses_a_member_before_accept_cancels_for_the_other() {
    let mut w = world_kv();
    let (a, b) = (seated_kv(&mut w, 1, 100), seated_kv(&mut w, 2, 100));
    search(&mut w, a, 10);
    search(&mut w, b, 10);
    w.apply(Command::Disconnected { conn: b });

    match messages_to(&w.apply(Command::GetQuickMatch { conn: a }), a).first() {
        Some(Message::QuickMatchRoom { room: None, .. }) => {}
        other => panic!("expected no room, got {other:?}"),
    }
    let out = w.apply(Command::AcceptQuickMatch { conn: a });
    assert!(
        !messages_to(&out, a)
            .iter()
            .any(|m| matches!(m, Message::RoomJoined { .. })),
        "joined a room with nobody: {out:?}"
    );
    let again = search(&mut w, a, 10);
    assert!(
        messages_to(&again, a).contains(&Message::QuickMatchSearching),
        "the survivor can search again: {again:?}"
    );
}

/// Pairs anybody with player 3 and nobody else with each other, so two
/// searchers wait side by side for the same newcomer.
#[derive(Debug)]
struct OnlyWithThree;

impl pes_world::model::Matchmaker for OnlyWithThree {
    fn accepts(
        &self,
        w: &Profile,
        _: QuickMatchCriteria,
        c: &Profile,
        _: QuickMatchCriteria,
    ) -> bool {
        w.id.0 == 3 || c.id.0 == 3
    }
}

fn report_nat(w: &mut World, conn: ConnId, nat_type: i64) {
    w.apply(Command::ReportAddresses {
        conn,
        addresses: pes_world::model::PeerAddresses {
            ntl: Some(pes_world::model::NtlAddresses {
                nat_type,
                ..Default::default()
            }),
            ..Default::default()
        },
    });
}

/// With two waiting rooms that would both take a newcomer, the one whose
/// holder can accept a peer is chosen over an earlier one that cannot.
#[test]
fn pairing_prefers_the_room_with_the_better_route() {
    let mut w = World::new(lobbies()).with_matchmaker(OnlyWithThree);
    let (x, y, c) = (
        seated(&mut w, 1, 100),
        seated(&mut w, 2, 100),
        seated(&mut w, 3, 100),
    );
    report_nat(&mut w, x, 0);
    report_nat(&mut w, y, 0x10);
    report_nat(&mut w, c, 0x10);
    search(&mut w, x, 10);
    search(&mut w, y, 10);
    let out = search(&mut w, c, 10);
    let members = messages_to(&out, c)
        .into_iter()
        .find_map(|m| match m {
            Message::QuickMatchPaired { members, .. } => Some(members),
            _ => None,
        })
        .expect("the newcomer is paired");
    let pids: Vec<i32> = members.iter().map(|m| m.profile.id.0).collect();
    assert_eq!(
        pids,
        vec![2, 3],
        "paired with the holder that accepts peers"
    );
}

fn report_sums(w: &mut World, conn: ConnId, param: &str, ranked_barred: bool) {
    w.apply(Command::ReportChecksums {
        conn,
        entry_check_sum: "e".into(),
        param_check_sum: param.into(),
        dlc_version: "1".into(),
        ranked_barred,
    });
}

/// Digests that differ outrank the route: the newcomer is paired with the
/// holder reporting its own digest even though that holder's route is worse.
#[test]
fn pairing_prefers_the_holder_with_the_same_data_digests() {
    let mut w = World::new(lobbies()).with_matchmaker(OnlyWithThree);
    let (x, y, c) = (
        seated(&mut w, 1, 100),
        seated(&mut w, 2, 100),
        seated(&mut w, 3, 100),
    );
    report_nat(&mut w, x, 0);
    report_nat(&mut w, y, 0x10);
    report_nat(&mut w, c, 0x10);
    report_sums(&mut w, x, "stock", false);
    report_sums(&mut w, y, "patched", false);
    report_sums(&mut w, c, "patched", false);
    search(&mut w, x, 10);
    search(&mut w, y, 10);
    let out = search(&mut w, c, 10);
    let members = messages_to(&out, c)
        .into_iter()
        .find_map(|m| match m {
            Message::QuickMatchPaired { members, .. } => Some(members),
            _ => None,
        })
        .expect("the newcomer is paired");
    let pids: Vec<i32> = members.iter().map(|m| m.profile.id.0).collect();
    assert_eq!(pids, vec![2, 3]);
}

/// A client barred by the reference-digest check cannot start a ranked search
/// and can start an unranked one.
#[test]
fn a_barred_client_is_refused_ranked_quick_match_only() {
    let mut w = world();
    let a = seated(&mut w, 1, 100);
    report_sums(&mut w, a, "patched", true);
    let out = search(&mut w, a, 10);
    assert_eq!(
        rejection(&out),
        Some((Operation::QuickMatch, Reject::ChecksumMismatch))
    );
    let out = w.apply(Command::QuickMatch {
        conn: a,
        criteria: QuickMatchCriteria {
            unranked: true,
            ..criteria(10)
        },
    });
    assert_eq!(rejection(&out), None);
    report_sums(&mut w, a, "stock", false);
    w.apply(Command::CancelQuickMatch { conn: a });
    assert_eq!(rejection(&search(&mut w, a, 10)), None);
}

/// The World keeps no timer on a search: the client's own timer ends it by
/// sending a cancel. So a search restarted after a cancel is not ended by
/// anything left over from the first, however much time passes.
#[test]
fn time_passing_does_not_end_a_search_started_after_a_cancel() {
    let mut w = world();
    w.set_now(100);
    let (a, b) = (seated(&mut w, 1, 100), seated(&mut w, 2, 100));
    search(&mut w, a, 10);
    w.apply(Command::CancelQuickMatch { conn: a });
    w.set_now(110);
    search(&mut w, a, 10);
    for t in [200, 400, 4000] {
        w.set_now(t);
        w.apply(Command::Tick);
    }
    let out = search(&mut w, b, 10);
    assert!(
        messages_to(&out, b)
            .iter()
            .any(|m| matches!(m, Message::QuickMatchPaired { .. })),
        "the second search is still waiting: {out:?}"
    );
}

/// A key-value client browsing the lobby is not offered a room that a search
/// is holding, and cannot walk into one; the searcher's own accept still
/// joins it. A fixed-binary client keeps seeing it (see the test above).
#[test]
fn a_searching_room_is_not_offered_to_a_key_value_client() {
    let mut w = world_kv();
    let (a, b, c) = (
        seated_kv(&mut w, 1, 100),
        seated_kv(&mut w, 2, 100),
        seated_kv(&mut w, 3, 100),
    );
    search(&mut w, a, 10);
    assert_eq!(room_count(&mut w, c), 0, "not in the list");
    let room = found_room(&mut w, a).expect("a room");
    let out = w.apply(Command::JoinRoom {
        conn: c,
        room,
        password: None,
    });
    assert!(
        !messages_to(&out, c)
            .iter()
            .any(|m| matches!(m, Message::RoomJoined { .. })),
        "joined a search room: {out:?}"
    );
    search(&mut w, b, 10);
    let out = w.apply(Command::AcceptQuickMatch { conn: a });
    assert!(messages_to(&out, a)
        .iter()
        .any(|m| matches!(m, Message::RoomJoined { .. })));
}

fn quick_numbers(w: &mut World, conn: ConnId) -> pes_world::command::QuickMatchNumbers {
    match messages_to(&w.apply(Command::GetQuickMatchNumbers { conn }), conn).first() {
        Some(Message::QuickMatchNumbers(n)) => *n,
        other => panic!("expected the quick match numbers, got {other:?}"),
    }
}

/// The Quick Match data panel counts people by mode: a waiting search and a
/// pairing in play both count, a console with a guest counts two, and a search
/// that is cancelled or whose match is over counts nobody.
#[test]
fn the_quick_match_numbers_count_the_people_in_each_mode() {
    use pes_world::model::GUEST_SEARCH;
    let mut w = world();
    let (a, b, c) = (
        seated(&mut w, 1, 100),
        seated(&mut w, 2, 100),
        seated(&mut w, 3, 100),
    );
    assert_eq!(
        quick_numbers(&mut w, c),
        pes_world::command::QuickMatchNumbers::default()
    );

    let ranked_two = QuickMatchCriteria {
        mode: GUEST_SEARCH,
        ..criteria(10)
    };
    w.apply(Command::QuickMatch {
        conn: a,
        criteria: ranked_two,
    });
    let waiting = quick_numbers(&mut w, c);
    assert_eq!(
        (waiting.rank_1vs1, waiting.rank_2vs2, waiting.free_2vs2),
        (0, 2, 0)
    );

    w.apply(Command::QuickMatch {
        conn: b,
        criteria: ranked_two,
    });
    let paired = quick_numbers(&mut w, c);
    assert_eq!(
        (paired.rank_1vs1, paired.rank_2vs2, paired.free_2vs2),
        (0, 4, 0)
    );

    w.apply(Command::Disconnected { conn: a });
    w.apply(Command::Disconnected { conn: b });
    assert_eq!(
        quick_numbers(&mut w, c),
        pes_world::command::QuickMatchNumbers::default()
    );

    let friendly_two = QuickMatchCriteria {
        mode: GUEST_SEARCH,
        unranked: true,
        ..criteria(10)
    };
    w.apply(Command::QuickMatch {
        conn: c,
        criteria: friendly_two,
    });
    let d = seated(&mut w, 4, 100);
    let friendly = quick_numbers(&mut w, d);
    assert_eq!(
        (friendly.rank_1vs1, friendly.rank_2vs2, friendly.free_2vs2),
        (0, 0, 2)
    );

    w.apply(Command::CancelQuickMatch { conn: c });
    let single = QuickMatchCriteria { ..criteria(10) };
    w.apply(Command::QuickMatch {
        conn: d,
        criteria: single,
    });
    let one = quick_numbers(&mut w, c);
    assert_eq!((one.rank_1vs1, one.rank_2vs2, one.free_2vs2), (1, 0, 0));
}

/// Another title's searchers are not counted on this title's panel.
#[test]
fn the_quick_match_numbers_leave_out_other_titles() {
    let mut w = world_kv();
    let a = seated_kv(&mut w, 1, 100);
    w.apply(Command::QuickMatch {
        conn: a,
        criteria: criteria(10),
    });
    let other = ConnId(9);
    w.apply(Command::Connected {
        conn: other,
        title: pes_proto::Title::Pes6,
    });
    assert_eq!(
        quick_numbers(&mut w, other),
        pes_world::command::QuickMatchNumbers::default()
    );
    assert_eq!(quick_numbers(&mut w, a).rank_1vs1, 1);
}
