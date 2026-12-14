//! Notices between room members, and who hears that a player entered a match.
//!
//! PES 2013 waits, before a match, until it has heard a notice from every
//! other member of its room, and until every member has seen the others
//! enter. Both are relays through the World.

use pes_world::command::{Effect, Message};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Participation, Profile, RelayPolicy};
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

fn two_in_a_room() -> (World, ConnId, ConnId, ConnId) {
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
    (w, a, b, c)
}

#[test]
fn a_notice_reaches_the_named_room_member_and_nobody_else() {
    let (mut w, a, b, c) = two_in_a_room();
    let out = w.apply(Command::SendNotice {
        conn: a,
        to: vec![ProfileId(2), ProfileId(3)],
        data: "1".into(),
        channel: Default::default(),
    });
    assert_eq!(
        messages_to(&out, b),
        vec![Message::NoticeReceived {
            from: ProfileId(1),
            data: "1".into(),
            channel: Default::default()
        }]
    );
    assert!(
        messages_to(&out, c).is_empty(),
        "player 3 is not in the room"
    );
    assert!(messages_to(&out, a).is_empty(), "no echo to the sender");
}

/// Paired quick match players exchange notices while both still hold only a
/// reservation, before either has accepted and entered the room.
#[test]
fn a_notice_reaches_a_paired_quick_match_player_before_either_enters() {
    let mut w = world();
    let (a, b, c) = (seated(&mut w, 1), seated(&mut w, 2), seated(&mut w, 3));
    let criteria = pes_world::model::QuickMatchCriteria {
        minutes: 10,
        similar_rating: false,
        chat: true,
        mode: 0,
        unranked: false,
    };
    w.apply(Command::QuickMatch { conn: a, criteria });
    w.apply(Command::QuickMatch { conn: b, criteria });
    let out = w.apply(Command::SendNotice {
        conn: b,
        to: vec![ProfileId(1), ProfileId(3)],
        data: "2".into(),
        channel: Default::default(),
    });
    assert_eq!(
        messages_to(&out, a),
        vec![Message::NoticeReceived {
            from: ProfileId(2),
            data: "2".into(),
            channel: Default::default()
        }]
    );
    assert!(
        messages_to(&out, c).is_empty(),
        "player 3 is not paired with them"
    );
    assert!(messages_to(&out, b).is_empty(), "no echo to the sender");
}

#[test]
fn entering_the_match_is_told_to_the_whole_room() {
    let (mut w, a, b, _) = two_in_a_room();
    let out = w.apply(Command::SetParticipation {
        conn: a,
        participation: Participation::Playing,
    });
    let to_b = messages_to(&out, b);
    let Some(Message::PeerAddresses { peers, .. }) = to_b.first() else {
        panic!("the other member heard nothing: {to_b:?}");
    };
    let entered: Vec<_> = peers
        .iter()
        .filter(|p| p.participant_slot.is_some())
        .map(|p| p.profile)
        .collect();
    assert_eq!(entered, vec![ProfileId(1)]);
}

mod match_result {
    use super::*;
    use pes_world::command::{MatchEndReason, MatchReport};
    use pes_world::model::{Period, Side};

    fn report(w: &mut World, conn: ConnId, report: MatchReport) -> Outcome {
        w.apply(Command::ReportMatch {
            conn,
            report,
            at: 1_700_000_000,
        })
    }

    fn results_to(outcome: &Outcome, conn: ConnId) -> Vec<(Option<Side>, MatchEndReason)> {
        messages_to(outcome, conn)
            .into_iter()
            .filter_map(|m| match m {
                Message::MatchResult { winner, reason, .. } => Some((winner, reason)),
                _ => None,
            })
            .collect()
    }

    /// The host reports sides, goals and the end; both players are told who won.
    #[test]
    fn a_played_match_ends_with_the_score_deciding_for_both_players() {
        let (mut w, a, b, _) = two_in_a_room();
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
        report(&mut w, a, MatchReport::Goal { side: Side::Away });
        report(&mut w, a, MatchReport::Period(Period::SecondHalf));
        report(&mut w, a, MatchReport::Goal { side: Side::Away });
        report(&mut w, a, MatchReport::Goal { side: Side::Home });
        let end = report(
            &mut w,
            a,
            MatchReport::Ended {
                reason: MatchEndReason::Normal,
            },
        );
        for conn in [a, b] {
            assert_eq!(
                results_to(&end, conn),
                vec![(Some(Side::Away), MatchEndReason::Normal)]
            );
        }
        // A second end report, from either player, sends nothing more.
        let again = report(
            &mut w,
            b,
            MatchReport::Ended {
                reason: MatchEndReason::Normal,
            },
        );
        assert!(results_to(&again, a).is_empty());
    }

