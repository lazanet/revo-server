//! Follows, match rejects, the public profile, player cards, mail, and the
//! friend list with its requests, in the World.
//!
//! What these guard is that each change is an event (so it reaches storage and
//! can be restored) and that each read is answered from what the World holds,
//! including for a player who is no longer connected.

use pes_world::command::{Effect, Message, Operation, Reject};
use pes_world::ids::{ConnId, LobbyId, MailId, ProfileId, UserId};
use pes_world::model::{
    Account, MailFolder, Name, Profile, PublicProfile, RejectList::*, RelayPolicy,
};
use pes_world::{Command, Event, LobbyConfig, Outcome, World};

fn world() -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Lobby".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes2021,
    }])
}

/// Connection `n`, account `n`, profile `n`, profile selected.
fn online(w: &mut World, n: u32) -> ConnId {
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
            Name::new(format!("player{n}")),
        )],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n as i32),
    });
    conn
}

fn to(outcome: &Outcome, target: ConnId) -> Vec<Message> {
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

fn pid(n: i32) -> ProfileId {
    ProfileId(n)
}

#[test]
fn a_follow_is_evented_and_shows_on_both_cards() {
    let mut w = world();
    let (a, b) = (online(&mut w, 1), online(&mut w, 2));
    let out = w.apply(Command::UpdateFollows {
        conn: a,
        follow: vec![pid(2)],
        unfollow: vec![],
    });
    assert_eq!(to(&out, a), vec![Message::FollowsUpdated]);
    assert_eq!(
        out.events,
        vec![Event::PlayerFollowed {
            by: UserId(1),
            target: UserId(2)
        }]
    );

    let card = w.apply(Command::GetPlayerCard {
        conn: a,
        profile: pid(2),
    });
    let Message::PlayerCard(card) = &to(&card, a)[0] else {
        panic!("{card:?}")
    };
    assert!(card.following);
    assert_eq!(card.followers, 1);
    assert_eq!(card.name.as_str(), "player2");

    let theirs = w.apply(Command::GetPlayerCard {
        conn: b,
        profile: pid(1),
    });
    let Message::PlayerCard(theirs) = &to(&theirs, b)[0] else {
        panic!()
    };
    assert!(!theirs.following, "following is one way");
    assert_eq!(theirs.followers, 0);
}

#[test]
fn a_coop_profile_is_the_players_card_under_its_own_message() {
    let mut w = world();
    let (a, _b) = (online(&mut w, 1), online(&mut w, 2));
    w.apply(Command::UpdateFollows {
        conn: a,
        follow: vec![pid(2)],
        unfollow: vec![],
    });
    let out = w.apply(Command::GetCoopProfile {
        conn: a,
        profile: pid(2),
    });
    let Message::CoopProfile(card) = &to(&out, a)[0] else {
        panic!("{out:?}")
    };
    assert!(card.following);
    assert_eq!(card.followers, 1);
    assert_eq!(card.name.as_str(), "player2");

    let own = w.apply(Command::GetCoopProfile {
        conn: a,
        profile: pid(0),
    });
    let Message::CoopProfile(own) = &to(&own, a)[0] else {
        panic!("{own:?}")
    };
    assert_eq!(own.profile, pid(1));

    let missing = w.apply(Command::GetCoopProfile {
        conn: a,
        profile: pid(99),
    });
    assert_eq!(
        rejection(&missing).map(|r| r.0),
        Some(Operation::GetCoopProfile)
    );
}

#[test]
fn a_follow_outlives_the_followed_players_connection() {
    let mut w = world();
    let (a, b) = (online(&mut w, 1), online(&mut w, 2));
    w.apply(Command::UpdateFollows {
        conn: a,
        follow: vec![pid(2)],
        unfollow: vec![],
    });
    w.apply(Command::Disconnected { conn: b });
    let list = w.apply(Command::ListFollows { conn: a });
    let Message::FollowList(entries) = &to(&list, a)[0] else {
        panic!("{list:?}")
    };
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].profile, pid(2));
    assert!(!entries[0].online);

    // Unfollowing somebody who is gone works, through the directory.
    let out = w.apply(Command::UpdateFollows {
        conn: a,
        follow: vec![],
        unfollow: vec![pid(2)],
    });
    assert_eq!(
        out.events,
        vec![Event::PlayerUnfollowed {
            by: UserId(1),
            target: UserId(2)
        }]
    );
}

