//! Co-op: groups gathered and paired, the notice barrier, and co-op rooms.
//!
//! The rules tested are the ones `docs/pes2021-coop.md` reads out of the PES
//! 2021 client, and the chosen ones `pes_world::coop` names.

use pes_world::command::{Effect, Event, MatchEndReason, MatchReport, Message};
use pes_world::coop::{CoopCommand, CoopEntry, CoopMessage, CoopRoomId, GuestKind};
use pes_world::ids::{ConnId, LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy, Side};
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

/// A player logged in with its profile selected, in no lobby: the co-op menus
/// never enter one.
fn player(w: &mut World, n: u32) -> ConnId {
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

fn coop(w: &mut World, command: CoopCommand) -> Outcome {
    w.apply(Command::Coop(command))
}

fn to(out: &Outcome, conn: ConnId) -> Vec<CoopMessage> {
    out.effects
        .iter()
        .filter_map(|e| match e {
            Effect::Send {
                conn: c,
                message: Message::Coop(m),
            } if *c == conn => Some(m.clone()),
            Effect::Broadcast {
                conns,
                message: Message::Coop(m),
            } if conns.contains(&conn) => Some(m.clone()),
            _ => None,
        })
        .collect()
}

fn with_guest(n: u32) -> Vec<CoopEntry> {
    vec![
        CoopEntry::player(ProfileId(n as i32)),
        CoopEntry {
            profile: ProfileId(n as i32),
            guest: GuestKind::Guest,
            name: Name::new("sofa"),
        },
    ]
}

#[test]
fn two_players_each_with_a_guest_are_paired_as_two_groups() {
    let mut w = world();
    let (a, b) = (player(&mut w, 1), player(&mut w, 2));
    let first = coop(
        &mut w,
        CoopCommand::Search {
            conn: a,
            entries: with_guest(1),
            team: Some(7),
        },
    );
    assert!(to(&first, a).is_empty(), "nobody to pair with yet");
    let out = coop(
        &mut w,
        CoopCommand::Search {
            conn: b,
            entries: with_guest(2),
            team: None,
        },
    );

    for conn in [a, b] {
        let got = to(&out, conn);
        let [CoopMessage::Matched { host, groups, .. }] = got.as_slice() else {
            panic!("{got:?}")
        };
        assert_eq!(*host, ProfileId(1), "the group that waited longer hosts");
        assert_eq!(groups.len(), 2);
        assert_eq!((groups[0].side, groups[1].side), (Side::Home, Side::Away));
        assert_eq!(groups[0].team, Some(7));
        for g in groups {
            assert_eq!(g.members.len(), 2, "a guest is an entry of its own");
            assert_eq!(g.members[1].entry.guest, GuestKind::Guest);
            assert_eq!(
                g.members[1].entry.profile, g.members[0].entry.profile,
                "a guest carries its host's pid"
            );
            assert_eq!(g.members[1].name.as_str(), "sofa");
        }
    }
}

#[test]
fn a_one_against_two_is_not_paired() {
    let mut w = world();
    let (a, b) = (player(&mut w, 1), player(&mut w, 2));
    coop(
        &mut w,
        CoopCommand::Search {
            conn: a,
            entries: vec![CoopEntry::player(ProfileId(1))],
            team: None,
        },
    );
    let out = coop(
        &mut w,
        CoopCommand::Search {
            conn: b,
            entries: with_guest(2),
            team: None,
        },
    );
    assert!(to(&out, b).is_empty());
}

/// Four players alone: gathered two by two, each group's leader searches, and
/// the two groups meet. The relay verdict then waits for all four.
fn four_paired(w: &mut World) -> [ConnId; 4] {
    let c = [player(w, 1), player(w, 2), player(w, 3), player(w, 4)];
    coop(w, CoopCommand::GroupSearch { conn: c[0] });
    let formed = coop(w, CoopCommand::GroupSearch { conn: c[1] });
    for conn in [c[0], c[1]] {
        let got = to(&formed, conn);
        let [CoopMessage::GroupFormed(g)] = got.as_slice() else {
            panic!("{got:?}")
        };
        assert_eq!(g.leader, ProfileId(1));
        assert_eq!(g.members.len(), 2);
    }
    coop(w, CoopCommand::GroupSearch { conn: c[2] });
    coop(w, CoopCommand::GroupSearch { conn: c[3] });

    // Only the leader searches. The member's wait for a pairing has no
    // timer, so it is told its search failed rather than left waiting.
    let refused = coop(
        w,
        CoopCommand::Search {
            conn: c[1],
            entries: vec![],
            team: None,
        },
    );
    assert_eq!(to(&refused, c[1]), vec![CoopMessage::SearchEnded]);

    let both = |n: i32| {
        vec![
            CoopEntry::player(ProfileId(n)),
            CoopEntry::player(ProfileId(n + 1)),
        ]
    };
    coop(
        w,
        CoopCommand::Search {
            conn: c[0],
            entries: both(1),
            team: None,
        },
    );
    let out = coop(
        w,
        CoopCommand::Search {
            conn: c[2],
            entries: both(3),
            team: None,
        },
    );
    for conn in c {
        assert!(
            matches!(to(&out, conn).as_slice(), [CoopMessage::Matched { .. }]),
            "{conn:?}"
        );
    }
    c
}

#[test]
fn the_verdict_waits_for_every_player_of_both_groups() {
    let mut w = world();
    let c = four_paired(&mut w);
    for (i, conn) in c.iter().enumerate() {
        let out = w.apply(Command::ReportMatchCheck {
            conn: *conn,
            ok: true,
        });
        let verdicts = out
            .effects
            .iter()
            .filter(|e| matches!(e, Effect::Broadcast { message: Message::MatchCheckVerdict { ok: true }, conns } if conns.len() == 4))
            .count();
        assert_eq!(verdicts, usize::from(i == 3), "report {i}");
    }
}

#[test]
fn a_relayed_address_reaches_every_other_player_of_the_paired_match() {
    let mut w = world();
    let c = four_paired(&mut w);
    let out = w.apply(Command::SendTurnAddress {
        conn: c[0],
        address: "AAEC".into(),
        size: 3,
    });
    let got: Vec<&Vec<ConnId>> = out
        .effects
        .iter()
        .filter_map(|e| match e {
            Effect::Broadcast {
                message: Message::TurnAddressReceived { address, size: 3 },
                conns,
            } if address == "AAEC" => Some(conns),
            _ => None,
        })
        .collect();
    assert_eq!(got.len(), 1);
    let mut conns = got[0].clone();
    conns.sort_by_key(|c| c.0);
    assert_eq!(conns, vec![c[1], c[2], c[3]], "everyone but the sender");

    // A player in no match room has nobody to tell.
    let lone = player(&mut w, 9);
    let out = w.apply(Command::SendTurnAddress {
        conn: lone,
        address: "AAEC".into(),
        size: 3,
    });
    assert!(out.effects.is_empty());
}

#[test]
fn every_player_of_a_paired_match_may_report_it() {
    let mut w = world();
    let c = four_paired(&mut w);
    for conn in c {
        w.apply(Command::AcceptQuickMatch { conn });
    }
    let at = 1_790_000_000;
    w.apply(Command::ReportMatch {
        conn: c[0],
        report: MatchReport::Sides {
            home: Some(ProfileId(1)),
            away: Some(ProfileId(3)),
            extras: Vec::new(),
        },
        at,
    });
    let out = w.apply(Command::ReportMatch {
        conn: c[3],
        report: MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
        at,
    });
    let told = out
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Broadcast {
                conns,
                message: Message::MatchResult { .. },
            } => Some(conns.len()),
            _ => None,
        })
        .expect("a result, from a player who leads no side");
    assert_eq!(told, 4);
}

