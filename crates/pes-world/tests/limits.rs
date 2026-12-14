//! Bounds on what one client can make the World hold or send.

use pes_world::command::{Effect, Event, Message};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, MailFolder, Name, Profile, PublicProfile, RelayPolicy};
use pes_world::records::{PlayerStats, RankOrder, RecordView};
use pes_world::world::{
    ANNOUNCE_BURST, ANNOUNCE_WINDOW_MS, MAX_MAIL_BODY_LEN, MAX_MAIL_SUBJECT_LEN,
    MAX_NOTICE_DATA_LEN, MAX_PUBLIC_PROFILE_TEXT_LEN, MAX_RANKING_PAGE,
};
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

fn authenticated(w: &mut World, n: u32, profiles: Vec<Profile>) -> ConnId {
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
        profiles,
    });
    conn
}

fn seated(w: &mut World, n: u32) -> ConnId {
    let conn = authenticated(
        w,
        n,
        vec![Profile::new(
            ProfileId(n as i32),
            UserId(n),
            Name::new(format!("p{n}")),
        )],
    );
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

fn events(out: &Outcome) -> &[Event] {
    &out.events
}

/// A name longer than a profile holds is taken, and freed, as the profile
/// holds it.
#[test]
fn a_long_profile_name_is_freed_when_its_profile_is() {
    let mut w = world();
    let a = authenticated(&mut w, 1, vec![]);
    let stem = "ABCDEFGHIJKLMNOP".repeat(3);
    let long = format!("{stem}QRS");
    w.apply(Command::CreateProfile {
        conn: a,
        slot: 0,
        name: long.clone(),
    });
    assert!(w.name_taken(&long));
    // The same forty-eight characters with a different tail would show as
    // the same name, so it is taken too.
    let b = authenticated(&mut w, 2, vec![]);
    let out = w.apply(Command::CreateProfile {
        conn: b,
        slot: 0,
        name: format!("{stem}xyz"),
    });
    assert!(events(&out).is_empty(), "{out:?}");
    w.apply(Command::DeleteProfile { conn: a, slot: 0 });
    assert!(!w.name_taken(&long), "the name outlived its profile");
    assert_eq!(w.taken_name_count(), 0);
}

#[test]
fn mail_is_capped_at_a_character_boundary() {
    let mut w = world();
    let (a, _b) = (seated(&mut w, 1), seated(&mut w, 2));
    let out = w.apply(Command::SendMail {
        conn: a,
        to: ProfileId(2),
        subject: "s".repeat(10_000),
        body: "é".repeat(10_000),
        sent_at: 1,
    });
    let (subject, body) = events(&out)
        .iter()
        .find_map(|e| match e {
            Event::MailSent { subject, body, .. } => Some((subject.clone(), body.clone())),
            _ => None,
        })
        .expect("sent");
    assert_eq!(subject.len(), MAX_MAIL_SUBJECT_LEN);
    assert!(body.len() <= MAX_MAIL_BODY_LEN && body.len() > MAX_MAIL_BODY_LEN - 2);
    assert!(body.chars().all(|c| c == 'é'));
    // Short mail is kept whole.
    let out = w.apply(Command::SendMail {
        conn: a,
        to: ProfileId(2),
        subject: "hi".into(),
        body: "there".into(),
        sent_at: 2,
    });
    assert!(events(&out).iter().any(
        |e| matches!(e, Event::MailSent { subject, body, .. } if subject == "hi" && body == "there")
    ));
}

/// A sender's folder keeps its newest mails, and storage hears of each copy
/// it drops.
#[test]
fn the_sent_folder_is_capped() {
    let mut w = world();
    let a = seated(&mut w, 1);
    let recipients: Vec<i32> = (2..=4).collect();
    for r in &recipients {
        seated(&mut w, *r as u32);
    }
    let mut dropped = 0;
    for i in 0..(pes_world::mail::MAX_SENT + 20) {
        let to = ProfileId(recipients[i % recipients.len()]);
        let out = w.apply(Command::SendMail {
            conn: a,
            to,
            subject: "s".into(),
            body: "b".into(),
            sent_at: i as u64,
        });
        dropped += events(&out)
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Event::MailDeleted {
                        folder: MailFolder::Sent,
                        ..
                    }
                )
            })
            .count();
    }
    assert_eq!(dropped, 20);
    let out = w.apply(Command::ListMail {
        conn: a,
        folder: MailFolder::Sent,
    });
    let listed = out.effects.iter().find_map(|e| match e {
        Effect::Send {
            message: Message::MailList { mails, .. },
            ..
        } => Some(mails.len()),
        _ => None,
    });
    assert_eq!(listed, Some(pes_world::mail::MAX_SENT));
}

