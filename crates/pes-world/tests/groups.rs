//! Groups, in the World.
//!
//! All of this is inferred, so nothing here is corroborated by a second
//! reading. What the tests hold on to: an applicant
//! is not a member, an accepted applicant cannot invite, the outgoing leader
//! keeps the right to invite, and every change pushes a fresh member list to
//! everyone online in the group because none of the acknowledgements carries one.

use pes_world::command::{
    ChatRoute, ChatScope, Effect, GroupInviteOutcome, Message, Operation, PlayerQuery, Reject,
};
use pes_world::groups::GroupRole;
use pes_world::ids::{ConnId, GroupId, LobbyId, ProfileId, UserId};
use pes_world::model::RelayPolicy;
use pes_world::model::{Account, GroupMember, Name, Profile};
use pes_world::{Command, Event, LobbyConfig, Outcome, World};

fn lobbies() -> [LobbyConfig; 1] {
    [LobbyConfig {
        id: LobbyId(1),
        name: "England".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }]
}

fn seated(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(n as u64);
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

fn rejection(outcome: &Outcome) -> Option<(Operation, Reject)> {
    outcome.effects.iter().find_map(|e| match e {
        Effect::Send {
            message: Message::Rejected { operation, reason },
            ..
        } => Some((*operation, *reason)),
        _ => None,
    })
}

fn members(w: &mut World, conn: ConnId) -> Vec<GroupMember> {
    let out = w.apply(Command::ListGroupMembers { conn });
    match messages_to(&out, conn).last() {
        Some(Message::GroupMemberList(list)) => list.clone(),
        other => panic!("expected a member list, got {other:?}"),
    }
}

fn create(w: &mut World, conn: ConnId, name: &str) -> GroupId {
    let out = w.apply(Command::CreateGroup {
        conn,
        name: name.into(),
    });
    match messages_to(&out, conn).first() {
        Some(Message::GroupCreated { group }) => *group,
        other => panic!("expected a group, got {other:?}"),
    }
}

/// Bring `member` into the group `leader` runs, by invitation.
fn recruit(w: &mut World, leader: ConnId, member: ConnId, member_profile: i32) {
    w.apply(Command::InviteToGroup {
        conn: leader,
        profile: ProfileId(member_profile),
    });
    w.apply(Command::RespondToGroupInvite {
        conn: member,
        accept: true,
    });
}

#[test]
fn creating_a_group_makes_the_creator_its_leader() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let out = w.apply(Command::CreateGroup {
        conn: a,
        name: "Playmakers".into(),
    });
    let group = match messages_to(&out, a).first() {
        Some(Message::GroupCreated { group }) => *group,
        other => panic!("{other:?}"),
    };
    assert!(out.events.iter().any(
        |e| matches!(e, Event::GroupCreated { group: g, by, .. } if *g == group && *by == UserId(1))
    ));

    let list = members(&mut w, a);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].role, GroupRole::Leader);
    assert_eq!(list[0].profile, ProfileId(1));
}

#[test]
fn a_name_cannot_be_taken_twice() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    create(&mut w, a, "Playmakers");
    let out = w.apply(Command::CreateGroup {
        conn: b,
        name: "playmakers".into(),
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::CreateGroup, Reject::GroupNameTaken))
    );
}

#[test]
fn an_invitation_reaches_the_other_players_screen_and_is_answered_there() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    create(&mut w, a, "Playmakers");

    let out = w.apply(Command::InviteToGroup {
        conn: a,
        profile: ProfileId(2),
    });
    assert_eq!(messages_to(&out, a), vec![Message::GroupInviteSent]);
    assert_eq!(
        messages_to(&out, b),
        vec![Message::GroupInviteReceived { from: ProfileId(1) }]
    );

    let out = w.apply(Command::RespondToGroupInvite {
        conn: b,
        accept: true,
    });
    assert!(messages_to(&out, b).contains(&Message::GroupInviteAnswered));
    assert!(
        messages_to(&out, a).contains(&Message::GroupInviteResolved {
            outcome: GroupInviteOutcome::Accepted
        })
    );
    assert_eq!(members(&mut w, b).len(), 2);
}

