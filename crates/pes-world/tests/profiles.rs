//! Creating and deleting profiles.
//!
//! Behaviour probed against the recorded session: an account holds three fixed
//! slots, creation names one, a duplicate name is refused with a distinct code,
//! and deletion clears the slot.

use pes_world::command::{Command, Event, Message, Operation, Reject};
use pes_world::ids::{ConnId, ProfileId, UserId};
use pes_world::model::RelayPolicy;
use pes_world::model::{Account, Name, Profile, PROFILE_SLOTS};
use pes_world::{Outcome, World};

const CONN: ConnId = ConnId(1);
const OTHER: ConnId = ConnId(2);

fn world() -> World {
    let mut w = World::new([]);
    w.apply(Command::Connected {
        conn: CONN,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Connected {
        conn: OTHER,
        title: pes_proto::Title::Pes6,
    });
    w
}

fn account(id: u32) -> Account {
    Account {
        id: UserId(id),
        display_name: Name::new(format!("user{id}")),
        external_id: None,
        relay: RelayPolicy::Direct,
    }
}

fn authenticate(w: &mut World, conn: ConnId, id: u32, profiles: Vec<Profile>) {
    w.apply(Command::Authenticated {
        conn,
        account: account(id),
        profiles,
    });
}

fn create(w: &mut World, conn: ConnId, slot: u8, name: &str) -> Outcome {
    w.apply(Command::CreateProfile {
        conn,
        slot,
        name: name.to_string(),
    })
}

fn rejection(outcome: &Outcome) -> Option<(Operation, Reject)> {
    outcome.effects.iter().find_map(|e| match e {
        pes_world::command::Effect::Send {
            message: Message::Rejected { operation, reason },
            ..
        } => Some((*operation, *reason)),
        _ => None,
    })
}

#[test]
fn naming_an_empty_slot_creates_a_profile() {
    let mut w = world();
    authenticate(&mut w, CONN, 1, vec![]);

    let out = create(&mut w, CONN, 0, "Striker");
    let created = out.effects.iter().find_map(|e| match e {
        pes_world::command::Effect::Send {
            message: Message::ProfileCreated { profile, slot },
            ..
        } => Some((profile.clone(), *slot)),
        _ => None,
    });
    let (profile, slot) = created.expect("a profile was created");
    assert_eq!(slot, 0);
    assert_eq!(profile.name.as_str(), "Striker");
    assert_eq!(profile.user, UserId(1));
    assert_eq!(profile.points, 0, "a new profile starts at zero");
}

#[test]
fn creation_records_an_event_for_the_projector() {
    // Profiles are the first thing the domain creates that has to outlive the
    // process, so the write path matters as much as the reply.
    let mut w = world();
    authenticate(&mut w, CONN, 7, vec![]);
    let out = create(&mut w, CONN, 1, "Keeper");

    let event = out.events.first().expect("an event was recorded");
    match event {
        Event::ProfileCreated { user, name, .. } => {
            assert_eq!(*user, UserId(7));
            assert_eq!(name, "Keeper");
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

#[test]
fn a_name_another_account_holds_is_refused() {
    // Probed live: the recorded session answers this with 0xfffffefc rather than a
    // generic failure, so it has its own reason.
    let mut w = world();
    authenticate(&mut w, CONN, 1, vec![]);
    authenticate(&mut w, OTHER, 2, vec![]);

    create(&mut w, CONN, 0, "Taken");
    let out = create(&mut w, OTHER, 0, "Taken");

    assert_eq!(
        rejection(&out),
        Some((Operation::CreateProfile, Reject::ProfileNameTaken))
    );
    assert!(out.events.is_empty(), "a refused creation records nothing");
}

#[test]
fn the_name_check_is_case_insensitive() {
    // Case-insensitive (inferred).
    // Without this, two players could hold names that look identical in a lobby.
    let mut w = world();
    authenticate(&mut w, CONN, 1, vec![]);
    authenticate(&mut w, OTHER, 2, vec![]);

    create(&mut w, CONN, 0, "Striker");
    for attempt in ["striker", "STRIKER", "StRiKeR"] {
        let out = create(&mut w, OTHER, 0, attempt);
        assert_eq!(
            rejection(&out),
            Some((Operation::CreateProfile, Reject::ProfileNameTaken)),
            "{attempt} should collide with Striker",
        );
    }
}

#[test]
fn a_refused_creation_leaves_the_account_untouched() {
    // The name check runs before anything is mutated, so a refusal must not
    // consume a profile id or half-fill a slot.
    let mut w = world();
    authenticate(&mut w, CONN, 1, vec![]);
    authenticate(&mut w, OTHER, 2, vec![]);
    create(&mut w, CONN, 0, "Taken");

    create(&mut w, OTHER, 0, "Taken");
    let out = create(&mut w, OTHER, 0, "Free");

    let created = out.effects.iter().any(|e| {
        matches!(
            e,
            pes_world::command::Effect::Send {
                message: Message::ProfileCreated { .. },
                ..
            }
        )
    });
    assert!(created, "the slot was still empty after the refusal");
}

#[test]
fn a_slot_beyond_the_fixed_count_is_refused() {
    let mut w = world();
    authenticate(&mut w, CONN, 1, vec![]);
    let out = create(&mut w, CONN, PROFILE_SLOTS as u8, "Extra");
    assert_eq!(
        rejection(&out),
        Some((Operation::CreateProfile, Reject::NoSuchSlot))
    );
}

#[test]
fn an_occupied_slot_is_refused() {
    let mut w = world();
    authenticate(&mut w, CONN, 1, vec![]);
    create(&mut w, CONN, 0, "First");
    let out = create(&mut w, CONN, 0, "Second");
    assert_eq!(
        rejection(&out),
        Some((Operation::CreateProfile, Reject::SlotOccupied))
    );
}

#[test]
fn creating_without_authenticating_is_refused() {
    let mut w = world();
    let out = create(&mut w, CONN, 0, "Nobody");
    assert_eq!(
        rejection(&out),
        Some((Operation::CreateProfile, Reject::NotAuthenticated))
    );
}

#[test]
fn ids_are_unique_across_accounts() {
    // The World allocates these rather than the database, because it is
    // synchronous and storage is write-behind, so it cannot wait for an
    // autoincrement. Handing the same id to two accounts would silently merge
    // them in storage.
    let mut w = world();
    authenticate(&mut w, CONN, 1, vec![]);
    authenticate(&mut w, OTHER, 2, vec![]);

    let mut ids = Vec::new();
    for (conn, slot, name) in [(CONN, 0, "A"), (CONN, 1, "B"), (OTHER, 0, "C")] {
        let out = w.apply(Command::CreateProfile {
            conn,
            slot,
            name: name.to_string(),
        });
        for e in &out.events {
            if let Event::ProfileCreated { profile, .. } = e {
                ids.push(*profile);
            }
        }
    }
    let mut sorted = ids.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), ids.len(), "ids collided: {ids:?}");
}

// --- Deletion --------------------------------------------------------------

#[test]
fn deleting_clears_the_slot_and_frees_the_name() {
    let mut w = world();
    authenticate(&mut w, CONN, 1, vec![]);
    create(&mut w, CONN, 0, "Gone");
    assert!(w.name_taken("Gone"));

    let out = w.apply(Command::DeleteProfile {
        conn: CONN,
        slot: 0,
    });
    assert!(out.effects.iter().any(|e| matches!(
        e,
        pes_world::command::Effect::Send {
            message: Message::ProfileDeleted { .. },
            ..
        }
    )));
    assert!(!w.name_taken("Gone"), "the name is available again");
}

#[test]
fn a_freed_name_can_be_taken_by_someone_else() {
    // This is the recorded session's behaviour and it is worth a test rather
    // than an assumption: a name freed immediately can be claimed before the
    // original owner notices. A deployment wanting a grace period changes it
    // here rather than discovering it.
    let mut w = world();
    authenticate(&mut w, CONN, 1, vec![]);
    authenticate(&mut w, OTHER, 2, vec![]);

    create(&mut w, CONN, 0, "Recycled");
    w.apply(Command::DeleteProfile {
        conn: CONN,
        slot: 0,
    });

    let out = create(&mut w, OTHER, 0, "Recycled");
    assert!(rejection(&out).is_none(), "the name should be free");
}

#[test]
fn deleting_records_an_event() {
    let mut w = world();
    authenticate(&mut w, CONN, 3, vec![]);
    create(&mut w, CONN, 2, "Doomed");
    let out = w.apply(Command::DeleteProfile {
        conn: CONN,
        slot: 2,
    });

    assert!(
        matches!(out.events.first(), Some(Event::ProfileDeleted { user, .. }) if *user == UserId(3))
    );
}

#[test]
fn deleting_an_empty_slot_succeeds_and_records_nothing() {
    // The recorded session answers with the same success status either way. Reporting a
    // failure here would be inventing behaviour the client has never seen.
    let mut w = world();
    authenticate(&mut w, CONN, 1, vec![]);
    let out = w.apply(Command::DeleteProfile {
        conn: CONN,
        slot: 1,
    });

    assert!(rejection(&out).is_none());
    assert!(
        out.events.is_empty(),
        "nothing was deleted, so nothing is recorded"
    );
}

#[test]
fn deleting_the_active_profile_deselects_it() {
    // Leaving a session pointed at a profile that no longer exists is how a
    // later handler ends up reading a stale id.
    let mut w = world();
    authenticate(&mut w, CONN, 1, vec![]);
    create(&mut w, CONN, 0, "Active");

    let id = match w
        .apply(Command::ListProfiles { conn: CONN })
        .effects
        .first()
    {
        Some(pes_world::command::Effect::Send {
            message: Message::ProfileList(ps),
            ..
        }) => ps[0].id,
        other => panic!("unexpected: {other:?}"),
    };
    w.apply(Command::SelectProfile {
        conn: CONN,
        profile: id,
    });
    w.apply(Command::DeleteProfile {
        conn: CONN,
        slot: 0,
    });

    // Selecting it again must now fail rather than succeed against a ghost.
    let out = w.apply(Command::SelectProfile {
        conn: CONN,
        profile: id,
    });
    assert!(
        rejection(&out).is_some(),
        "the deleted profile is not selectable"
    );
}

// --- Restoring from storage ------------------------------------------------

#[test]
fn restored_names_are_taken_and_ids_do_not_collide() {
    // Without this a fresh process would hand out ids that collide with stored
    // ones and let a player claim a name somebody already owns.
    let mut w = World::new([]);
    w.restore_profiles([
        (ProfileId(1), "Existing".to_string()),
        (ProfileId(9), "Another".to_string()),
    ]);
    assert_eq!(w.taken_name_count(), 2);
    assert!(
        w.name_taken("existing"),
        "restored names are matched case-insensitively"
    );

    w.apply(Command::Connected {
        conn: CONN,
        title: pes_proto::Title::Pes6,
    });
    authenticate(&mut w, CONN, 1, vec![]);
    let out = create(&mut w, CONN, 0, "Fresh");
    match out.events.first() {
        Some(Event::ProfileCreated { profile, .. }) => {
            assert!(
                profile.get() > 9,
                "id {} collides with restored state",
                profile.get()
            );
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn restoring_a_taken_name_refuses_a_new_claim() {
    let mut w = World::new([]);
    w.restore_profiles([(ProfileId(1), "Owned".to_string())]);
    w.apply(Command::Connected {
        conn: CONN,
        title: pes_proto::Title::Pes6,
    });
    authenticate(&mut w, CONN, 2, vec![]);

    let out = create(&mut w, CONN, 0, "Owned");
    assert_eq!(
        rejection(&out),
        Some((Operation::CreateProfile, Reject::ProfileNameTaken))
    );
}

// --- Records a client keeps about its own player ---------------------------

#[test]
fn a_saved_record_belongs_to_the_selected_profile() {
    let mut w = world();
    authenticate(
        &mut w,
        CONN,
        1,
        vec![Profile::new(ProfileId(7), UserId(1), Name::new("Seven"))],
    );
    w.apply(Command::SelectProfile {
        conn: CONN,
        profile: ProfileId(7),
    });

    let fields = vec![("is_rating".to_string(), "1".to_string())];
    let out = w.apply(Command::SaveProfileData {
        conn: CONN,
        key: "pes2013.quickmatch".into(),
        fields: fields.clone(),
    });
    assert_eq!(
        out.events,
        vec![Event::ProfileDataSaved {
            profile: ProfileId(7),
            key: "pes2013.quickmatch".into(),
            fields
        }],
    );
    // The handler that answered the request on the wire has already replied,
    // so anything sent from here would be a second reply to one request.
    assert!(out.effects.is_empty(), "{:?}", out.effects);
}

/// A request that feeds two records hands the World both at once, and each
/// is applied as if it had come alone, in order.
#[test]
fn both_commands_of_a_pair_are_applied_in_order() {
    let mut w = world();
    authenticate(
        &mut w,
        CONN,
        1,
        vec![Profile::new(ProfileId(7), UserId(1), Name::new("Seven"))],
    );
    w.apply(Command::SelectProfile {
        conn: CONN,
        profile: ProfileId(7),
    });

    let save = |key: &str| Command::SaveProfileData {
        conn: CONN,
        key: key.into(),
        fields: vec![("v".to_string(), key.to_string())],
    };
    let out = w.apply(Command::Both(
        Box::new(save("first")),
        Box::new(save("second")),
    ));
    let keys: Vec<&str> = out
        .events
        .iter()
        .filter_map(|e| match e {
            Event::ProfileDataSaved { key, .. } => Some(key.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(keys, ["first", "second"]);
}

#[test]
fn a_record_with_no_profile_selected_is_refused_and_not_stored() {
    let mut w = world();
    authenticate(
        &mut w,
        CONN,
        1,
        vec![Profile::new(ProfileId(7), UserId(1), Name::new("Seven"))],
    );

    let out = w.apply(Command::SaveProfileData {
        conn: CONN,
        key: "pes2013.quickmatch".into(),
        fields: vec![],
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::SaveProfileData, Reject::NoProfileSelected))
    );
    assert!(out.events.is_empty());
}

/// The fixed-binary era's lobby service is a second connection that logs in
/// again and names no profiles; the profiles created on the login service must
/// be there. Observed with a real PES6 client (2026-09-29): `0x4100` for slot 0
/// was refused on the lobby connection, and the client reported "Connection to
/// server lost".
#[test]
fn a_second_connection_of_the_same_account_sees_the_profiles_created_on_the_first() {
    let mut w = World::new([]);
    let account = account(7);
    let login = ConnId(1);
    w.apply(Command::Connected {
        conn: login,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn: login,
        account: account.clone(),
        profiles: Vec::new(),
    });
    w.apply(Command::CreateProfile {
        conn: login,
        slot: 0,
        name: "player1".into(),
    });
    w.apply(Command::Disconnected { conn: login });

    let lobby = ConnId(2);
    w.apply(Command::Connected {
        conn: lobby,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn: lobby,
        account,
        profiles: Vec::new(),
    });
    let out = w.apply(Command::SelectProfileSlot {
        conn: lobby,
        slot: 0,
    });
    assert!(rejection(&out).is_none(), "{out:?}");
}

/// PES6 uploads its settings on one connection and asks for them on the next
/// login; settings are per profile (inferred).
#[test]
fn settings_uploaded_on_one_connection_are_there_on_the_next() {
    let mut w = World::new([]);
    let first = ConnId(1);
    w.apply(Command::Connected {
        conn: first,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn: first,
        account: account(7),
        profiles: Vec::new(),
    });
    w.apply(Command::CreateProfile {
        conn: first,
        slot: 0,
        name: "player1".into(),
    });
    w.apply(Command::SelectProfileSlot {
        conn: first,
        slot: 0,
    });
    let a = w.apply(Command::UploadSettings {
        conn: first,
        slot: 0,
        blob: vec![1, 2, 3],
    });
    assert!(
        a.events
            .iter()
            .any(|e| matches!(e, Event::ProfileDataSaved { key, .. } if key.ends_with('0'))),
        "the blob is saved"
    );
    w.apply(Command::UploadSettings {
        conn: first,
        slot: 1,
        blob: vec![4, 5],
    });
    w.apply(Command::Disconnected { conn: first });

    let next = ConnId(2);
    w.apply(Command::Connected {
        conn: next,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn: next,
        account: account(7),
        profiles: Vec::new(),
    });
    w.apply(Command::SelectProfileSlot {
        conn: next,
        slot: 0,
    });
    let out = w.apply(Command::RequestSettings { conn: next });
    let blobs = out.effects.iter().find_map(|e| match e {
        pes_world::command::Effect::Send {
            message: Message::Settings { blobs, .. },
            ..
        } => Some(blobs.clone()),
        _ => None,
    });
    assert_eq!(blobs, Some(vec![vec![1, 2, 3], vec![4, 5]]));
}

/// The client names profiles by slot. After the first slot is emptied, the
/// profile in the second is still the second, not moved up.
#[test]
fn a_profile_keeps_its_slot_when_an_earlier_one_is_deleted() {
    let mut w = World::new([]);
    let conn = ConnId(1);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn,
        account: account(7),
        profiles: Vec::new(),
    });
    w.apply(Command::CreateProfile {
        conn,
        slot: 0,
        name: "first".into(),
    });
    w.apply(Command::CreateProfile {
        conn,
        slot: 1,
        name: "second".into(),
    });
    w.apply(Command::DeleteProfile { conn, slot: 0 });

    let out = w.apply(Command::SelectProfileSlot { conn, slot: 1 });
    let selected = out.effects.iter().find_map(|e| match e {
        pes_world::command::Effect::Send {
            message: Message::LobbyProfileSelected(p),
            ..
        } => Some(p.name.as_str().to_owned()),
        _ => None,
    });
    assert_eq!(selected.as_deref(), Some("second"));
    let out = w.apply(Command::SelectProfileSlot { conn, slot: 0 });
    assert!(rejection(&out).is_some(), "slot 0 is empty now");
}

#[test]
fn a_comment_and_favourites_follow_the_profile_to_the_next_connection() {
    let mut w = World::new([]);
    let first = ConnId(1);
    w.apply(Command::Connected {
        conn: first,
        title: pes_proto::Title::Pes5,
    });
    w.apply(Command::Authenticated {
        conn: first,
        account: account(7),
        profiles: Vec::new(),
    });
    w.apply(Command::CreateProfile {
        conn: first,
        slot: 0,
        name: "p".into(),
    });
    w.apply(Command::SelectProfileSlot {
        conn: first,
        slot: 0,
    });
    let out = w.apply(Command::SetComment {
        conn: first,
        comment: "hello".into(),
    });
    assert!(
        out.events
            .iter()
            .any(|e| matches!(e, Event::ProfileDataSaved { .. })),
        "saved"
    );
    w.apply(Command::SetFavouriteTeam {
        conn: first,
        team: 9,
    });
    w.apply(Command::SetFavouritePlayer {
        conn: first,
        player: 1234,
    });
    w.apply(Command::Disconnected { conn: first });

    let next = ConnId(2);
    w.apply(Command::Connected {
        conn: next,
        title: pes_proto::Title::Pes5,
    });
    w.apply(Command::Authenticated {
        conn: next,
        account: account(7),
        profiles: Vec::new(),
    });
    let out = w.apply(Command::SelectProfileSlot {
        conn: next,
        slot: 0,
    });
    let p = out
        .effects
        .iter()
        .find_map(|e| match e {
            pes_world::command::Effect::Send {
                message: Message::LobbyProfileSelected(p),
                ..
            } => Some(p.clone()),
            _ => None,
        })
        .expect("selected");
    assert_eq!(
        (p.comment.as_str(), p.favourite_team, p.favourite_player),
        ("hello", 9, 1234)
    );
}
