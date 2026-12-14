//! Groups named by their leader, with requests that wait: PES 2021's clans.
//!
//! What these hold on to: a clan is found by its owner's profile whether or
//! not the owner is online; an invitation or an application survives both
//! sides disconnecting and is listed for the side that has to answer it; the
//! owner leaving ends the clan; and every change is an event a projector can
//! store.

use pes_world::command::{
    Effect, GroupRequestRef, GroupSelect, GroupView, Message, Operation, Reject, RequestDirection,
};
use pes_world::groups::GroupRequestKind;
use pes_world::ids::{ConnId, GroupId, ProfileId, UserId};
use pes_world::model::{Account, GroupRecord, GroupRequestRow, Name, Profile, RelayPolicy};
use pes_world::{Command, Event, Outcome, World};

fn online(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(u64::from(n) * 10);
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
            Name::new(format!("player{n}")),
        )],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n as i32),
    });
    conn
}

fn sent_to(outcome: &Outcome, target: ConnId) -> Vec<Message> {
    outcome
        .effects
        .iter()
        .filter_map(|e| match e {
            Effect::Send { conn, message } if *conn == target => Some(message.clone()),
            _ => None,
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

fn create(w: &mut World, conn: ConnId, name: &str) -> GroupId {
    match sent_to(
        &w.apply(Command::CreateGroup {
            conn,
            name: name.into(),
        }),
        conn,
    )
    .first()
    {
        Some(Message::GroupCreated { group }) => *group,
        other => panic!("expected a group, got {other:?}"),
    }
}

fn describe(
    w: &mut World,
    conn: ConnId,
    select: GroupSelect,
    view: GroupView,
) -> (Vec<GroupRecord>, usize) {
    match sent_to(
        &w.apply(Command::DescribeGroups { conn, select, view }),
        conn,
    )
    .first()
    {
        Some(Message::GroupRecords {
            view: v,
            groups,
            total,
            ..
        }) if *v == view => (groups.clone(), *total),
        other => panic!("expected records, got {other:?}"),
    }
}

fn requests(w: &mut World, conn: ConnId, direction: RequestDirection) -> Vec<GroupRequestRow> {
    match sent_to(
        &w.apply(Command::ListGroupRequests { conn, direction }),
        conn,
    )
    .first()
    {
        Some(Message::GroupRequests { requests, .. }) => requests.clone(),
        other => panic!("expected requests, got {other:?}"),
    }
}

#[test]
fn a_clan_is_found_by_its_owner_and_described_in_full() {
    let mut w = World::new([]);
    let owner = online(&mut w, 1);
    let asker = online(&mut w, 2);
    let group = create(&mut w, owner, "Tigers");

    let (found, total) = describe(
        &mut w,
        asker,
        GroupSelect::LedBy(vec![ProfileId(1), ProfileId(9)]),
        GroupView::Info,
    );
    assert_eq!(
        total, 1,
        "a player who leads nothing is skipped, not an error"
    );
    assert_eq!(found[0].group.id, group);
    assert_eq!(
        found[0].leader.as_ref().map(|l| l.profile),
        Some(ProfileId(1))
    );
    assert_eq!(found[0].members.len(), 1);
    assert_eq!(found[0].online, vec![ProfileId(1)]);

    // Still found once the owner has gone.
    w.apply(Command::Disconnected { conn: owner });
    let (found, _) = describe(
        &mut w,
        asker,
        GroupSelect::LedBy(vec![ProfileId(1)]),
        GroupView::Summaries,
    );
    assert_eq!(found.len(), 1);
    assert!(found[0].online.is_empty());
}

#[test]
fn an_application_waits_through_a_disconnect_and_is_listed_for_both_sides() {
    let mut w = World::new([]);
    let owner = online(&mut w, 1);
    let applicant = online(&mut w, 2);
    let group = create(&mut w, owner, "Tigers");

    let out = w.apply(Command::ApplyToGroupLedBy {
        conn: applicant,
        leader: ProfileId(1),
        at: 1_700_000_000,
    });
    assert_eq!(sent_to(&out, applicant), vec![Message::GroupApplied]);
    assert_eq!(
        out.events,
        vec![Event::GroupApplied {
            group,
            user: UserId(2),
            at: 1_700_000_000
        }]
    );

    w.apply(Command::Disconnected { conn: applicant });
    let incoming = requests(&mut w, owner, RequestDirection::Incoming);
    assert_eq!(incoming.len(), 1);
    assert_eq!(incoming[0].kind, GroupRequestKind::Application);
    assert_eq!(
        incoming[0].profile,
        ProfileId(2),
        "the applicant, whose id the answer names"
    );
    assert_eq!(incoming[0].group_name, "Tigers");
    assert_eq!(incoming[0].at, 1_700_000_000);

    let applicant = online(&mut w, 2);
    let outgoing = requests(&mut w, applicant, RequestDirection::Outgoing);
    assert_eq!(outgoing.len(), 1);
    assert_eq!(
        outgoing[0].profile,
        ProfileId(1),
        "the owner, by whom the clan is named"
    );

    let out = w.apply(Command::AnswerGroupRequests {
        conn: owner,
        requests: vec![GroupRequestRef {
            kind: GroupRequestKind::Application,
            profile: ProfileId(2),
        }],
        accept: true,
    });
    assert_eq!(
        sent_to(&out, owner)[0],
        Message::GroupRequestsAnswered { accepted: true }
    );
    assert!(out.events.contains(&Event::GroupApplicationClosed {
        group,
        user: UserId(2)
    }));
    assert!(out.events.contains(&Event::GroupJoined {
        group,
        user: UserId(2)
    }));
    assert!(requests(&mut w, owner, RequestDirection::Incoming).is_empty());
    let (found, _) = describe(&mut w, applicant, GroupSelect::Own, GroupView::Roster);
    assert_eq!(found[0].members.len(), 2);
}

#[test]
fn an_invitation_reaches_an_offline_player_and_accepting_it_ends_the_rest() {
    let mut w = World::new([]);
    let tigers = online(&mut w, 1);
    let lions = online(&mut w, 3);
    let invitee = online(&mut w, 2);
    let tigers_group = create(&mut w, tigers, "Tigers");
    let lions_group = create(&mut w, lions, "Lions");
    w.apply(Command::Disconnected { conn: invitee });

    for (conn, group) in [(tigers, tigers_group), (lions, lions_group)] {
        let out = w.apply(Command::OfferGroupPlace {
            conn,
            profile: ProfileId(2),
            at: 5,
        });
        assert_eq!(sent_to(&out, conn), vec![Message::GroupPlaceOffered]);
        assert!(out.events.iter().any(
            |e| matches!(e, Event::GroupInvited { group: g, user: UserId(2), .. } if *g == group)
        ));
    }
    let again = w.apply(Command::OfferGroupPlace {
        conn: tigers,
        profile: ProfileId(2),
        at: 6,
    });
    assert_eq!(
        rejection(&again),
        Some((Operation::OfferGroupPlace, Reject::RequestPending))
    );
    assert_eq!(
        requests(&mut w, tigers, RequestDirection::Outgoing)[0].profile,
        ProfileId(2)
    );

    let invitee = online(&mut w, 2);
    let incoming = requests(&mut w, invitee, RequestDirection::Incoming);
    assert_eq!(
        incoming.iter().map(|r| r.profile).collect::<Vec<_>>(),
        vec![ProfileId(1), ProfileId(3)]
    );
    assert!(incoming
        .iter()
        .all(|r| r.kind == GroupRequestKind::Invitation));

    let out = w.apply(Command::AnswerGroupOffer {
        conn: invitee,
        leader: ProfileId(1),
        accept: true,
    });
    assert_eq!(sent_to(&out, invitee)[0], Message::GroupOfferAnswered);
    assert!(out.events.contains(&Event::GroupJoined {
        group: tigers_group,
        user: UserId(2)
    }));
    assert!(out.events.contains(&Event::GroupInvitationClosed {
        group: lions_group,
        user: UserId(2)
    }));
    assert!(requests(&mut w, invitee, RequestDirection::Incoming).is_empty());
    assert!(requests(&mut w, lions, RequestDirection::Outgoing).is_empty());
}

#[test]
fn an_invitation_can_be_withdrawn_and_declined() {
    let mut w = World::new([]);
    let owner = online(&mut w, 1);
    let other = online(&mut w, 2);
    let group = create(&mut w, owner, "Tigers");

    w.apply(Command::OfferGroupPlace {
        conn: owner,
        profile: ProfileId(2),
        at: 0,
    });
    let out = w.apply(Command::WithdrawGroupOffer {
        conn: owner,
        profile: ProfileId(2),
    });
    assert_eq!(sent_to(&out, owner), vec![Message::GroupOfferWithdrawn]);
    assert_eq!(
        out.events,
        vec![Event::GroupInvitationClosed {
            group,
            user: UserId(2)
        }]
    );

    w.apply(Command::OfferGroupPlace {
        conn: owner,
        profile: ProfileId(2),
        at: 0,
    });
    let out = w.apply(Command::AnswerGroupRequests {
        conn: other,
        requests: vec![GroupRequestRef {
            kind: GroupRequestKind::Invitation,
            profile: ProfileId(1),
        }],
        accept: false,
    });
    assert_eq!(
        sent_to(&out, other),
        vec![Message::GroupRequestsAnswered { accepted: false }]
    );
    assert_eq!(
        out.events,
        vec![Event::GroupInvitationClosed {
            group,
            user: UserId(2)
        }]
    );

    // Nothing left to answer: every entry failing is a refusal, named for the
    // direction the batch went.
    let out = w.apply(Command::AnswerGroupRequests {
        conn: other,
        requests: vec![GroupRequestRef {
            kind: GroupRequestKind::Invitation,
            profile: ProfileId(1),
        }],
        accept: false,
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::DeclineGroupRequests, Reject::NoSuchRequest))
    );
}

#[test]
fn the_owner_leaving_ends_the_clan_and_a_member_leaving_does_not() {
    let mut w = World::new([]);
    let owner = online(&mut w, 1);
    let member = online(&mut w, 2);
    let group = create(&mut w, owner, "Tigers");
    w.apply(Command::OfferGroupPlace {
        conn: owner,
        profile: ProfileId(2),
        at: 0,
    });
    w.apply(Command::AnswerGroupOffer {
        conn: member,
        leader: ProfileId(1),
        accept: true,
    });

    let out = w.apply(Command::LeaveGroupLedBy {
        conn: member,
        leader: ProfileId(1),
    });
    assert_eq!(sent_to(&out, member)[0], Message::GroupLeft);
    assert!(out.events.contains(&Event::GroupLeft {
        group,
        user: UserId(2)
    }));

    let out = w.apply(Command::LeaveGroupLedBy {
        conn: owner,
        leader: ProfileId(1),
    });
    assert_eq!(sent_to(&out, owner)[0], Message::GroupDisbanded);
    assert!(out.events.contains(&Event::GroupDisbanded {
        group,
        by: UserId(1)
    }));
    assert!(describe(
        &mut w,
        owner,
        GroupSelect::LedBy(vec![ProfileId(1)]),
        GroupView::Info
    )
    .0
    .is_empty());
}

#[test]
fn settings_are_the_leaders_and_their_event_carries_the_values() {
    let mut w = World::new([]);
    let owner = online(&mut w, 1);
    let other = online(&mut w, 2);
    let group = create(&mut w, owner, "Tigers");
    create(&mut w, other, "Lions");

    let out = w.apply(Command::SetGroupSettings {
        conn: owner,
        name: Some("Tigers FC".into()),
        recruiting: Some(1),
        comment: Some("friendly".into()),
    });
    assert_eq!(sent_to(&out, owner), vec![Message::GroupSettingsChanged]);
    assert_eq!(
        out.events,
        vec![Event::GroupDetailsChanged {
            group,
            name: Some("Tigers FC".into()),
            comment: "friendly".into(),
            recruiting: 1,
            recruit_comment: String::new(),
        }]
    );
    let taken = w.apply(Command::SetGroupSettings {
        conn: owner,
        name: Some("lions".into()),
        recruiting: None,
        comment: None,
    });
    assert_eq!(
        rejection(&taken),
        Some((Operation::SetGroupSettings, Reject::GroupNameTaken))
    );

    let (found, _) = describe(&mut w, owner, GroupSelect::Own, GroupView::Settings);
    assert_eq!(found[0].group.name, "Tigers FC");
    assert_eq!(found[0].group.comment, "friendly");
}

#[test]
fn a_search_pages_and_filters() {
    let mut w = World::new([]);
    for n in 1..=5 {
        let conn = online(&mut w, n);
        create(&mut w, conn, &format!("Club {n}"));
        if n % 2 == 1 {
            w.apply(Command::SetGroupSettings {
                conn,
                name: None,
                recruiting: Some(1),
                comment: None,
            });
        }
    }
    let asker = online(&mut w, 9);
    let search = |name: &str, recruiting_only, joined_only, offset, limit| GroupSelect::Search {
        name: name.into(),
        recruiting_only,
        joined_only,
        offset,
        limit,
    };
    let (page, total) = describe(
        &mut w,
        asker,
        search("", false, false, 1, 2),
        GroupView::Listing,
    );
    assert_eq!(total, 5);
    assert_eq!(
        page.iter()
            .map(|g| g.group.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Club 2", "Club 3"]
    );
    assert_eq!(
        describe(
            &mut w,
            asker,
            search("club", true, false, 0, 10),
            GroupView::Listing
        )
        .1,
        3
    );
    assert_eq!(
        describe(
            &mut w,
            asker,
            search("", false, true, 0, 10),
            GroupView::Listing
        )
        .1,
        0
    );
    assert_eq!(
        describe(
            &mut w,
            ConnId(10),
            search("", false, true, 0, 10),
            GroupView::Listing
        )
        .1,
        1
    );
}

#[test]
fn joining_without_approval_ends_what_the_player_was_waiting_on() {
    let mut w = World::new([]);
    let a = online(&mut w, 1);
    let b = online(&mut w, 2);
    let player = online(&mut w, 3);
    let first = create(&mut w, a, "First");
    let second = create(&mut w, b, "Second");
    w.apply(Command::ApplyToGroupLedBy {
        conn: player,
        leader: ProfileId(1),
        at: 1,
    });

    let out = w.apply(Command::JoinGroup {
        conn: player,
        group: second,
    });
    assert_eq!(
        sent_to(&out, player)[0],
        Message::GroupEntered { group: second }
    );
    assert!(out.events.contains(&Event::GroupApplicationClosed {
        group: first,
        user: UserId(3)
    }));
    assert!(out.events.contains(&Event::GroupJoined {
        group: second,
        user: UserId(3)
    }));
    assert!(requests(&mut w, a, RequestDirection::Incoming).is_empty());

    let again = w.apply(Command::JoinGroup {
        conn: player,
        group: first,
    });
    assert_eq!(
        rejection(&again),
        Some((Operation::JoinGroup, Reject::AlreadyInGroup))
    );
}

#[test]
fn founding_a_group_sets_its_description_in_the_same_step() {
    let mut w = World::new([]);
    let a = online(&mut w, 1);
    let out = w.apply(Command::FoundGroup {
        conn: a,
        name: "House".into(),
        comment: "hello".into(),
    });
    let Some(Message::GroupCreated { group }) = sent_to(&out, a).first().cloned() else {
        panic!("{out:?}")
    };
    assert!(out
        .events
        .iter()
        .any(|e| matches!(e, Event::GroupDetailsChanged { comment, .. } if comment == "hello")));

    // A refused one leaves the group the player already has alone.
    let refused = w.apply(Command::FoundGroup {
        conn: a,
        name: "Other".into(),
        comment: "overwritten".into(),
    });
    assert!(refused.events.is_empty());
    let (found, _) = describe(&mut w, a, GroupSelect::Ids(vec![group]), GroupView::Info);
    assert_eq!(found[0].group.comment, "hello");
}

/// Groups are one store for every title, but a list shows only the asker's
/// title: a PES 2021 clan turned up in a PES 2013 community search (observed).
#[test]
fn a_group_is_listed_only_to_its_own_title() {
    let mut w = World::new([]);
    let clan_owner = online(&mut w, 1);
    create(&mut w, clan_owner, "Clan2021");

    let conn = ConnId(990);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes2013,
    });
    w.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(99),
            display_name: Name::new("user99"),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(
            ProfileId(99),
            UserId(99),
            Name::new("player99"),
        )],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(99),
    });
    create(&mut w, conn, "Commu2013");

    let search = GroupSelect::Search {
        name: String::new(),
        recruiting_only: false,
        joined_only: false,
        offset: 0,
        limit: 50,
    };
    let names = |w: &mut World, c: ConnId| -> Vec<String> {
        match sent_to(
            &w.apply(Command::DescribeGroups {
                conn: c,
                select: search.clone(),
                view: GroupView::Listing,
            }),
            c,
        )
        .first()
        {
            Some(Message::GroupRecords { groups, total, .. }) => {
                assert_eq!(*total, groups.len());
                groups.iter().map(|g| g.group.name.clone()).collect()
            }
            other => panic!("expected records, got {other:?}"),
        }
    };
    assert_eq!(names(&mut w, conn), ["Commu2013"]);
    assert_eq!(names(&mut w, clan_owner), ["Clan2021"]);
}