#[test]
fn every_change_pushes_a_fresh_member_list_to_everyone_online_in_the_group() {
    // None of the acknowledgements carries a list, so the client depends on
    // this. It is also where group membership becomes a third broadcast domain,
    // after lobby and room.
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    let c = seated(&mut w, 3);
    create(&mut w, a, "Playmakers");
    recruit(&mut w, a, b, 2);

    let out = w.apply(Command::InviteToGroup {
        conn: a,
        profile: ProfileId(3),
    });
    let _ = out;
    let out = w.apply(Command::RespondToGroupInvite {
        conn: c,
        accept: true,
    });
    for conn in [a, b, c] {
        assert!(
            messages_to(&out, conn)
                .iter()
                .any(|m| matches!(m, Message::GroupMemberList(_))),
            "{conn:?} was not told"
        );
    }
}

#[test]
fn an_applicant_waits_and_holds_no_seat() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    let group = create(&mut w, a, "Playmakers");

    let out = w.apply(Command::ApplyToGroup { conn: b, group });
    // The answer, then the lobby's copy of the applicant's record, which now
    // names the group applied to.
    assert_eq!(messages_to(&out, b).first(), Some(&Message::GroupApplied));
    assert_eq!(members(&mut w, a).len(), 1, "an applicant is not a member");
    assert!(
        members(&mut w, b).is_empty(),
        "and has no group of their own yet"
    );

    let out = w.apply(Command::ListApplicants { conn: a });
    match messages_to(&out, a).first() {
        Some(Message::ApplicantList(list)) => {
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].role, GroupRole::Applicant);
        }
        other => panic!("{other:?}"),
    }

    let out = w.apply(Command::DecideOnApplicant {
        conn: a,
        profile: ProfileId(2),
        accept: true,
    });
    assert!(messages_to(&out, a).contains(&Message::GroupApplicantDecided));
    assert!(out
        .events
        .iter()
        .any(|e| matches!(e, Event::GroupJoined { .. })));
    assert_eq!(members(&mut w, a).len(), 2);
}

#[test]
fn an_accepted_applicant_cannot_invite_until_the_leader_says_so() {
    // The recorded session writes role 1, not 2. Getting this wrong would let anybody
    // who joined recruit for the group.
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    seated(&mut w, 3);
    let group = create(&mut w, a, "Playmakers");
    w.apply(Command::ApplyToGroup { conn: b, group });
    w.apply(Command::DecideOnApplicant {
        conn: a,
        profile: ProfileId(2),
        accept: true,
    });

    let out = w.apply(Command::InviteToGroup {
        conn: b,
        profile: ProfileId(3),
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::InviteToGroup, Reject::NotPermitted))
    );

    let out = w.apply(Command::ToggleInvitePermission {
        conn: a,
        profile: ProfileId(2),
    });
    assert!(messages_to(&out, a).contains(&Message::InvitePermissionChanged));
    assert!(w
        .apply(Command::InviteToGroup {
            conn: b,
            profile: ProfileId(3)
        })
        .effects
        .iter()
        .any(|e| matches!(
            e,
            Effect::Send {
                message: Message::GroupInviteSent,
                ..
            }
        )));
}

#[test]
fn only_a_leader_may_decide_kick_toggle_or_disband() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    create(&mut w, a, "Playmakers");
    recruit(&mut w, a, b, 2);

    for command in [
        Command::DecideOnApplicant {
            conn: b,
            profile: ProfileId(1),
            accept: true,
        },
        Command::KickFromGroup {
            conn: b,
            profile: ProfileId(1),
            reason: String::new(),
        },
        Command::ToggleInvitePermission {
            conn: b,
            profile: ProfileId(1),
        },
        Command::DisbandGroup { conn: b },
        Command::SetGroupComment {
            conn: b,
            comment: "x".into(),
        },
        Command::SetRecruiting {
            conn: b,
            recruiting: 1,
            comment: String::new(),
        },
    ] {
        let out = w.apply(command.clone());
        assert_eq!(
            rejection(&out).map(|(_, r)| r),
            Some(Reject::NotLeader),
            "{command:?}"
        );
    }
}

#[test]
fn a_kicked_player_is_told_and_gets_an_empty_list() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    create(&mut w, a, "Playmakers");
    recruit(&mut w, a, b, 2);

    let out = w.apply(Command::KickFromGroup {
        conn: a,
        profile: ProfileId(2),
        reason: "no reason".into(),
    });
    assert!(messages_to(&out, a).contains(&Message::GroupMemberKicked));
    assert!(
        messages_to(&out, b).contains(&Message::GroupMemberList(Vec::new())),
        "the removed player has no group to be sent a list for"
    );
    assert!(out
        .events
        .iter()
        .any(|e| matches!(e, Event::GroupKicked { .. })));
    assert_eq!(members(&mut w, a).len(), 1);
}