#[test]
fn a_notice_reaches_its_sender_with_no_room_or_group() {
    let mut w = world();
    let a = player(&mut w, 1);
    let out = coop(
        &mut w,
        CoopCommand::Notice {
            conn: a,
            to: vec![ProfileId(1)],
            data: "1,".into(),
        },
    );
    assert_eq!(
        to(&out, a),
        vec![CoopMessage::Notice {
            from: ProfileId(1),
            data: "1,".into()
        }]
    );
}

#[test]
fn a_notice_reaches_the_group_and_nobody_outside_it() {
    let mut w = world();
    let (a, b, stranger) = (player(&mut w, 1), player(&mut w, 2), player(&mut w, 3));
    coop(&mut w, CoopCommand::GroupSearch { conn: a });
    coop(&mut w, CoopCommand::GroupSearch { conn: b });
    let out = coop(
        &mut w,
        CoopCommand::Notice {
            conn: a,
            to: vec![ProfileId(1), ProfileId(2), ProfileId(3)],
            data: "x".into(),
        },
    );
    assert_eq!(to(&out, a).len(), 1);
    assert_eq!(to(&out, b).len(), 1);
    assert!(to(&out, stranger).is_empty());
}

#[test]
fn a_member_leaving_ends_the_rest_of_its_groups_search() {
    let mut w = world();
    let (a, b) = (player(&mut w, 1), player(&mut w, 2));
    coop(&mut w, CoopCommand::GroupSearch { conn: a });
    coop(&mut w, CoopCommand::GroupSearch { conn: b });
    let out = w.apply(Command::Disconnected { conn: b });
    assert_eq!(to(&out, a), vec![CoopMessage::SearchEnded]);
    // And the leader searches afresh, alone.
    let again = coop(
        &mut w,
        CoopCommand::Search {
            conn: a,
            entries: with_guest(1),
            team: None,
        },
    );
    assert!(to(&again, a).is_empty());
}