#[test]
fn a_member_who_chose_a_profile_by_name_is_on_the_member_list() {
    let mut w = World::new([]);
    let a = online(&mut w, 1);
    let group = create(&mut w, a, "Twelves");
    // The lobby service's selection, not the login service's.
    let b = ConnId(20);
    w.apply(Command::Connected {
        conn: b,
        title: pes_proto::Title::Pes2021,
    });
    w.apply(Command::Authenticated {
        conn: b,
        account: Account {
            id: UserId(2),
            display_name: Name::new("user2"),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(ProfileId(2), UserId(2), Name::new("Zara"))],
    });
    w.apply(Command::SelectProfileNamed {
        conn: b,
        name: "zara".into(),
    });
    w.apply(Command::JoinGroup { conn: b, group });

    let (groups, _) = describe(&mut w, b, GroupSelect::Ids(vec![group]), GroupView::Roster);
    let names: Vec<&str> = groups[0].members.iter().map(|m| m.name.as_str()).collect();
    assert!(names.contains(&"Zara"), "{names:?}");
}

#[test]
fn a_clan_record_is_its_members_matches_added_together() {
    use pes_world::records::PlayerStats;
    let mut w = World::new([]);
    let owner = online(&mut w, 1);
    let member = online(&mut w, 2);
    let _ = member;
    create(&mut w, owner, "Reds");
    let mut a = PlayerStats {
        played: 3,
        won: 2,
        lost: 1,
        goals_for: 5,
        goals_against: 2,
        win_streak: 1,
        best_win_streak: 2,
        ..Default::default()
    };
    a.standing.division = 4;
    w.records_mut().restore_stats([(ProfileId(1), a)]);
    let (groups, _) = describe(&mut w, owner, GroupSelect::Own, GroupView::Info);
    let s = groups[0].stats;
    assert_eq!((s.played, s.won, s.drawn, s.lost), (3, 2, 0, 1));
    assert_eq!((s.goals_for, s.goals_against), (5, 2));
    assert_eq!(s.standing.division, 4);
}
