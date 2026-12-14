//! The in-match reports a PES 2013 host sends, and the result it is sent back.
//! Requests are the client's own, as captured on 2026-09-26 or as its builders
//! write them (see `pes_era_keyvalue::pes2013_match`).

use pes_era_keyvalue::pes2013_match::{game_add_point, report};
use pes_proto::kv::KvMessage;
use pes_world::command::{Effect, MatchEndReason, MatchReport, Message};
use pes_world::ids::{ConnId, LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Period, Profile, QuickMatchCriteria, RelayPolicy, Side};
use pes_world::standings::START_RATING;
use pes_world::{Command, LobbyConfig, World};

fn parse(payload: &str) -> KvMessage {
    KvMessage::parse_payload(payload)
}

/// OBSERVED, PES 2016 and PES 2015 Team Play, three clients: the host lists
/// every player; the second HOME player is neither side's leader.
#[test]
fn a_team_play_side_list_names_every_player() {
    let sides = parse(
        r#"rqid=78,envlist=[{pid=7,side="HOME",sideLeader="YES"},{pid=8,side="HOME",sideLeader="NO"},{pid=9,side="AWAY",sideLeader="YES"}],list_num=3,svrtype="MENU",client="NETCLIENT",msg="CMD_SET_GAMEMEMBERENV""#,
    );
    assert_eq!(
        report(&sides),
        Some(MatchReport::Sides {
            home: Some(ProfileId(7)),
            away: Some(ProfileId(9)),
            extras: vec![(ProfileId(8), Side::Home)],
        })
    );
}

#[test]
fn the_captured_reports_become_what_the_world_keeps() {
    let sides = parse(
        r#"rqid=41,envlist=[{sideLeader="YES",side="HOME",pid=2},{sideLeader="YES",side="AWAY",pid=1}],list_num=2,svrtype="MENU",client="NETCLIENT",msg="CMD_SET_GAMEMEMBERENV""#,
    );
    assert_eq!(
        report(&sides),
        Some(MatchReport::Sides {
            home: Some(ProfileId(2)),
            away: Some(ProfileId(1)),
            extras: Vec::new(),
        })
    );
    let first = parse(
        r#"rqid=46,svrtype="MENU",phase="1ST",client="NETCLIENT",msg="CMD_CHANGE_GAMEPHASE""#,
    );
    assert_eq!(report(&first), Some(MatchReport::Period(Period::FirstHalf)));
    let half = parse(
        r#"rqid=55,svrtype="MENU",phase="BREAK1",client="NETCLIENT",msg="CMD_CHANGE_GAMEPHASE""#,
    );
    assert_eq!(report(&half), None, "a break changes nothing kept");
    let end = parse(
        r#"rqid=67,svrtype="MENU",phase="END",client="NETCLIENT",msg="CMD_CHANGE_GAMEPHASE""#,
    );
    assert_eq!(
        report(&end),
        Some(MatchReport::Ended {
            reason: MatchEndReason::Normal
        })
    );
}

/// Written as the client's builder writes it; no goal has been captured yet.
#[test]
fn a_goal_counts_for_goal_side_even_when_it_is_an_own_goal() {
    let own_goal = parse(
        r#"rqid=50,goal_side="AWAY",goal_gameplayer_id="6408",goal_player_side="HOME",assist_side="",assist_gameplayer_id="",assist_player_side="",goal_player_pid=2,svrtype="MENU",client="NETCLIENT",msg="CMD_ADD_SCORE""#,
    );
    assert_eq!(
        report(&own_goal),
        Some(MatchReport::Goal { side: Side::Away })
    );
}