#[test]
fn a_leader_cannot_walk_out_on_a_group_that_still_has_members() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    create(&mut w, a, "Playmakers");
    recruit(&mut w, a, b, 2);

    let out = w.apply(Command::LeaveGroup {
        conn: a,
        reason: String::new(),
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::LeaveGroup, Reject::LeaderMustHandOver))
    );
    assert_eq!(members(&mut w, b).len(), 2);
}

#[test]
fn handing_over_leaves_the_old_leader_able_to_invite() {
    // The recorded session sets the outgoing leader to 2, not 1, so they keep the
    // right to recruit.
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    seated(&mut w, 3);
    create(&mut w, a, "Playmakers");
    recruit(&mut w, a, b, 2);

    let out = w.apply(Command::OfferLeadership {
        conn: a,
        profile: ProfileId(2),
    });
    assert_eq!(
        messages_to(&out, b),
        vec![Message::LeadershipOfferReceived { from: ProfileId(1) }]
    );

    let out = w.apply(Command::RespondToLeadership {
        conn: b,
        accept: true,
    });
    assert!(messages_to(&out, b).contains(&Message::LeadershipAnswered));
    assert!(messages_to(&out, a).contains(&Message::LeadershipResolved { accepted: true }));

    let list = members(&mut w, a);
    let by_profile = |p: i32| list.iter().find(|m| m.profile == ProfileId(p)).unwrap();
    assert_eq!(by_profile(2).role, GroupRole::Leader);
    assert_eq!(by_profile(1).role, GroupRole::Recruiter);
    // Which is to say the old leader can still recruit.
    assert!(w
        .apply(Command::InviteToGroup {
            conn: a,
            profile: ProfileId(3)
        })
        .effects
        .iter()
        .any(|e| matches!(
            e,
            Effect::Send {
                message: Message::GroupInviteSent,
                ..
            }
        )));
}

#[test]
fn a_declined_handover_changes_nothing_and_tells_the_asker() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    create(&mut w, a, "Playmakers");
    recruit(&mut w, a, b, 2);
    w.apply(Command::OfferLeadership {
        conn: a,
        profile: ProfileId(2),
    });

    let out = w.apply(Command::RespondToLeadership {
        conn: b,
        accept: false,
    });
    assert!(messages_to(&out, a).contains(&Message::LeadershipResolved { accepted: false }));
    let list = members(&mut w, a);
    assert_eq!(
        list.iter()
            .find(|m| m.profile == ProfileId(1))
            .unwrap()
            .role,
        GroupRole::Leader
    );
}

#[test]
fn disbanding_empties_everyone_including_applicants() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    let c = seated(&mut w, 3);
    let group = create(&mut w, a, "Playmakers");
    recruit(&mut w, a, b, 2);
    w.apply(Command::ApplyToGroup { conn: c, group });

    let out = w.apply(Command::DisbandGroup { conn: a });
    assert!(messages_to(&out, a).contains(&Message::GroupDisbanded));
    for conn in [b, c] {
        assert!(
            messages_to(&out, conn).contains(&Message::GroupMemberList(Vec::new())),
            "{conn:?} was not told the group is gone"
        );
    }
    assert!(out
        .events
        .iter()
        .any(|e| matches!(e, Event::GroupDisbanded { .. })));
    assert!(members(&mut w, a).is_empty());
}