#[test]
fn a_public_profile_and_a_notice_are_capped() {
    let mut w = world();
    let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
    let out = w.apply(Command::SetPublicProfile {
        conn: a,
        profile: PublicProfile {
            favourite_team: "t".into(),
            favourite_player: "p".into(),
            intro: "x".repeat(5000),
        },
    });
    assert!(events(&out).iter().any(
        |e| matches!(e, Event::PublicProfileChanged { intro, favourite_team, .. }
        if intro.len() == MAX_PUBLIC_PROFILE_TEXT_LEN && favourite_team == "t")
    ));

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
    let out = w.apply(Command::SendNotice {
        conn: a,
        to: vec![ProfileId(2)],
        data: "d".repeat(100_000),
        channel: Default::default(),
    });
    let data = out.effects.iter().find_map(|e| match e {
        Effect::Broadcast {
            message: Message::NoticeReceived { data, .. },
            ..
        } => Some(data.len()),
        _ => None,
    });
    assert_eq!(data, Some(MAX_NOTICE_DATA_LEN));
}

/// A password is capped the same way on both sides, so a long one still
/// lets the right player in.
#[test]
fn a_long_room_password_still_admits() {
    let mut w = world();
    let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
    let password = "k".repeat(500);
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: Some(password.clone()),
        capacity: None,
    });
    let out = w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: Some(password),
    });
    assert!(
        out.effects.iter().any(|e| matches!(
            e,
            Effect::Send {
                message: Message::RoomJoined { .. },
                ..
            }
        )),
        "{out:?}"
    );
}

#[test]
fn a_ranking_page_is_capped() {
    let mut w = world();
    let a = seated(&mut w, 1);
    w.records_mut().restore_stats((1..=300).map(|p| {
        (
            ProfileId(p),
            PlayerStats {
                played: 1,
                won: 1,
                ..Default::default()
            },
        )
    }));
    w.records_mut().restore_titles(
        (1..=300).map(|p| (ProfileId(p), pes_proto::Title::Pes2013.as_str().to_string())),
    );
    let out = w.apply(Command::GetRanking {
        conn: a,
        from: 0,
        count: 100_000,
        around: None,
        order: RankOrder::Points,
    });
    let entries = out.effects.iter().find_map(|e| match e {
        Effect::Send {
            message: Message::Ranking(r),
            ..
        } => Some(r.entries.len()),
        _ => None,
    });
    assert_eq!(entries, Some(MAX_RANKING_PAGE as usize));
    let out = w.apply(Command::GetRanking {
        conn: a,
        from: 0,
        count: 10,
        around: None,
        order: RankOrder::Points,
    });
    assert!(
        matches!(out.effects.as_slice(), [Effect::Send { message: Message::Ranking(r), .. }] if r.entries.len() == 10)
    );
    let _ = RecordView::Profile;
}

/// A room renamed over and over reaches the lobby a bounded number of times
/// per window, and an announcement that changes nothing reaches it not at all.
#[test]
fn a_room_is_announced_a_bounded_number_of_times() {
    let mut w = world();
    let (owner, watcher) = (seated(&mut w, 1), seated(&mut w, 2));
    w.apply(Command::CreateRoom {
        conn: owner,
        name: "r0".into(),
        password: None,
        capacity: None,
    });
    let heard = |out: &Outcome| {
        out.effects.iter().any(
            |e| matches!(e, Effect::Broadcast { conns, message: Message::RoomUpdated(_) } if conns.contains(&watcher)),
        )
    };
    assert!(heard(&w.apply(Command::AnnounceRoom {
        conn: owner,
        at_ms: 1_000
    })));
    assert!(
        !heard(&w.apply(Command::AnnounceRoom {
            conn: owner,
            at_ms: 1_001
        })),
        "nothing changed"
    );
    let mut announced = 1;
    for i in 1..50 {
        w.apply(Command::SetRoomName {
            conn: owner,
            name: format!("r{i}"),
            password: None,
        });
        if heard(&w.apply(Command::AnnounceRoom {
            conn: owner,
            at_ms: 1_002 + i,
        })) {
            announced += 1;
        }
    }
    assert_eq!(announced, ANNOUNCE_BURST);
    w.apply(Command::SetRoomName {
        conn: owner,
        name: "later".into(),
        password: None,
    });
    assert!(heard(&w.apply(Command::AnnounceRoom {
        conn: owner,
        at_ms: 1_000 + ANNOUNCE_WINDOW_MS
    })));
}