#[test]
fn a_lock_is_evented_only_when_it_changes() {
    let mut w = world();
    let a = online(&mut w, 1);
    online(&mut w, 2);
    let refused = w.apply(Command::LockFollow {
        conn: a,
        profile: pid(2),
        locked: true,
    });
    assert_eq!(
        rejection(&refused),
        Some((Operation::LockFollow, Reject::NotFollowing))
    );
    w.apply(Command::UpdateFollows {
        conn: a,
        follow: vec![pid(2)],
        unfollow: vec![],
    });
    let out = w.apply(Command::LockFollow {
        conn: a,
        profile: pid(2),
        locked: true,
    });
    assert_eq!(
        out.events,
        vec![Event::FollowLockChanged {
            by: UserId(1),
            target: UserId(2),
            locked: true
        }]
    );
    let again = w.apply(Command::LockFollow {
        conn: a,
        profile: pid(2),
        locked: true,
    });
    assert!(again.events.is_empty());
    assert_eq!(to(&again, a), vec![Message::FollowLocked]);
    let list = w.apply(Command::ListFollows { conn: a });
    let Message::FollowList(entries) = &to(&list, a)[0] else {
        panic!()
    };
    assert!(entries[0].locked);
}

#[test]
fn a_follow_batch_naming_a_stranger_changes_nothing() {
    let mut w = world();
    let a = online(&mut w, 1);
    online(&mut w, 2);
    let out = w.apply(Command::UpdateFollows {
        conn: a,
        follow: vec![pid(2), pid(99)],
        unfollow: vec![],
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::UpdateFollows, Reject::PlayerNotHere))
    );
    assert!(out.events.is_empty());
    let self_follow = w.apply(Command::UpdateFollows {
        conn: a,
        follow: vec![pid(1)],
        unfollow: vec![],
    });
    assert_eq!(
        rejection(&self_follow),
        Some((Operation::UpdateFollows, Reject::CannotTargetSelf))
    );
}

#[test]
fn match_rejects_are_evented_listed_and_keep_a_pairing_apart() {
    let mut w = world();
    let (a, b) = (online(&mut w, 1), online(&mut w, 2));
    let out = w.apply(Command::UpdateMatchRejects {
        conn: a,
        list: Match,
        reject: vec![pid(2)],
        accept: vec![],
    });
    assert_eq!(
        out.events,
        vec![Event::MatchRejectAdded {
            by: UserId(1),
            target: UserId(2),
            list: Match
        }]
    );
    let Message::MatchRejectsUpdated { entries, .. } = &to(&out, a)[0] else {
        panic!("{out:?}")
    };
    assert_eq!(
        entries.iter().map(|e| e.profile).collect::<Vec<_>>(),
        vec![pid(2)]
    );
    let coop = w.apply(Command::ListMatchRejects {
        conn: a,
        list: Coop,
    });
    assert_eq!(
        to(&coop, a),
        vec![Message::MatchRejectList {
            list: Coop,
            entries: vec![]
        }],
        "lists are separate"
    );

    // Both search; neither may be paired with the other.
    for conn in [a, b] {
        w.apply(Command::JoinLobby {
            conn,
            lobby: LobbyId(1),
        });
    }
    let criteria = pes_world::model::QuickMatchCriteria {
        minutes: 10,
        similar_rating: false,
        chat: true,
        mode: 0,
        unranked: false,
    };
    w.apply(Command::QuickMatch { conn: a, criteria });
    let second = w.apply(Command::QuickMatch { conn: b, criteria });
    let paired = second.effects.iter().any(|e| {
        matches!(
            e,
            Effect::Send {
                message: Message::QuickMatchPaired { .. },
                ..
            } | Effect::Broadcast {
                message: Message::QuickMatchPaired { .. },
                ..
            }
        )
    });
    assert!(!paired, "a refused pair was matched: {:?}", second.effects);

    let out = w.apply(Command::UpdateMatchRejects {
        conn: a,
        list: Match,
        reject: vec![],
        accept: vec![pid(2)],
    });
    assert_eq!(
        out.events,
        vec![Event::MatchRejectRemoved {
            by: UserId(1),
            target: UserId(2),
            list: Match
        }]
    );
    let list = w.apply(Command::ListMatchRejects {
        conn: a,
        list: Match,
    });
    assert_eq!(
        to(&list, a),
        vec![Message::MatchRejectList {
            list: Match,
            entries: vec![]
        }]
    );
}