#[test]
fn a_group_search_finds_by_name_and_a_lookup_returns_the_whole_group() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let group = create(&mut w, a, "Playmakers");
    w.apply(Command::SetGroupComment {
        conn: a,
        comment: "come and join".into(),
    });

    let out = w.apply(Command::SearchGroups {
        conn: a,
        query: PlayerQuery {
            name: "play".into(),
            exact: false,
        },
    });
    match messages_to(&out, a).first() {
        Some(Message::GroupSearchResults(found)) => {
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].id, group);
        }
        other => panic!("{other:?}"),
    }

    // With a four-character minimum the same partial search finds nothing,
    // and a whole name still does.
    w.set_group_search_min_chars(5);
    let search = |w: &mut World, name: &str, exact: bool| {
        let out = w.apply(Command::SearchGroups {
            conn: a,
            query: PlayerQuery {
                name: name.into(),
                exact,
            },
        });
        match messages_to(&out, a).first() {
            Some(Message::GroupSearchResults(found)) => found.len(),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(search(&mut w, "play", false), 0);
    assert_eq!(search(&mut w, "playm", false), 1);
    assert_eq!(search(&mut w, "Playmakers", true), 1);

    let out = w.apply(Command::GetGroupInfo { conn: a, group });
    match messages_to(&out, a).first() {
        Some(Message::GroupInfo(detail)) => {
            assert_eq!(detail.group.name, "Playmakers");
            assert_eq!(detail.group.comment, "come and join");
            assert_eq!(detail.members, 1);
            // The leader travels with it, because the record has fields for them
            // and the group knows its leader only as an account.
            assert_eq!(detail.leader.as_ref().unwrap().profile, ProfileId(1));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn asking_about_a_group_that_does_not_exist_is_refused() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let out = w.apply(Command::GetGroupInfo {
        conn: a,
        group: GroupId(99),
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::GetGroupInfo, Reject::NoSuchGroup))
    );
}

#[test]
fn a_player_with_no_group_gets_an_empty_member_list_rather_than_a_refusal() {
    // The client asks this on entering the screen, before it knows whether there
    // is a group to show.
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    assert!(members(&mut w, a).is_empty());
}

#[test]
fn the_match_list_nothing_writes_comes_back_empty_rather_than_refused() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let group = create(&mut w, a, "Playmakers");
    assert_eq!(
        messages_to(&w.apply(Command::ListGroupMatches { conn: a, group }), a),
        vec![Message::GroupMatchList(vec![])]
    );
    assert_eq!(
        messages_to(&w.apply(Command::ListGroupBans { conn: a }), a),
        vec![Message::GroupBanList(vec![])],
        "nobody is banned yet"
    );
}

#[test]
fn a_group_message_is_acknowledged_and_dropped() {
    // All the recorded session does. Where a group message is delivered is established
    // by nothing, and posting it on an invented packet would be a guess the
    // client cannot ignore.
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    let group = create(&mut w, a, "Playmakers");
    recruit(&mut w, a, b, 2);

    let out = w.apply(Command::MessageGroup {
        conn: a,
        group,
        text: "hello".into(),
    });
    assert_eq!(messages_to(&out, a), vec![Message::GroupMessagePosted]);
    assert!(
        messages_to(&out, b).is_empty(),
        "nothing is delivered to the group"
    );
}

#[test]
fn disconnecting_closes_an_outstanding_group_invitation() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    create(&mut w, a, "Playmakers");
    w.apply(Command::InviteToGroup {
        conn: a,
        profile: ProfileId(2),
    });

    let out = w.apply(Command::Disconnected { conn: a });
    assert!(
        messages_to(&out, b).contains(&Message::GroupInviteResolved {
            outcome: GroupInviteOutcome::Declined
        })
    );
    let out = w.apply(Command::RespondToGroupInvite {
        conn: b,
        accept: true,
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::RespondToGroupInvite, Reject::NoSuchRequest))
    );
}