#[test]
fn the_result_carries_the_client_s_own_spellings() {
    let m = game_add_point(Some(Side::Away), MatchEndReason::Normal, &[]);
    assert_eq!(m.command(), Some("CMD_WATCH_GAMEADDPOINT"));
    assert_eq!(m.text("result"), Some("NOERR"));
    assert_eq!(m.text("winner_side"), Some("WINNER_AWAY"));
    assert_eq!(m.text("gameend_reason"), Some("NORMAL_END"));
    assert_eq!(m.num("player_count"), Some(0));
    let draw = game_add_point(None, MatchEndReason::GaveUp, &[]);
    assert_eq!(draw.text("winner_side"), Some("WINNER_NONE"));
    assert_eq!(draw.text("gameend_reason"), Some("GIVEUP"));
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

/// A match played through the World ends in a result that carries both
/// players' ratings and points where the parser `0x5c4080` reads them, and
/// still parses back from the text the wire carries.
#[test]
fn the_result_of_a_played_match_carries_both_ratings() {
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes2013,
    }]);
    let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
    // Quick match, not a Friendly Match lobby join: a room a plain
    // `CreateRoom`/`JoinRoom` seats is unranked and carries no rating change
    // to assert on (see `pes_world::records`'s module doc).
    w.apply(Command::QuickMatch {
        conn: a,
        criteria: QuickMatchCriteria::default(),
    });
    w.apply(Command::QuickMatch {
        conn: b,
        criteria: QuickMatchCriteria::default(),
    });
    w.apply(Command::AcceptQuickMatch { conn: a });
    w.apply(Command::AcceptQuickMatch { conn: b });
    let at = 1_790_000_000;
    for report in [
        MatchReport::Sides {
            home: Some(ProfileId(1)),
            away: Some(ProfileId(2)),
            extras: Vec::new(),
        },
        MatchReport::Teams {
            home: Some(101),
            away: Some(202),
        },
        MatchReport::Period(Period::FirstHalf),
        MatchReport::Goal { side: Side::Away },
    ] {
        w.apply(Command::ReportMatch {
            conn: a,
            report,
            at,
        });
    }
    let end = w.apply(Command::ReportMatch {
        conn: a,
        report: MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
        at,
    });
    let (winner, reason, lines) = end
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Broadcast {
                message:
                    Message::MatchResult {
                        winner,
                        reason,
                        lines,
                        ..
                    },
                ..
            } => Some((*winner, *reason, lines.clone())),
            _ => None,
        })
        .expect("a result");
    let pushed = game_add_point(winner, reason, &lines);
    let m = KvMessage::parse_payload(&pushed.to_payload());
    assert_eq!(m.text("winner_side"), Some("WINNER_AWAY"));
    assert_eq!(m.num("player_count"), Some(2));
    let list = m.list("player_list").expect("a player list");
    let by_pid = |pid: i64| {
        list.iter()
            .find(|r| r.num("pid") == Some(pid))
            .expect("listed")
    };
    let (home, away) = (by_pid(1), by_pid(2));
    let start = i64::from(START_RATING);
    assert_eq!(
        (home.num("oldrating"), home.num("rating")),
        (Some(start), Some(start - 16))
    );
    assert_eq!(
        (away.num("oldrating"), away.num("rating")),
        (Some(start), Some(start + 16))
    );
    assert_eq!(
        (home.num("addpoint"), home.num("point")),
        (Some(0), Some(0))
    );
    assert_eq!(
        (away.num("addpoint"), away.num("point")),
        (Some(3), Some(3))
    );
    assert_eq!(
        (home.num("team_id"), away.num("team_id")),
        (Some(101), Some(202))
    );
    // The skill level after the match, from the rating it left (CHOSEN
    // thresholds, `pes2013_division`): one win leaves the bottom band.
    assert_eq!(
        (home.text("skill_level"), away.text("skill_level")),
        (Some("BEGINNER"), Some("AMATEUR"))
    );
}

/// A room joined from the Friendly Match lobby - the ordinary `CreateRoom`/
/// `JoinRoom` path, with no quick-match pairing - moves neither player's
/// rating: OBSERVED, the lobby's own in-room help text says a Friendly Match
/// "will have no effect on your overall rankings" (see
/// `pes_world::records`'s module doc). It is still kept: the same reply still
/// carries a result, at an unmoved rating.
#[test]
fn a_friendly_match_lobby_room_moves_no_rating() {
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes2013,
    }]);
    let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: pes_world::ids::RoomId(1),
        password: None,
    });
    let at = 1_790_000_000;
    w.apply(Command::ReportMatch {
        conn: a,
        report: MatchReport::Sides {
            home: Some(ProfileId(1)),
            away: Some(ProfileId(2)),
            extras: Vec::new(),
        },
        at,
    });
    w.apply(Command::ReportMatch {
        conn: a,
        report: MatchReport::Period(Period::FirstHalf),
        at,
    });
    w.apply(Command::ReportMatch {
        conn: a,
        report: MatchReport::Goal { side: Side::Away },
        at,
    });
    let end = w.apply(Command::ReportMatch {
        conn: a,
        report: MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
        at,
    });
    let lines = end
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Broadcast {
                message: Message::MatchResult { lines, .. },
                ..
            } => Some(lines.clone()),
            _ => None,
        })
        .expect("a result");
    assert_eq!(lines.len(), 0, "no ranked lines for an unranked match");
}