#[test]
fn the_public_profile_is_evented_and_shown_on_the_card() {
    let mut w = world();
    let (a, b) = (online(&mut w, 1), online(&mut w, 2));
    let public = PublicProfile {
        favourite_team: "Team".into(),
        favourite_player: "Player".into(),
        intro: "hello".into(),
    };
    let out = w.apply(Command::SetPublicProfile {
        conn: a,
        profile: public.clone(),
    });
    assert_eq!(to(&out, a), vec![Message::PublicProfileSet]);
    assert_eq!(
        out.events,
        vec![Event::PublicProfileChanged {
            profile: pid(1),
            favourite_team: "Team".into(),
            favourite_player: "Player".into(),
            intro: "hello".into(),
        }]
    );
    w.apply(Command::Disconnected { conn: a });
    let card = w.apply(Command::GetPlayerCard {
        conn: b,
        profile: pid(1),
    });
    let Message::PlayerCard(card) = &to(&card, b)[0] else {
        panic!("{card:?}")
    };
    assert_eq!(card.public, public, "readable after its owner left");
    assert!(!card.online);
}

#[test]
fn a_restored_public_profile_is_what_the_card_shows() {
    let mut w = world();
    let b = online(&mut w, 2);
    w.restore_directory([(UserId(1), pid(1), "player1".to_string())]);
    let public = PublicProfile {
        intro: "stored".into(),
        ..Default::default()
    };
    w.restore_public_profiles([(pid(1), public.clone())]);
    let card = w.apply(Command::GetPlayerCard {
        conn: b,
        profile: pid(1),
    });
    let Message::PlayerCard(card) = &to(&card, b)[0] else {
        panic!("{card:?}")
    };
    assert_eq!(card.public, public);
}

#[test]
fn mail_is_delivered_now_or_kept_for_later() {
    let mut w = world();
    let (a, b) = (online(&mut w, 1), online(&mut w, 2));
    let out = w.apply(Command::SendMail {
        conn: a,
        to: pid(2),
        subject: "hi".into(),
        body: "there".into(),
        sent_at: 100,
    });
    let Message::MailSent { mail } = to(&out, a)[0] else {
        panic!("{out:?}")
    };
    assert!(
        matches!(&out.events[..], [Event::MailSent { from, to, sent_at: 100, .. }]
        if *from == pid(1) && *to == pid(2))
    );
    let Message::MailReceived(pushed) = &to(&out, b)[0] else {
        panic!("not pushed: {out:?}")
    };
    assert_eq!(pushed.id, mail);
    assert_eq!(pushed.from_name.as_str(), "player1");

    // The recipient leaves; a second mail waits for them.
    w.apply(Command::Disconnected { conn: b });
    let later = w.apply(Command::SendMail {
        conn: a,
        to: pid(2),
        subject: "2".into(),
        body: "".into(),
        sent_at: 200,
    });
    assert_eq!(later.effects.len(), 1, "nobody to push to: {later:?}");
    let b = online(&mut w, 2);
    let inbox = w.apply(Command::ListMail {
        conn: b,
        folder: MailFolder::Inbox,
    });
    let Message::MailList { mails, .. } = &to(&inbox, b)[0] else {
        panic!()
    };
    assert_eq!(
        mails.iter().map(|m| m.subject.as_str()).collect::<Vec<_>>(),
        vec!["2", "hi"]
    );
    let old = w.apply(Command::ListInbox { conn: b });
    let Message::InboxList(entries) = &to(&old, b)[0] else {
        panic!()
    };
    assert_eq!(
        entries.len(),
        2,
        "the older inbox command sees the same mail"
    );
}