    #[test]
    fn a_draw_has_no_winner() {
        let (mut w, a, b, _) = two_in_a_room();
        report(
            &mut w,
            a,
            MatchReport::Sides {
                home: Some(ProfileId(1)),
                away: Some(ProfileId(2)),
                extras: Vec::new(),
            },
        );
        let end = report(
            &mut w,
            a,
            MatchReport::Ended {
                reason: MatchEndReason::Normal,
            },
        );
        assert_eq!(results_to(&end, b), vec![(None, MatchEndReason::Normal)]);
    }

    /// Giving up hands the other side the win, and the opponent is told first.
    #[test]
    fn giving_up_awards_the_opponent() {
        let (mut w, a, b, _) = two_in_a_room();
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
        let to_a = messages_to(&out, a);
        assert_eq!(to_a.first(), Some(&Message::OpponentGaveUp));
        assert_eq!(
            results_to(&out, a),
            vec![(Some(Side::Home), MatchEndReason::GaveUp)]
        );
        assert!(!messages_to(&out, b).contains(&Message::OpponentGaveUp));
    }
}

/// Leaving a room tells the leaver and the rest of the lobby the room's new
/// occupancy; a PES 2013 client that left was shown its old room still full.
#[test]
fn leaving_a_room_updates_everyone_s_room_list() {
    let (mut w, _a, b, c) = two_in_a_room();
    let out = w.apply(Command::LeaveRoom { conn: b });
    for conn in [b, c] {
        let updated = messages_to(&out, conn).into_iter().find_map(|m| match m {
            Message::RoomUpdated(d) => Some(d.occupants.len()),
            _ => None,
        });
        assert_eq!(
            updated,
            Some(1),
            "conn {conn:?} was not told the room has one occupant"
        );
    }
}

/// When the last player leaves, the room closes and the lobby is told, as an
/// update with nobody in it.
#[test]
fn the_last_player_leaving_closes_the_room_for_the_lobby() {
    let (mut w, a, b, c) = two_in_a_room();
    w.apply(Command::LeaveRoom { conn: b });
    let out = w.apply(Command::LeaveRoom { conn: a });
    for conn in [a, b, c] {
        let updated = messages_to(&out, conn).into_iter().find_map(|m| match m {
            Message::RoomUpdated(d) => Some(d.occupants.len()),
            _ => None,
        });
        assert_eq!(
            updated,
            Some(0),
            "conn {conn:?} was not told the room closed"
        );
    }
}

/// Leaving the lobby and coming back is allowed; a PES 2013 player who backed
/// out to the lobby list and re-entered was refused as still being in it.
#[test]
fn a_player_who_left_the_lobby_can_join_it_again() {
    let (mut w, _a, b, _c) = two_in_a_room();
    w.apply(Command::LeaveLobby { conn: b });
    let out = w.apply(Command::JoinLobby {
        conn: b,
        lobby: LobbyId(1),
    });
    assert!(
        messages_to(&out, b)
            .iter()
            .any(|m| matches!(m, Message::LobbyJoined { .. })),
        "{out:?}"
    );
}

/// PES 2013's Ranking Match searches from a menu, never having joined a
/// lobby; the searcher is placed in its title's lobby rather than refused.
#[test]
fn a_ranking_match_search_from_the_menu_is_placed_in_a_lobby() {
    let mut w = world();
    let conn = ConnId(40);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes2013,
    });
    w.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(40),
            display_name: Name::new("u"),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(ProfileId(40), UserId(40), Name::new("p40"))],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(40),
    });
    let out = w.apply(Command::QuickMatch {
        conn,
        criteria: pes_world::model::QuickMatchCriteria {
            minutes: 10,
            similar_rating: false,
            chat: true,
            mode: 0,
            unranked: false,
        },
    });
    assert!(
        messages_to(&out, conn).contains(&Message::QuickMatchSearching),
        "{out:?}"
    );
}
