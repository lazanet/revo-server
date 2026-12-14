//! A challenge between members of a group: apply (held), answer, cancel,
//! timeout, and a player leaving mid-challenge.

use pes_world::command::{Effect, Message};
use pes_world::ids::{ConnId, GroupId, LobbyId, ProfileId, UserId};
use pes_world::member_challenge::{Call, Ending, Kind, Notice, Op, Refusal, Request, Target, View};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, LobbyConfig, Outcome, World};

const TITLE: pes_proto::Title = pes_proto::Title::Pes2011;

fn world() -> World {
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Lobby".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: TITLE,
    }]);
    w.set_now(1000);
    w
}

fn player(w: &mut World, n: u32) -> ConnId {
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
    conn
}

fn notices(outcome: &Outcome, target: ConnId) -> Vec<Notice> {
    outcome
        .effects
        .iter()
        .filter_map(|e| match e {
            Effect::Send {
                conn,
                message: Message::MemberChallenge(n),
            } if *conn == target => Some(n.clone()),
            _ => None,
        })
        .collect()
}

fn group_of(w: &mut World, leader: ConnId, members: &[(ConnId, i32)], name: &str) -> GroupId {
    let out = w.apply(Command::CreateGroup {
        conn: leader,
        name: name.into(),
    });
    let group = out
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::GroupCreated { group },
                ..
            } => Some(*group),
            _ => None,
        })
        .expect("group created");
    for (member, profile) in members {
        w.apply(Command::InviteToGroup {
            conn: leader,
            profile: ProfileId(*profile),
        });
        w.apply(Command::RespondToGroupInvite {
            conn: *member,
            accept: true,
        });
    }
    group
}

fn call(group: GroupId, to: i32, fixture: i64) -> Call {
    Call {
        kind: Kind::Match,
        group,
        target: Target::Member(ProfileId(to)),
        scope: 7001,
        token: fixture,
        room: 55,
        team: 0,
        hold_secs: 30,
    }
}

fn apply(w: &mut World, conn: ConnId, call: Call) -> Outcome {
    w.apply(Command::MemberChallenge {
        conn,
        request: Request::Apply(call),
    })
}

fn reply(w: &mut World, conn: ConnId, id: i64, accept: bool) -> Outcome {
    w.apply(Command::MemberChallenge {
        conn,
        request: Request::Reply {
            kind: Kind::Match,
            id,
            accept,
        },
    })
}

/// Two members of one group, a third in none.
fn pair() -> (World, ConnId, ConnId, ConnId, GroupId) {
    let mut w = world();
    let (a, b, c) = (player(&mut w, 1), player(&mut w, 2), player(&mut w, 3));
    let g = group_of(&mut w, a, &[(b, 2)], "Reds");
    (w, a, b, c, g)
}

fn incoming(out: &Outcome, conn: ConnId) -> View {
    match notices(out, conn).into_iter().find_map(|n| match n {
        Notice::Incoming(v) => Some(v),
        _ => None,
    }) {
        Some(v) => v,
        None => panic!("no challenge reached {conn:?}: {:?}", notices(out, conn)),
    }
}

#[test]
fn an_accepted_challenge_reaches_the_target_and_releases_the_held_apply() {
    let (mut w, a, b, _, g) = pair();
    let out = apply(&mut w, a, call(g, 2, 305));
    let view = incoming(&out, b);
    assert_eq!((view.token, view.room, view.scope), (305, 55, 7001));
    // The players are named before the challenge arrives, challenger first.
    assert!(matches!(
        notices(&out, b).as_slice(),
        [Notice::Waiting { players, .. }, Notice::Incoming(_), ..]
            if players == &[ProfileId(1), ProfileId(2)]
    ));
    assert_eq!(view.from, ProfileId(1));
    assert!(
        notices(&out, a).is_empty(),
        "the apply is held, not answered"
    );

    let out = reply(&mut w, b, 305, true);
    assert!(matches!(
        notices(&out, a).as_slice(),
        [Notice::Settled { result: Ok(()), .. }, ..]
    ));
    assert!(matches!(
        notices(&out, b).as_slice(),
        [Notice::Replied { accepted: true, .. }, ..]
    ));
    // Both sides are told the two players again, which is what ends the
    // challenger's wait.
    for conn in [a, b] {
        assert!(notices(&out, conn).iter().any(|n| matches!(
            n,
            Notice::Waiting { players, .. } if players == &[ProfileId(1), ProfileId(2)]
        )));
    }
    // Settled: the same answer again finds nothing.
    let out = reply(&mut w, b, 305, true);
    assert!(matches!(
        notices(&out, b).as_slice(),
        [Notice::Refused {
            op: Op::Reply,
            why: Refusal::Gone,
            ..
        }]
    ));
}