#[test]
fn deleting_mail_removes_one_copy_and_is_evented() {
    let mut w = world();
    let (a, b) = (online(&mut w, 1), online(&mut w, 2));
    let out = w.apply(Command::SendMail {
        conn: a,
        to: pid(2),
        subject: "s".into(),
        body: "b".into(),
        sent_at: 1,
    });
    let Message::MailSent { mail } = to(&out, a)[0] else {
        panic!()
    };
    let del = w.apply(Command::DeleteMail {
        conn: b,
        folder: MailFolder::Inbox,
        mail,
    });
    assert_eq!(
        del.events,
        vec![Event::MailDeleted {
            mail,
            folder: MailFolder::Inbox
        }]
    );
    let sent = w.apply(Command::ReadMail {
        conn: a,
        folder: MailFolder::Sent,
        mail,
    });
    assert!(
        matches!(&to(&sent, a)[0], Message::MailDetail { .. }),
        "the sender's copy is still there"
    );
    let gone = w.apply(Command::ReadMail {
        conn: b,
        folder: MailFolder::Inbox,
        mail,
    });
    assert_eq!(
        rejection(&gone),
        Some((Operation::ReadMail, Reject::NoSuchMail))
    );
    let bogus = w.apply(Command::DeleteMail {
        conn: b,
        folder: MailFolder::Inbox,
        mail: MailId(999),
    });
    assert_eq!(
        rejection(&bogus),
        Some((Operation::DeleteMail, Reject::NoSuchMail))
    );
}

#[test]
fn mail_to_nobody_is_refused() {
    let mut w = world();
    let a = online(&mut w, 1);
    let out = w.apply(Command::SendMail {
        conn: a,
        to: pid(42),
        subject: "".into(),
        body: "".into(),
        sent_at: 0,
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::SendMail, Reject::PlayerNotHere))
    );
}

#[test]
fn the_social_overview_carries_requests_in_both_directions() {
    let mut w = world();
    let (a, b, c) = (online(&mut w, 1), online(&mut w, 2), online(&mut w, 3));
    w.apply(Command::AddFriend {
        conn: a,
        profile: pid(2),
    });
    w.apply(Command::AddFriend {
        conn: c,
        profile: pid(1),
    });
    let out = w.apply(Command::ListSocial { conn: a });
    let Message::SocialOverview {
        friends,
        sent,
        received,
    } = &to(&out, a)[0]
    else {
        panic!("{out:?}")
    };
    assert!(friends.is_empty());
    assert_eq!(
        sent.iter().map(|e| e.profile).collect::<Vec<_>>(),
        vec![pid(2)]
    );
    assert_eq!(
        received.iter().map(|e| e.profile).collect::<Vec<_>>(),
        vec![pid(3)]
    );

    w.apply(Command::RespondToFriendRequest {
        conn: b,
        accept: true,
    });
    let out = w.apply(Command::ListSocial { conn: a });
    let Message::SocialOverview { friends, sent, .. } = &to(&out, a)[0] else {
        panic!()
    };
    assert_eq!(
        friends.iter().map(|e| e.profile).collect::<Vec<_>>(),
        vec![pid(2)]
    );
    assert!(sent.is_empty());
}