#[test]
fn an_application_survives_a_disconnect() {
    // Unlike an invitation. An application is stored state the leader answers
    // later; an invitation is live interface on two screens.
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    let group = create(&mut w, a, "Playmakers");
    w.apply(Command::ApplyToGroup { conn: b, group });
    w.apply(Command::Disconnected { conn: b });

    let out = w.apply(Command::ListApplicants { conn: a });
    match messages_to(&out, a).first() {
        Some(Message::ApplicantList(list)) => assert_eq!(list.len(), 1),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_member_list_carries_where_each_player_is() {
    // The record has fields for the lobby, and a member who is not in one is
    // written with a sentinel rather than a zero, so the domain keeps it as an
    // option and the renderer decides.
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    create(&mut w, a, "Playmakers");
    recruit(&mut w, a, b, 2);
    w.apply(Command::LeaveLobby { conn: b });

    let list = members(&mut w, a);
    let by_profile = |p: i32| {
        list.iter()
            .find(|m| m.profile == ProfileId(p))
            .unwrap()
            .clone()
    };
    assert_eq!(by_profile(1).lobby, Some(1));
    assert_eq!(by_profile(1).lobby_name, "England");
    assert_eq!(by_profile(2).lobby, None);
}

#[test]
fn a_restored_group_renders_without_anybody_being_connected() {
    let mut w = World::new(lobbies());
    let mut stored = pes_world::groups::Group {
        id: GroupId(42),
        name: "Stored".into(),
        leader: UserId(2),
        slots: 8,
        comment: "old".into(),
        recruiting: 0,
        recruit_comment: String::new(),
        position: 0,
        points: 0,
        matches: 0,
        victories: 0,
        defeats: 0,
        draws: 0,
        level: 0,
        banned: Vec::new(),
    };
    stored.points = 500;
    w.groups_mut()
        .restore([stored], [(UserId(2), GroupId(42), GroupRole::Leader)]);
    w.restore_directory([(UserId(2), ProfileId(2), "player2".to_string())]);
    let a = seated(&mut w, 1);

    let out = w.apply(Command::GetGroupInfo {
        conn: a,
        group: GroupId(42),
    });
    match messages_to(&out, a).first() {
        Some(Message::GroupInfo(detail)) => {
            assert_eq!(detail.group.points, 500);
            assert_eq!(detail.leader.as_ref().unwrap().name.as_str(), "player2");
            assert_eq!(detail.members, 1);
        }
        other => panic!("{other:?}"),
    }
}

/// Groups read back from storage keep their ids, and a group created after
/// the restart gets a new one rather than reusing a stored one.
#[test]
fn a_restored_group_id_is_not_reused() {
    let mut w = World::new(lobbies());
    w.groups_mut().restore(
        [pes_world::groups::Group::restored(
            GroupId(5),
            "Stored".into(),
            UserId(90),
        )],
        [(UserId(90), GroupId(5), GroupRole::Leader)],
    );
    let a = seated(&mut w, 1);
    let group = create(&mut w, a, "Fresh");
    assert!(
        group.get() > 5,
        "id {} collides with a restored group",
        group.get()
    );

    // The stored group's name is still taken.
    let b = seated(&mut w, 2);
    let out = w.apply(Command::CreateGroup {
        conn: b,
        name: "stored".into(),
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::CreateGroup, Reject::GroupNameTaken))
    );
}

/// A name is taken inside a title, not across titles: PES 2018's "Reds" and
/// PES 2020's "Reds" are two clans (OBSERVED: the second was refused while the
/// first title's clan existed).
#[test]
fn a_group_name_is_taken_per_title() {
    let mut w = World::new(lobbies());
    let seat = |w: &mut World, n: u32, title: pes_proto::Title| {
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
                Name::new(format!("player{n}")),
            )],
        });
        w.apply(Command::SelectProfile {
            conn,
            profile: ProfileId(n as i32),
        });
        conn
    };
    let a = seat(&mut w, 1, pes_proto::Title::Pes2018);
    let b = seat(&mut w, 2, pes_proto::Title::Pes2020);
    let c = seat(&mut w, 3, pes_proto::Title::Pes2020);
    create(&mut w, a, "Reds");
    create(&mut w, b, "Reds");
    let out = w.apply(Command::CreateGroup {
        conn: c,
        name: "REDS".into(),
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::CreateGroup, Reject::GroupNameTaken))
    );
}

/// A disbanded group is not restored and its id is still not reused, because
/// storage keeps its row.
#[test]
fn a_reserved_group_id_is_not_reused() {
    let mut w = World::new(lobbies());
    w.groups_mut().reserve_through(GroupId(9));
    let a = seated(&mut w, 1);
    assert_eq!(create(&mut w, a, "Fresh"), GroupId(10));
}

/// A group line is logged under the group's own id, for the moderation view -
/// there is no lobby-wide audience to log it against instead.
#[test]
fn group_chat_is_logged_under_the_groups_id() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let group = create(&mut w, a, "Club");
    let out = w.apply(Command::ScopedChat {
        conn: a,
        route: ChatRoute::Group,
        echo: [0; 6],
        text: "hi".into(),
    });
    assert!(
        out.events.iter().any(|e| matches!(
            e,
            Event::ChatLogged { scope: ChatScope::Group { group: g }, text, .. } if *g == group && text == "hi"
        )),
        "{:?}",
        out.events,
    );
}

/// A sender in no group is not logged: there is no group id to scope the
/// line to and it reached nobody but themself.
#[test]
fn group_chat_from_a_player_in_no_group_is_not_logged() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let out = w.apply(Command::ScopedChat {
        conn: a,
        route: ChatRoute::Group,
        echo: [0; 6],
        text: "hi".into(),
    });
    assert!(
        !out.events
            .iter()
            .any(|e| matches!(e, Event::ChatLogged { .. })),
        "{:?}",
        out.events
    );
}

/// The details event carries the values, so storage can keep them without a
/// way to ask the World.
#[test]
fn a_changed_comment_travels_with_its_event() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let group = create(&mut w, a, "Club");
    let out = w.apply(Command::SetGroupComment {
        conn: a,
        comment: "hello".into(),
    });
    assert!(
        out.events.iter().any(|e| matches!(
            e,
            Event::GroupDetailsChanged { group: g, comment, .. } if *g == group && comment == "hello"
        )),
        "{:?}",
        out.events,
    );
}