#[test]
fn a_declined_challenge_tells_the_challenger_no() {
    let (mut w, a, b, _, g) = pair();
    apply(&mut w, a, call(g, 2, 305));
    let out = reply(&mut w, b, 305, false);
    assert!(matches!(
        notices(&out, a).as_slice(),
        [Notice::Settled {
            result: Err(Ending::Declined),
            ..
        }]
    ));
    assert!(matches!(
        notices(&out, b).as_slice(),
        [Notice::Replied {
            accepted: false,
            ..
        }]
    ));
    // Free again: the challenger may challenge once more.
    let out = apply(&mut w, a, call(g, 2, 306));
    incoming(&out, b);
}

#[test]
fn a_cancelled_challenge_is_withdrawn_from_the_target_and_cannot_be_answered() {
    let (mut w, a, b, _, g) = pair();
    apply(&mut w, a, call(g, 2, 305));
    let out = w.apply(Command::MemberChallenge {
        conn: a,
        request: Request::Cancel {
            kind: Kind::Match,
            token: Some(305),
        },
    });
    assert!(matches!(
        notices(&out, a).as_slice(),
        [Notice::Cancelled(_)]
    ));
    assert!(matches!(
        notices(&out, b).as_slice(),
        [Notice::Withdrawn {
            ending: Ending::Cancelled,
            ..
        }]
    ));
    let out = reply(&mut w, b, 305, true);
    assert!(matches!(
        notices(&out, b).as_slice(),
        [Notice::Refused {
            why: Refusal::Gone,
            ..
        }]
    ));
    // Nothing left to cancel.
    let out = w.apply(Command::MemberChallenge {
        conn: a,
        request: Request::Cancel {
            kind: Kind::Match,
            token: None,
        },
    });
    assert!(matches!(
        notices(&out, a).as_slice(),
        [Notice::Refused {
            why: Refusal::NotChallenger,
            ..
        }]
    ));
}

#[test]
fn a_cancel_naming_another_fixture_cancels_nothing() {
    let (mut w, a, b, _, g) = pair();
    apply(&mut w, a, call(g, 2, 305));
    let out = w.apply(Command::MemberChallenge {
        conn: a,
        request: Request::Cancel {
            kind: Kind::Match,
            token: Some(999),
        },
    });
    assert!(matches!(
        notices(&out, a).as_slice(),
        [Notice::Refused {
            why: Refusal::NotChallenger,
            ..
        }]
    ));
    assert!(matches!(
        notices(&reply(&mut w, b, 305, true), a).as_slice(),
        [Notice::Settled { result: Ok(()), .. }, ..]
    ));
}

#[test]
fn an_unanswered_challenge_times_out_for_both_sides() {
    let (mut w, a, b, _, g) = pair();
    apply(&mut w, a, call(g, 2, 305));
    w.set_now(1029);
    assert!(notices(&w.apply(Command::Tick), a).is_empty());
    w.set_now(1030);
    let out = w.apply(Command::Tick);
    assert!(matches!(
        notices(&out, a).as_slice(),
        [Notice::Settled {
            result: Err(Ending::TimedOut),
            ..
        }]
    ));
    assert!(matches!(
        notices(&out, b).as_slice(),
        [Notice::Withdrawn {
            ending: Ending::TimedOut,
            ..
        }]
    ));
}

#[test]
fn a_target_who_logs_off_mid_challenge_settles_it_for_the_challenger() {
    let (mut w, a, b, _, g) = pair();
    apply(&mut w, a, call(g, 2, 305));
    let out = w.apply(Command::Disconnected { conn: b });
    assert!(matches!(
        notices(&out, a).as_slice(),
        [Notice::Settled {
            result: Err(Ending::TargetLeft),
            ..
        }]
    ));
    // The challenger is free to challenge again, and the target is gone.
    let out = apply(&mut w, a, call(g, 2, 306));
    assert!(matches!(
        notices(&out, a).as_slice(),
        [Notice::Refused {
            why: Refusal::TargetAbsent,
            ..
        }]
    ));
}

#[test]
fn a_challenger_who_logs_off_withdraws_the_challenge_from_the_target() {
    let (mut w, a, b, _, g) = pair();
    apply(&mut w, a, call(g, 2, 305));
    let out = w.apply(Command::Disconnected { conn: a });
    assert!(matches!(
        notices(&out, b).as_slice(),
        [Notice::Withdrawn {
            ending: Ending::ChallengerLeft,
            ..
        }]
    ));
    let out = reply(&mut w, b, 305, true);
    assert!(matches!(
        notices(&out, b).as_slice(),
        [Notice::Refused {
            why: Refusal::Gone,
            ..
        }]
    ));
}