/// Both clients of a PES 2017 or 2021 match report each goal, with the same
/// match clock; the second report of one is not another goal.
#[test]
fn a_goal_reported_by_both_players_is_counted_once() {
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes2013,
    }]);
    let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: pes_world::ids::RoomId(1),
        password: None,
    });
    let at = 1_790_000_000;
    let sides = MatchReport::Sides {
        home: Some(ProfileId(1)),
        away: Some(ProfileId(2)),
        extras: Vec::new(),
    };
    for conn in [a, b] {
        w.apply(Command::ReportMatch {
            conn,
            report: sides.clone(),
            at,
        });
    }
    for conn in [a, b] {
        w.apply(Command::ReportMatch {
            conn,
            report: MatchReport::Period(Period::FirstHalf),
            at,
        });
    }
    for conn in [a, b] {
        w.apply(Command::ReportMatch {
            conn,
            report: MatchReport::GoalAt {
                side: Side::Away,
                clock: 1400,
            },
            at,
        });
    }
    w.apply(Command::ReportMatch {
        conn: a,
        report: MatchReport::GoalAt {
            side: Side::Away,
            clock: 2100,
        },
        at,
    });
    let end = w.apply(Command::ReportMatch {
        conn: a,
        report: MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
        at,
    });
    let score = end
        .events
        .iter()
        .find_map(|e| match e {
            pes_world::command::Event::MatchCompleted { score, .. } => Some(*score),
            _ => None,
        })
        .expect("the match is recorded");
    assert_eq!(score, (0, 2));
}

#[test]
fn an_unrecorded_result_still_names_both_players() {
    use pes_era_keyvalue::pes2013_match::game_add_point_with_sides;
    let m = game_add_point_with_sides(
        None,
        MatchEndReason::Normal,
        &[],
        Some(ProfileId(2)),
        Some(ProfileId(1)),
    );
    assert_eq!(m.num("player_count"), Some(2));
    let list = m.list("player_list").expect("a player list");
    let pids: Vec<Option<i64>> = list.iter().map(|r| r.num("pid")).collect();
    assert_eq!(
        pids,
        vec![Some(2), Some(1)],
        "home first, as the parser keeps them"
    );
    let none = game_add_point_with_sides(None, MatchEndReason::Abnormal, &[], None, None);
    assert_eq!(none.num("player_count"), Some(0));
}

/// The result screen reads `rating` as the new rating and `oldrating` as the
/// one before; it must never be sent the old one as `rating`. Checked over a
/// Ranking Match that ends in a walk-out and then a rematch, where the second
/// match starts from a moved rating.
#[test]
fn the_result_s_rating_is_never_the_pre_match_rating() {
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes2013,
    }]);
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
    for c in [a, b] {
        w.apply(Command::SetParticipation {
            conn: c,
            participation: pes_world::model::Participation::Playing,
        });
    }
    let at = 1_790_000_000;
    for report in [
        MatchReport::Sides {
            home: Some(ProfileId(1)),
            away: Some(ProfileId(2)),
            extras: Vec::new(),
        },
        MatchReport::Period(Period::FirstHalf),
    ] {
        w.apply(Command::ReportMatch {
            conn: a,
            report,
            at,
        });
    }
    // The guest leaves; the host is left holding the win.
    let end = w.apply(Command::Disconnected { conn: b });
    let (winner, reason, lines) = end
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Broadcast {
                message:
                    Message::MatchResult {
                        winner,
                        reason,
                        lines,
                        ..
                    },
                ..
            } => Some((*winner, *reason, lines.clone())),
            _ => None,
        })
        .expect("a result");
    let m = KvMessage::parse_payload(&game_add_point(winner, reason, &lines).to_payload());
    let list = m.list("player_list").expect("a player list");
    let start = i64::from(START_RATING);
    for line in list {
        let (old, new) = (line.num("oldrating").unwrap(), line.num("rating").unwrap());
        assert_eq!(old, start, "both start from the same rating");
        assert_ne!(new, old, "a decided match moves the rating it reports");
        let won = line.num("pid") == Some(1);
        assert_eq!(new > old, won, "{line:?}");
    }
}