fn members(m: &CoopMessage) -> Vec<(i32, u8, bool)> {
    match m {
        CoopMessage::RoomMembers { room, .. } | CoopMessage::RoomEntered { room, .. } => room
            .entries
            .iter()
            .map(|e| (e.profile.0, e.index, e.ready))
            .collect(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_co_op_room_pushes_its_whole_list_and_sends_its_chosen_players_to_matching() {
    let mut w = world();
    let (owner, joiner) = (player(&mut w, 1), player(&mut w, 2));
    let created = coop(
        &mut w,
        CoopCommand::CreateRoom {
            conn: owner,
            name: "room".into(),
            password: Some("pw".into()),
            basic: vec![],
            matching: vec![],
        },
    );
    let got = to(&created, owner);
    let [CoopMessage::RoomEntered {
        room,
        created: true,
    }] = got.as_slice()
    else {
        panic!("{got:?}")
    };
    let id = room.id;
    assert_eq!(id, CoopRoomId(1));

    let wrong = coop(
        &mut w,
        CoopCommand::JoinRoom {
            conn: joiner,
            room: id,
            password: None,
        },
    );
    assert!(matches!(
        to(&wrong, joiner).as_slice(),
        [CoopMessage::Refused { .. }]
    ));
    let joined = coop(
        &mut w,
        CoopCommand::JoinRoom {
            conn: joiner,
            room: id,
            password: Some("pw".into()),
        },
    );
    assert_eq!(
        members(&to(&joined, joiner)[0]),
        vec![(1, 0, false), (2, 1, false)]
    );
    assert_eq!(
        members(&to(&joined, owner)[0]),
        vec![(1, 0, false), (2, 1, false)],
        "the owner gets the whole list"
    );

    let ready = coop(
        &mut w,
        CoopCommand::SetReady {
            conn: joiner,
            ready: true,
        },
    );
    for conn in [owner, joiner] {
        assert_eq!(
            members(&to(&ready, conn)[0]),
            vec![(1, 0, false), (2, 1, true)],
            "whole list, not the change"
        );
    }
    let guests = coop(
        &mut w,
        CoopCommand::SetRoomGuests {
            conn: owner,
            guests: vec![(Name::new("g"), GuestKind::Guest)],
        },
    );
    assert_eq!(
        members(&to(&guests, joiner)[0]),
        vec![(1, 0, false), (1, 2, false), (2, 1, true)]
    );

    let full = player(&mut w, 3);
    let refused = coop(
        &mut w,
        CoopCommand::JoinRoom {
            conn: full,
            room: id,
            password: Some("pw".into()),
        },
    );
    assert!(
        matches!(to(&refused, full).as_slice(), [CoopMessage::Refused { .. }]),
        "three entries fill a room"
    );

    let sent = coop(
        &mut w,
        CoopCommand::RoomToMatching {
            conn: owner,
            players: vec![ProfileId(2)],
        },
    );
    for conn in [owner, joiner] {
        assert_eq!(
            to(&sent, conn),
            vec![CoopMessage::RoomToMatching {
                indices: vec![0, 1, 2]
            }]
        );
    }
    // The room became a group led by its owner, which searches next.
    let other = [player(&mut w, 4), player(&mut w, 5)];
    coop(&mut w, CoopCommand::GroupSearch { conn: other[0] });
    coop(&mut w, CoopCommand::GroupSearch { conn: other[1] });
    let three = |n: i32| {
        vec![
            CoopEntry::player(ProfileId(n)),
            CoopEntry::player(ProfileId(n + 1)),
            CoopEntry {
                profile: ProfileId(n),
                guest: GuestKind::Guest,
                name: Name::new("g"),
            },
        ]
    };
    coop(
        &mut w,
        CoopCommand::Search {
            conn: other[0],
            entries: three(4),
            team: None,
        },
    );
    let out = coop(
        &mut w,
        CoopCommand::Search {
            conn: owner,
            entries: three(1),
            team: None,
        },
    );
    assert!(matches!(
        to(&out, joiner).as_slice(),
        [CoopMessage::Matched { .. }]
    ));
}

#[test]
fn the_owner_leaving_breaks_the_room_up() {
    let mut w = world();
    let (owner, joiner) = (player(&mut w, 1), player(&mut w, 2));
    coop(
        &mut w,
        CoopCommand::CreateRoom {
            conn: owner,
            name: "r".into(),
            password: None,
            basic: vec![],
            matching: vec![],
        },
    );
    coop(
        &mut w,
        CoopCommand::JoinRoom {
            conn: joiner,
            room: CoopRoomId(1),
            password: None,
        },
    );
    let out = coop(&mut w, CoopCommand::LeaveRoom { conn: owner });
    assert_eq!(to(&out, joiner), vec![CoopMessage::RoomBrokenUp]);
    let listed = coop(&mut w, CoopCommand::ListRooms { conn: joiner });
    assert_eq!(to(&listed, joiner), vec![CoopMessage::RoomList(vec![])]);
}

/// A player outside a room is answered its options by id, which the client
/// asks for before it joins; an unknown id is still refused.
#[test]
fn a_rooms_options_are_answered_by_id_before_joining() {
    let mut w = world();
    let (owner, outsider) = (player(&mut w, 1), player(&mut w, 2));
    coop(
        &mut w,
        CoopCommand::CreateRoom {
            conn: owner,
            name: "r".into(),
            password: None,
            basic: vec![],
            matching: vec![],
        },
    );
    let out = coop(
        &mut w,
        CoopCommand::GetRoomOptions {
            conn: outsider,
            room: Some(CoopRoomId(1)),
        },
    );
    assert!(
        matches!(
            to(&out, outsider).as_slice(),
            [CoopMessage::RoomOptions { reply: true, .. }]
        ),
        "{out:?}"
    );
    let out = coop(
        &mut w,
        CoopCommand::GetRoomOptions {
            conn: outsider,
            room: Some(CoopRoomId(9)),
        },
    );
    assert!(
        matches!(to(&out, outsider).as_slice(), [CoopMessage::Refused { .. }]),
        "{out:?}"
    );
}

/// The co-op main menu says whether the asker leads a clan.
#[test]
fn the_main_menu_says_whether_the_asker_leads_a_clan() {
    let mut w = world();
    let (leader, other) = (player(&mut w, 1), player(&mut w, 2));
    w.apply(Command::CreateGroup {
        conn: leader,
        name: "Clan".into(),
    });
    let out = coop(&mut w, CoopCommand::MainMenu { conn: leader });
    assert_eq!(
        to(&out, leader),
        vec![CoopMessage::MainMenu { owns_clan: true }]
    );
    let out = coop(&mut w, CoopCommand::MainMenu { conn: other });
    assert_eq!(
        to(&out, other),
        vec![CoopMessage::MainMenu { owns_clan: false }]
    );
}

/// A group search from a player still in a group (its notice barrier failed,
/// and the client searches again without a cancel) leaves the old group, whose
/// other member is told, and searches afresh.
#[test]
fn searching_for_a_group_again_leaves_the_old_one() {
    let mut w = world();
    let (a, b, c) = (player(&mut w, 1), player(&mut w, 2), player(&mut w, 3));
    coop(&mut w, CoopCommand::GroupSearch { conn: a });
    coop(&mut w, CoopCommand::GroupSearch { conn: b });
    let out = coop(&mut w, CoopCommand::GroupSearch { conn: a });
    assert_eq!(to(&out, b), vec![CoopMessage::SearchEnded]);
    let formed = coop(&mut w, CoopCommand::GroupSearch { conn: c });
    assert!(matches!(
        to(&formed, a).as_slice(),
        [CoopMessage::GroupFormed(_)]
    ));
}

/// Two players gathered into a group, the way group matching does it.
fn pair_group(w: &mut World) -> [ConnId; 2] {
    let c = [player(w, 1), player(w, 2)];
    coop(w, CoopCommand::GroupSearch { conn: c[0] });
    coop(w, CoopCommand::GroupSearch { conn: c[1] });
    c
}

fn vscom(conn: ConnId, my_team: Option<u32>, vs_team: Option<u32>) -> CoopCommand {
    CoopCommand::VsCom {
        conn,
        entries: vec![
            CoopEntry::player(ProfileId(1)),
            CoopEntry::player(ProfileId(2)),
        ],
        level_min: 2,
        level_max: 4,
        my_team,
        vs_team,
    }
}

#[test]
fn a_group_that_asks_for_the_com_is_told_so_at_once() {
    let mut w = world();
    let c = pair_group(&mut w);
    let out = coop(&mut w, vscom(c[0], Some(9), None));
    for conn in c {
        let got = to(&out, conn);
        let [CoopMessage::VsComMatched {
            host, group, com, ..
        }] = got.as_slice()
        else {
            panic!("{got:?}")
        };
        assert_eq!(*host, ProfileId(1), "the group's leader hosts");
        assert_eq!(group.members.len(), 2);
        assert_eq!((group.side, group.team), (Side::Home, Some(9)));
        assert_eq!(
            (com.level, com.team),
            (2, None),
            "the lower end of the range asked for"
        );
    }
}

#[test]
fn only_the_leader_of_a_group_may_ask_for_the_com() {
    let mut w = world();
    let c = pair_group(&mut w);
    let member = coop(&mut w, vscom(c[1], None, None));
    assert!(member.effects.is_empty(), "a member's request is ignored");
    let alone = player(&mut w, 3);
    let none = coop(&mut w, vscom(alone, None, None));
    assert!(
        none.effects.is_empty(),
        "a player with no group has nobody to play with"
    );
    // The group is still there for its leader.
    let out = coop(&mut w, vscom(c[0], None, Some(5)));
    assert!(
        matches!(to(&out, c[1]).as_slice(), [CoopMessage::VsComMatched { com, .. }] if com.team == Some(5))
    );
}

#[test]
fn a_com_match_is_a_room_of_the_group_alone_and_asks_the_verdict_of_both() {
    let mut w = world();
    let c = pair_group(&mut w);
    coop(&mut w, vscom(c[0], None, None));
    let first = w.apply(Command::ReportMatchCheck {
        conn: c[0],
        ok: true,
    });
    assert!(!first.effects.iter().any(|e| matches!(
        e,
        Effect::Broadcast {
            message: Message::MatchCheckVerdict { .. },
            ..
        }
    )));
    let second = w.apply(Command::ReportMatchCheck {
        conn: c[1],
        ok: true,
    });
    let told = second.effects.iter().find_map(|e| match e {
        Effect::Broadcast {
            conns,
            message: Message::MatchCheckVerdict { ok: true },
        } => Some(conns.len()),
        _ => None,
    });
    assert_eq!(told, Some(2));
}

/// A co-op vs COM match up to kickoff: the leader's sides, as the host
/// reports them (OBSERVED: `envlist` with both players on `HOME`, the leader
/// alone marked), and the first half.
fn com_match_kicked_off(w: &mut World) -> [ConnId; 2] {
    let c = pair_group(w);
    coop(w, vscom(c[0], None, None));
    for conn in c {
        w.apply(Command::AcceptQuickMatch { conn });
    }
    let at = 1_790_000_000;
    w.apply(Command::ReportMatch {
        conn: c[0],
        report: MatchReport::Sides {
            home: Some(ProfileId(1)),
            away: None,
            extras: Vec::new(),
        },
        at,
    });
    w.apply(Command::ReportMatch {
        conn: c[0],
        report: MatchReport::Period(pes_world::model::Period::FirstHalf),
        at,
    });
    c
}

fn completed(out: &Outcome) -> Option<pes_world::records::MatchRecord> {
    out.events.iter().find_map(|e| match e {
        Event::MatchCompleted { record, .. } => record.as_deref().cloned(),
        _ => None,
    })
}

#[test]
fn a_com_match_counts_for_every_player_of_the_group_and_moves_no_rating() {
    let mut w = world();
    let c = com_match_kicked_off(&mut w);
    let at = 1_790_000_000;
    w.apply(Command::ReportMatch {
        conn: c[0],
        report: MatchReport::Goal { side: Side::Home },
        at,
    });
    let out = w.apply(Command::ReportMatch {
        conn: c[1],
        report: MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
        at,
    });
    let result = out.effects.iter().find_map(|e| match e {
        Effect::Broadcast {
            conns,
            message: Message::MatchResult { lines, .. },
        } => Some((conns.len(), lines.len())),
        _ => None,
    });
    assert_eq!(
        result,
        Some((2, 0)),
        "both are told, and no rating line is written"
    );
    let record = completed(&out).expect("recorded");
    assert_eq!(record.away.profile, pes_world::records::COM);
    assert_eq!(
        record.extras,
        vec![(ProfileId(2), Side::Home)],
        "the member the reports never name"
    );
    assert_eq!(
        record.coop,
        Some(pes_world::records::CoopMatch {
            vs_com: true,
            left: vec![]
        })
    );
    assert!(!record.ranked);
    for p in [1, 2] {
        let s = w.records_mut().stats(ProfileId(p));
        assert_eq!(
            (s.coop_vscom, s.coop_online, s.coop_walkouts),
            (1, 0, 0),
            "player {p}"
        );
        assert_eq!(s.coop_points, 15, "a match and a win");
        assert_eq!((s.played, s.rating), (0, 0), "nothing one-player moves");
        assert_eq!(w.records_mut().history(ProfileId(p)).len(), 1);
    }
    assert_eq!(
        w.records_mut().stats(pes_world::records::COM),
        Default::default(),
        "the COM is nobody"
    );
}

#[test]
fn a_player_who_stops_playing_leaves_and_the_match_goes_on_for_the_other() {
    let mut w = world();
    let c = com_match_kicked_off(&mut w);
    let at = 1_790_000_000;
    // OBSERVED: the idle player's client reports `NO_OPERATION` alone.
    let left = w.apply(Command::ReportMatch {
        conn: c[1],
        report: MatchReport::Ended {
            reason: MatchEndReason::Abnormal,
        },
        at,
    });
    let pushed: Vec<ConnId> = left
        .effects
        .iter()
        .filter_map(|e| match e {
            Effect::Send {
                conn,
                message: Message::MatchResult { .. },
            } => Some(*conn),
            _ => None,
        })
        .collect();
    assert_eq!(pushed, vec![c[1]], "the leaver alone is told");
    assert!(!left.effects.iter().any(|e| matches!(
        e,
        Effect::Broadcast {
            message: Message::MatchResult { .. },
            ..
        }
    )));
    assert!(completed(&left).is_none(), "the match is not over");

    let out = w.apply(Command::ReportMatch {
        conn: c[0],
        report: MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
        at,
    });
    let record = completed(&out).expect("recorded at the end");
    assert_eq!(
        record.coop.as_ref().map(|m| m.left.clone()),
        Some(vec![ProfileId(2)])
    );
    let stayed = w.records_mut().stats(ProfileId(1));
    assert_eq!(
        (stayed.coop_vscom, stayed.coop_walkouts, stayed.coop_points),
        (1, 0, 10)
    );
    let walked = w.records_mut().stats(ProfileId(2));
    assert_eq!(
        (walked.coop_vscom, walked.coop_walkouts, walked.coop_points),
        (0, 1, 0)
    );
    assert_eq!(walked.coop_manner(), 0, "one walk-out in one match");
}

#[test]
fn the_last_player_to_end_a_com_match_abnormally_ends_it_and_nobody_is_credited() {
    let mut w = world();
    let c = com_match_kicked_off(&mut w);
    let at = 1_790_000_000;
    w.apply(Command::ReportMatch {
        conn: c[1],
        report: MatchReport::Ended {
            reason: MatchEndReason::Abnormal,
        },
        at,
    });
    let out = w.apply(Command::ReportMatch {
        conn: c[0],
        report: MatchReport::Ended {
            reason: MatchEndReason::Abnormal,
        },
        at,
    });
    assert!(out.effects.iter().any(|e| matches!(
        e,
        Effect::Broadcast {
            message: Message::MatchResult { .. },
            ..
        }
    )));
    let record = completed(&out).expect("kept as a no contest");
    assert!(record.is_no_contest());
    assert_eq!(w.records_mut().stats(ProfileId(1)).coop_matches(), 0);
    assert_eq!(w.records_mut().stats(ProfileId(2)).coop_walkouts, 1);
}

#[test]
fn a_match_between_two_groups_counts_online_for_all_four() {
    let mut w = world();
    let c = four_paired(&mut w);
    for conn in c {
        w.apply(Command::AcceptQuickMatch { conn });
    }
    let at = 1_790_000_000;
    w.apply(Command::ReportMatch {
        conn: c[0],
        report: MatchReport::Sides {
            home: Some(ProfileId(1)),
            away: Some(ProfileId(3)),
            extras: Vec::new(),
        },
        at,
    });
    w.apply(Command::ReportMatch {
        conn: c[0],
        report: MatchReport::Period(pes_world::model::Period::FirstHalf),
        at,
    });
    w.apply(Command::ReportMatch {
        conn: c[2],
        report: MatchReport::Goal { side: Side::Away },
        at,
    });
    let out = w.apply(Command::ReportMatch {
        conn: c[3],
        report: MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
        at,
    });
    let record = completed(&out).expect("recorded");
    assert!(!record.ranked, "co-op moves no one-player rating");
    let mut extras = record.extras.clone();
    extras.sort_by_key(|(p, _)| p.0);
    assert_eq!(
        extras,
        vec![(ProfileId(2), Side::Home), (ProfileId(4), Side::Away)]
    );
    let points: Vec<(u32, u32)> = (1..=4)
        .map(|p| w.records_mut().stats(ProfileId(p)))
        .map(|s| (s.coop_online, s.coop_points))
        .collect();
    assert_eq!(
        points,
        vec![(1, 10), (1, 10), (1, 15), (1, 15)],
        "the away group won"
    );
    // The results list of a teammate who was not a captain holds the match,
    // and names everyone on both sides.
    let out = w.apply(Command::GetPlayerRecord {
        conn: c[1],
        profile: ProfileId(2),
        view: pes_world::records::RecordView::MatchResults,
    });
    let listed = out
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::PlayerRecord(r),
                ..
            } => Some(r.clone()),
            _ => None,
        })
        .expect("a record");
    assert_eq!(listed.matches.len(), 1);
    let mut names = listed.names.clone();
    names.sort();
    assert_eq!(
        names.iter().map(|(p, _)| p.0).collect::<Vec<_>>(),
        vec![2, 4]
    );
    assert!(names.iter().all(|(_, n)| !n.is_empty()), "{names:?}");
}