#[test]
fn refusals_name_their_reason() {
    let (mut w, a, b, c, g) = pair();
    let why = |out: &Outcome, conn| match notices(out, conn).as_slice() {
        [Notice::Refused {
            op: Op::Apply, why, ..
        }] => *why,
        other => panic!("{other:?}"),
    };
    // Not in the group named.
    assert_eq!(why(&apply(&mut w, c, call(g, 2, 1)), c), Refusal::NoGroup);
    // A member of nothing is not a member of this group.
    assert_eq!(why(&apply(&mut w, a, call(g, 3, 1)), a), Refusal::NotMember);
    // Yourself.
    assert_eq!(why(&apply(&mut w, a, call(g, 1, 1)), a), Refusal::NotMember);
    // Nobody connected by that profile.
    assert_eq!(
        why(&apply(&mut w, a, call(g, 99, 1)), a),
        Refusal::TargetAbsent
    );
    // One at a time on each side.
    apply(&mut w, a, call(g, 2, 1));
    assert_eq!(why(&apply(&mut w, a, call(g, 2, 2)), a), Refusal::Busy);
    assert_eq!(why(&apply(&mut w, b, call(g, 1, 3)), b), Refusal::Busy);
}

#[test]
fn a_match_list_shows_a_player_only_their_own_challenges_and_follows_changes() {
    let (mut w, a, b, c, g) = pair();
    let out = w.apply(Command::MemberChallenge {
        conn: b,
        request: Request::List { kind: Kind::Match },
    });
    assert!(matches!(
        notices(&out, b).as_slice(),
        [Notice::Listing { views, .. }] if views.is_empty()
    ));
    w.apply(Command::MemberChallenge {
        conn: c,
        request: Request::List { kind: Kind::Match },
    });
    let out = apply(&mut w, a, call(g, 2, 305));
    assert!(notices(&out, b)
        .iter()
        .any(|n| matches!(n, Notice::Listing { views, .. } if views.len() == 1)));
    assert!(
        notices(&out, c).is_empty(),
        "a bystander is not sent the list"
    );
}

#[test]
fn a_versus_challenge_is_open_to_other_groups_and_pairs_on_a_yes() {
    let mut w = world();
    let (a, b, x) = (player(&mut w, 1), player(&mut w, 2), player(&mut w, 3));
    let reds = group_of(&mut w, a, &[(b, 2)], "Reds");
    let blues = group_of(&mut w, x, &[], "Blues");
    // The rival group's player is watching the versus list.
    w.apply(Command::MemberChallenge {
        conn: x,
        request: Request::List { kind: Kind::Versus },
    });
    let versus = Call {
        kind: Kind::Versus,
        group: reds,
        target: Target::Rivals,
        scope: 0,
        token: 0,
        room: 77,
        team: 12,
        hold_secs: 300,
    };
    let out = apply(&mut w, a, versus);
    let listed = notices(&out, x)
        .into_iter()
        .find_map(|n| match n {
            Notice::Listing { views, .. } => views.into_iter().next(),
            _ => None,
        })
        .expect("the rival sees the open challenge");
    assert_eq!((listed.room, listed.team), (77, 12));
    // A member of the challenger's own group cannot answer it.
    let own = w.apply(Command::MemberChallenge {
        conn: b,
        request: Request::Reply {
            kind: Kind::Versus,
            id: i64::from(listed.id),
            accept: true,
        },
    });
    assert!(matches!(
        notices(&own, b).as_slice(),
        [Notice::Refused {
            why: Refusal::NotMember,
            ..
        }]
    ));
    let out = w.apply(Command::MemberChallenge {
        conn: x,
        request: Request::Reply {
            kind: Kind::Versus,
            id: i64::from(listed.id),
            accept: true,
        },
    });
    assert!(notices(&out, a)
        .iter()
        .any(|n| matches!(n, Notice::Settled { result: Ok(()), .. })));
    for conn in [a, x] {
        assert!(notices(&out, conn).iter().any(|n| matches!(
            n,
            Notice::Waiting { players, .. }
                if players == &[ProfileId(1), ProfileId(3)]
        )));
    }
    let _ = blues;
}

#[test]
fn an_accepted_match_stays_listed_for_both_sides_until_one_leaves() {
    let (mut w, a, b, _, g) = pair();
    for conn in [a, b] {
        w.apply(Command::MemberChallenge {
            conn,
            request: Request::List { kind: Kind::Match },
        });
    }
    apply(&mut w, a, call(g, 2, 305));
    let out = reply(&mut w, b, 305, true);
    // PES 2012's answerer abandons the room if the fixture leaves its list.
    assert!(notices(&out, b).iter().any(|n| matches!(
        n,
        Notice::Listing { views, .. }
            if views.len() == 1 && views[0].token == 305 && views[0].room == 55
                && views[0].to == Some(ProfileId(2))
    )));

    let out = w.apply(Command::Disconnected { conn: a });
    assert!(notices(&out, b)
        .iter()
        .any(|n| matches!(n, Notice::Listing { views, .. } if views.is_empty())));
}