fn ban_list(w: &mut World, conn: ConnId) -> Vec<ProfileId> {
    match messages_to(&w.apply(Command::ListGroupBans { conn }), conn).last() {
        Some(Message::GroupBanList(rows)) => rows.iter().map(|m| m.profile).collect(),
        other => panic!("expected a ban list, got {other:?}"),
    }
}

#[test]
fn a_banned_member_is_removed_listed_and_can_be_unbanned() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    create(&mut w, a, "Playmakers");
    recruit(&mut w, a, b, 2);

    let out = w.apply(Command::BanFromGroup {
        conn: a,
        profile: ProfileId(2),
    });
    assert!(rejection(&out).is_none());
    assert_eq!(members(&mut w, a).len(), 1);
    assert_eq!(ban_list(&mut w, a), vec![ProfileId(2)]);

    // A banned player cannot come back by invitation.
    let out = w.apply(Command::InviteToGroup {
        conn: a,
        profile: ProfileId(2),
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::InviteToGroup, Reject::BannedFromGroup))
    );

    // Only the leader can lift it, and only for somebody who is on the list.
    let out = w.apply(Command::UnbanFromGroup {
        conn: b,
        profile: ProfileId(2),
    });
    assert!(rejection(&out).is_some());
    let out = w.apply(Command::UnbanFromGroup {
        conn: a,
        profile: ProfileId(3),
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::UnbanFromGroup, Reject::NoSuchRequest))
    );
    let out = w.apply(Command::UnbanFromGroup {
        conn: a,
        profile: ProfileId(2),
    });
    assert!(messages_to(&out, a).contains(&Message::GroupBanLifted));
    assert!(ban_list(&mut w, a).is_empty());
    let out = w.apply(Command::InviteToGroup {
        conn: a,
        profile: ProfileId(2),
    });
    assert!(messages_to(&out, a).contains(&Message::GroupInviteSent));
}

#[test]
fn unbanning_without_a_group_is_refused_as_not_in_group() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let out = w.apply(Command::UnbanFromGroup {
        conn: a,
        profile: ProfileId(2),
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::UnbanFromGroup, Reject::NotInGroup))
    );
}

#[test]
fn a_leader_can_withdraw_a_handover_before_it_is_answered() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    create(&mut w, a, "Playmakers");
    recruit(&mut w, a, b, 2);

    // Nothing outstanding yet.
    let out = w.apply(Command::CancelLeadershipOffer { conn: a });
    assert_eq!(
        rejection(&out),
        Some((Operation::CancelLeadershipOffer, Reject::NoSuchRequest))
    );

    w.apply(Command::OfferLeadership {
        conn: a,
        profile: ProfileId(2),
    });
    // The candidate cannot withdraw it for the leader.
    let out = w.apply(Command::CancelLeadershipOffer { conn: b });
    assert_eq!(
        rejection(&out),
        Some((Operation::CancelLeadershipOffer, Reject::NotLeader))
    );
    let out = w.apply(Command::CancelLeadershipOffer { conn: a });
    assert!(messages_to(&out, a).contains(&Message::LeadershipOfferCancelled));

    // The offer is gone: answering it is refused, and leadership stayed put.
    let out = w.apply(Command::RespondToLeadership {
        conn: b,
        accept: true,
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::RespondToLeadership, Reject::NoSuchRequest))
    );
    let list = members(&mut w, a);
    assert_eq!(
        list.iter()
            .find(|m| m.profile == ProfileId(1))
            .unwrap()
            .role,
        GroupRole::Leader
    );
}

#[test]
fn board_post_requests_need_a_group_and_are_otherwise_acknowledged() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let out = w.apply(Command::ActOnGroupPostById { conn: a, id: 5 });
    assert_eq!(
        rejection(&out),
        Some((Operation::ActOnGroupPostById, Reject::NotInGroup))
    );
    create(&mut w, a, "Playmakers");
    let out = w.apply(Command::ActOnGroupPostById { conn: a, id: 5 });
    assert!(messages_to(&out, a).contains(&Message::GroupPostIdHandled));
    let out = w.apply(Command::ActOnGroupPostByKey { conn: a, key: 5 });
    assert!(messages_to(&out, a).contains(&Message::GroupPostKeyHandled));
}