/// After a COM match the level screen lists both players with the match's
/// points and their totals before and after, and the COM as a line of its
/// own; before any co-op match it lists nobody.
#[test]
fn the_level_result_is_the_last_co_op_match() {
    let mut w = world();
    let c = com_match_kicked_off(&mut w);
    let empty = coop(&mut w, CoopCommand::LevelResult { conn: c[0] });
    assert_eq!(to(&empty, c[0]), vec![CoopMessage::LevelResult(Vec::new())]);
    let at = 1_790_000_000;
    w.apply(Command::ReportMatch {
        conn: c[0],
        report: MatchReport::Goal { side: Side::Home },
        at,
    });
    w.apply(Command::ReportMatch {
        conn: c[1],
        report: MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
        at,
    });
    w.records_mut().restore_stats([(
        ProfileId(2),
        pes_world::records::PlayerStats {
            coop_vscom: 9,
            coop_points: 105,
            ..Default::default()
        },
    )]);

    let out = coop(&mut w, CoopCommand::LevelResult { conn: c[1] });
    let got = to(&out, c[1]);
    let [CoopMessage::LevelResult(lines)] = got.as_slice() else {
        panic!("{got:?}")
    };
    use pes_world::coop::CoopLevelStatus;
    let summary: Vec<_> = lines
        .iter()
        .map(|l| {
            (
                l.profile.0,
                l.status,
                l.points,
                l.before_points,
                l.after_points,
                l.before_level,
                l.after_level,
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (1, CoopLevelStatus::Finished, 15, 0, 15, 1, 1),
            (2, CoopLevelStatus::Finished, 15, 90, 105, 1, 2),
            (0, CoopLevelStatus::Com, 0, 0, 0, 0, 0),
        ],
        "player 2 crossed into level 2"
    );
}

/// A room limited to a level or a courtesy rating refuses a player outside
/// it, and the member lists carry each player's own level.
#[test]
fn a_room_limited_by_level_or_manner_refuses_who_is_outside_it() {
    use pes_world::command::Reject;
    use pes_world::coop::SettingValue;
    let mut w = world();
    let (owner, low, walker) = (player(&mut w, 1), player(&mut w, 2), player(&mut w, 3));
    w.records_mut().restore_stats([
        (
            ProfileId(1),
            pes_world::records::PlayerStats {
                coop_vscom: 100,
                coop_points: 1_200,
                ..Default::default()
            },
        ),
        (
            ProfileId(3),
            pes_world::records::PlayerStats {
                coop_vscom: 100,
                coop_points: 1_500,
                coop_walkouts: 50,
                ..Default::default()
            },
        ),
    ]);
    let text = |k: &str, v: &str| (k.to_string(), SettingValue::Text(v.to_string()));
    let created = coop(
        &mut w,
        CoopCommand::CreateRoom {
            conn: owner,
            name: "room".into(),
            password: None,
            basic: vec![
                text("is_same_level", "YES"),
                text("coop_level", "OVER_10"),
                text("is_same_manner", "YES"),
                text("coop_manner", "A"),
            ],
            matching: vec![],
        },
    );
    let got = to(&created, owner);
    let [CoopMessage::RoomEntered { room, .. }] = got.as_slice() else {
        panic!("{got:?}")
    };
    assert_eq!(room.entries[0].coop_level, 13);
    let id = room.id;
    let refused = |w: &mut World, conn| match to(
        &coop(
            w,
            CoopCommand::JoinRoom {
                conn,
                room: id,
                password: None,
            },
        ),
        conn,
    )
    .as_slice()
    {
        [CoopMessage::Refused { reason, .. }] => Some(*reason),
        _ => None,
    };
    assert_eq!(
        refused(&mut w, low),
        Some(Reject::CoopLevelNotMet),
        "level 1 is under 10"
    );
    assert_eq!(
        refused(&mut w, walker),
        Some(Reject::CoopMannerNotMet),
        "a walk-out in three is C"
    );

    // "Lv. 9 or below" as the client sends it: `UNDER_10` without
    // `is_same_level` (OBSERVED).
    let second = player(&mut w, 4);
    w.records_mut().restore_stats([(
        ProfileId(4),
        pes_world::records::PlayerStats {
            coop_vscom: 100,
            coop_points: 1_200,
            ..Default::default()
        },
    )]);
    let created = coop(
        &mut w,
        CoopCommand::CreateRoom {
            conn: low,
            name: "under".into(),
            password: None,
            basic: vec![text("is_same_level", "NO"), text("coop_level", "UNDER_10")],
            matching: vec![],
        },
    );
    let got = to(&created, low);
    let [CoopMessage::RoomEntered { room, .. }] = got.as_slice() else {
        panic!("{got:?}")
    };
    let id = room.id;
    let joined = to(
        &coop(
            &mut w,
            CoopCommand::JoinRoom {
                conn: second,
                room: id,
                password: None,
            },
        ),
        second,
    );
    assert!(
        matches!(
            joined.as_slice(),
            [CoopMessage::Refused {
                reason: Reject::CoopLevelNotMet,
                ..
            }]
        ),
        "level 12 is not 9 or below: {joined:?}"
    );
}

/// Two groups of two, kicked off: players 1 and 2 are home (1 leads), 3 and 4
/// away (3 leads).
fn four_kicked_off(w: &mut World) -> [ConnId; 4] {
    let c = four_paired(w);
    for conn in c {
        w.apply(Command::AcceptQuickMatch { conn });
    }
    let at = 1_790_000_000;
    w.apply(Command::ReportMatch {
        conn: c[0],
        report: MatchReport::Sides {
            home: Some(ProfileId(1)),
            away: Some(ProfileId(3)),
            extras: Vec::new(),
        },
        at,
    });
    w.apply(Command::ReportMatch {
        conn: c[0],
        report: MatchReport::Period(pes_world::model::Period::FirstHalf),
        at,
    });
    c
}

fn broadcast_result(out: &Outcome) -> Option<(Vec<ConnId>, Option<Side>, MatchEndReason)> {
    out.effects.iter().find_map(|e| match e {
        Effect::Broadcast {
            conns,
            message: Message::MatchResult { winner, reason, .. },
        } => Some((conns.clone(), *winner, *reason)),
        _ => None,
    })
}

#[test]
fn a_member_who_leads_nothing_giving_up_forfeits_its_whole_team() {
    let mut w = world();
    let c = four_kicked_off(&mut w);
    let out = w.apply(Command::ReportMatch {
        conn: c[1],
        report: MatchReport::GaveUp,
        at: 1_790_000_000,
    });
    let (told, winner, reason) = broadcast_result(&out).expect("the match is over");
    assert_eq!((winner, reason), (Some(Side::Away), MatchEndReason::GaveUp));
    assert_eq!(told.len(), 4, "everyone, the quitter included");
    let record = completed(&out).expect("recorded");
    assert_eq!(record.abandoned_by, Some(ProfileId(2)));
    assert_eq!(record.winner, Some(Side::Away));
}

#[test]
fn a_dropped_teammate_leaves_the_match_on_and_a_dropped_team_forfeits_it() {
    let mut w = world();
    let c = four_kicked_off(&mut w);
    let first = w.apply(Command::Disconnected { conn: c[1] });
    assert!(broadcast_result(&first).is_none());
    assert!(completed(&first).is_none());

    let out = w.apply(Command::Disconnected { conn: c[0] });
    let (told, winner, reason) = broadcast_result(&out).expect("the whole home team is gone");
    assert_eq!(
        (winner, reason),
        (Some(Side::Away), MatchEndReason::Forfeited)
    );
    assert!(told.contains(&c[2]) && told.contains(&c[3]));
    let record = completed(&out).expect("recorded");
    assert_eq!(record.winner, Some(Side::Away));
    // The first of the home team to drop is the one the result names; both
    // are counted as co-op walkouts.
    assert_eq!(record.abandoned_by, Some(ProfileId(2)));
    assert_eq!(
        record.coop.as_ref().map(|m| {
            let mut left = m.left.clone();
            left.sort_by_key(|p| p.0);
            left
        }),
        Some(vec![ProfileId(1), ProfileId(2)])
    );
}

/// A clan's room: the owner's clan is named in it, its members are marked as
/// clan members and the host is the owner, whoever else is in.
#[test]
fn a_clan_room_names_the_clan_and_marks_its_members_and_its_host() {
    use pes_world::command::{GroupRequestRef, Message as Msg};
    use pes_world::groups::GroupRequestKind;
    let mut w = world();
    let (owner, member, outsider) = (player(&mut w, 1), player(&mut w, 2), player(&mut w, 3));
    w.apply(Command::CreateGroup {
        conn: owner,
        name: "Tigers".into(),
    });
    w.apply(Command::ApplyToGroupLedBy {
        conn: member,
        leader: ProfileId(1),
        at: 1_700_000_000,
    });
    let answered = w.apply(Command::AnswerGroupRequests {
        conn: owner,
        requests: vec![GroupRequestRef {
            kind: GroupRequestKind::Application,
            profile: ProfileId(2),
        }],
        accept: true,
    });
    assert!(
        answered.effects.iter().any(|e| matches!(
            e,
            Effect::Send {
                message: Msg::GroupRequestsAnswered { accepted: true },
                ..
            }
        )),
        "the owner accepts the request from inside the game"
    );
    let created = coop(
        &mut w,
        CoopCommand::CreateRoom {
            conn: owner,
            name: "tigers".into(),
            password: None,
            basic: vec![],
            matching: vec![],
        },
    );
    let id = match to(&created, owner).as_slice() {
        [CoopMessage::RoomEntered { room, .. }] => room.id,
        other => panic!("{other:?}"),
    };
    for conn in [member, outsider] {
        coop(
            &mut w,
            CoopCommand::JoinRoom {
                conn,
                room: id,
                password: None,
            },
        );
    }
    let out = coop(
        &mut w,
        CoopCommand::ListRoomMembers {
            conn: owner,
            watch: false,
        },
    );
    let room = match to(&out, owner).as_slice() {
        [CoopMessage::RoomMembers { room, .. }] => room.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(room.clan_name, "Tigers");
    assert_eq!(room.owner, ProfileId(1));
    let seen: Vec<(i32, bool, bool)> = room
        .entries
        .iter()
        .map(|e| (e.profile.0, e.owner, e.clan_member))
        .collect();
    assert_eq!(
        seen,
        vec![(1, true, true), (2, false, true), (3, false, false)]
    );
}

#[test]
fn a_cancelling_player_is_told_its_search_is_cancelled_and_its_group_is_not() {
    let mut w = world();
    let (a, b) = (player(&mut w, 1), player(&mut w, 2));
    coop(&mut w, CoopCommand::GroupSearch { conn: a });
    coop(&mut w, CoopCommand::GroupSearch { conn: b });
    let out = coop(&mut w, CoopCommand::CancelSearch { conn: b });
    assert_eq!(to(&out, b), vec![CoopMessage::SearchCancelled]);
    assert_eq!(to(&out, a), vec![CoopMessage::SearchEnded]);
    let alone = coop(&mut w, CoopCommand::CancelSearch { conn: b });
    assert_eq!(to(&alone, b), vec![CoopMessage::SearchCancelled]);
}
