//! Group actions from the web panel: the same group rules and the same
//! pushes to online members as a client's own action.

use pes_world::command::{Effect, Message};
use pes_world::groups::GroupRole;
use pes_world::ids::{ConnId, GroupId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::world::PanelGroupAction;
use pes_world::{Command, Event, Outcome, World};

fn online(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(u64::from(n) * 10);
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
    conn
}

fn panel(w: &mut World, by: Option<u32>, group: GroupId, action: PanelGroupAction) -> Outcome {
    w.apply(Command::PanelGroup {
        by: by.map(UserId),
        group,
        action,
    })
}

fn list_to(outcome: &Outcome, target: ConnId) -> Option<usize> {
    outcome.effects.iter().find_map(|e| match e {
        Effect::Send {
            conn,
            message: Message::GroupMemberList(rows),
        } if *conn == target => Some(rows.len()),
        _ => None,
    })
}

/// Group `g` led by user 1 with user 2 in it; user 3 is outside.
fn setup() -> (World, GroupId, [ConnId; 3]) {
    let mut w = World::new([]);
    let conns = [online(&mut w, 1), online(&mut w, 2), online(&mut w, 3)];
    let g = w.groups_mut().create(UserId(1), "Reds".into()).unwrap();
    w.groups_mut().apply(UserId(2), g).unwrap();
    w.groups_mut()
        .decide_applicant(UserId(1), UserId(2), true)
        .unwrap();
    (w, g, conns)
}

#[test]
fn approving_an_applicant_pushes_the_new_list_to_members() {
    let (mut w, g, [alice, bob, carol]) = setup();
    panel(&mut w, Some(3), g, PanelGroupAction::Apply);
    assert_eq!(w.group_board().groups[0].applicants.len(), 1);
    let out = panel(
        &mut w,
        Some(1),
        g,
        PanelGroupAction::Decide {
            applicant: UserId(3),
            accept: true,
        },
    );
    assert!(out
        .events
        .iter()
        .any(|e| matches!(e, Event::GroupJoined { user, .. } if *user == UserId(3))));
    for conn in [alice, bob, carol] {
        assert_eq!(list_to(&out, conn), Some(3));
    }
}

#[test]
fn a_kick_by_a_member_does_nothing_and_by_the_leader_empties_the_list() {
    let (mut w, g, [alice, bob, _]) = setup();
    let none = panel(
        &mut w,
        Some(2),
        g,
        PanelGroupAction::Kick { target: UserId(1) },
    );
    assert!(none.events.is_empty() && none.effects.is_empty());
    let out = panel(
        &mut w,
        Some(1),
        g,
        PanelGroupAction::Kick { target: UserId(2) },
    );
    assert!(out
        .events
        .iter()
        .any(|e| matches!(e, Event::GroupKicked { .. })));
    assert_eq!(list_to(&out, alice), Some(1));
    assert_eq!(list_to(&out, bob), Some(0));
}

#[test]
fn handover_moves_leadership_and_a_non_leader_cannot_disband() {
    let (mut w, g, _) = setup();
    let out = panel(
        &mut w,
        Some(1),
        g,
        PanelGroupAction::Handover { target: UserId(2) },
    );
    assert_eq!(out.events.len(), 2);
    let board = w.group_board();
    assert_eq!(board.groups[0].leader, UserId(2));
    let roles: Vec<_> = board.groups[0]
        .members
        .iter()
        .map(|m| (m.user.get(), m.role))
        .collect();
    assert_eq!(
        roles,
        vec![(2, GroupRole::Leader), (1, GroupRole::Recruiter)]
    );
    let none = panel(&mut w, Some(1), g, PanelGroupAction::Disband);
    assert!(none.events.is_empty());
    assert_eq!(w.group_board().groups.len(), 1);
}

#[test]
fn a_panel_user_cannot_act_on_another_group() {
    let (mut w, g, _) = setup();
    let other = w.groups_mut().create(UserId(3), "Blues".into()).unwrap();
    let none = panel(&mut w, Some(3), g, PanelGroupAction::Disband);
    assert!(none.events.is_empty());
    let none = panel(&mut w, Some(1), other, PanelGroupAction::Disband);
    assert!(none.events.is_empty());
    assert_eq!(w.group_board().groups.len(), 2);
}

#[test]
fn the_operator_renames_removes_and_disbands() {
    let (mut w, g, [alice, bob, _]) = setup();
    let out = panel(
        &mut w,
        None,
        g,
        PanelGroupAction::Rename {
            name: "Blues".into(),
        },
    );
    assert!(out
        .events
        .iter()
        .any(|e| matches!(e, Event::GroupDetailsChanged { name: Some(n), .. } if n == "Blues")));
    assert_eq!(w.group_board().groups[0].name, "Blues");
    let out = panel(
        &mut w,
        None,
        g,
        PanelGroupAction::Kick { target: UserId(2) },
    );
    assert_eq!(list_to(&out, bob), Some(0));
    let out = panel(&mut w, None, g, PanelGroupAction::Disband);
    assert!(out
        .events
        .iter()
        .any(|e| matches!(e, Event::GroupDisbanded { .. })));
    assert_eq!(list_to(&out, alice), Some(0));
    assert!(w.group_board().groups.is_empty());
}

#[test]
fn leaving_and_cancelling_follow_the_client_rules() {
    let (mut w, g, [_, bob, _]) = setup();
    let out = panel(&mut w, Some(2), g, PanelGroupAction::Leave);
    assert!(out
        .events
        .iter()
        .any(|e| matches!(e, Event::GroupLeft { .. })));
    assert_eq!(list_to(&out, bob), Some(0));
    // A leader with members cannot walk out.
    panel(&mut w, Some(2), g, PanelGroupAction::Apply);
    panel(
        &mut w,
        Some(1),
        g,
        PanelGroupAction::Decide {
            applicant: UserId(2),
            accept: true,
        },
    );
    let none = panel(&mut w, Some(1), g, PanelGroupAction::Leave);
    assert!(none.events.is_empty());
    let out = panel(&mut w, Some(3), g, PanelGroupAction::Apply);
    assert_eq!(out.events.len(), 1);
    let out = panel(&mut w, Some(3), g, PanelGroupAction::CancelApplication);
    assert!(matches!(
        out.events[0],
        Event::GroupApplicationClosed { .. }
    ));
}
