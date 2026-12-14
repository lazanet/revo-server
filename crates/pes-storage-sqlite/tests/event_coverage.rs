//! Guards against a durable `Event` that silently reaches no storage arm.
//!
//! Mirrors `crates/pes-era-fixedbinary/tests/silence.rs`: that file renders one
//! sample of every domain `Message` through every title profile because a
//! variant nothing rendered went unnoticed for months. The equivalent gap on
//! the storage side is an `Event` variant that falls through `apply_event`'s
//! wildcard arm by accident rather than by the documented choice that arm's
//! comment states - "presence, room and chat events are not persisted."
//!
//! Two independent checks, so either kind of drift is caught:
//!
//! - [`is_deliberately_not_stored`] matches every `Event` variant explicitly,
//!   with no wildcard arm. A new variant fails this file to *compile* until
//!   someone decides which side of the line it falls on, which is a stronger
//!   guarantee than a test that could simply not be updated.
//! - [`ok_to_run_in_order`] runs one realistic sample of every variant through
//!   a real database, in an order that gives each one something to act on, and
//!   checks the row count actually moved for exactly the variants classified
//!   as stored - so a variant that stops writing (or starts, without its
//!   classification being updated) fails an assertion instead of going
//!   unnoticed the way `Message::TeamSelected` did.

use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::{Event, MatchEndReason};
use pes_world::groups::GroupRole;
use pes_world::ids::{GroupId, LobbyId, MailId, MatchId, ProfileId, RoomId, UserId};
use pes_world::model::{MailFolder, Period, RejectList, Side, PERIODS};
use pes_world::records::{MatchRecord, MatchSide};

/// Not a durable fact: describes live state (who is online right now, that a
/// room or chat line exists at this instant), and storing it would grow the
/// database forever for nothing anything reads back. Must keep matching the
/// wildcard arm's own comment at the end of `apply_event` in
/// `pes-storage-sqlite/src/lib.rs`.
///
/// No wildcard arm here on purpose: adding an `Event` variant without adding
/// it here is a compile error, not a silent gap.
fn is_deliberately_not_stored(event: &Event) -> bool {
    match event {
        Event::PlayerOnline { .. } => true,
        Event::PlayerOffline { .. } => true,
        Event::RoomCreated { .. } => true,
        Event::RoomClosed { .. } => true,
        Event::ChatPosted { .. } => true,
        Event::MatchStarted { .. } => true,
        Event::MatchEndedEarly { .. } => true,
        Event::TeamMismatch { .. } => true,
        // A request to the running server, acted on as it is seen.
        Event::ShutdownRequested { .. } => true,
        Event::BannedWordUsed { .. } => true,
        Event::LoginRecorded { .. } => false,
        Event::LogoutRecorded { .. } => false,
        Event::RosterHashSeen { .. } => false,
        Event::LobbiesSaved { .. } => false,
        Event::MatchEdited { .. } => false,
        Event::StatsRecounted { .. } => false,
        Event::ProfileRenamed { .. } => false,
        Event::SettingSaved { .. } => false,

        // Unlike `ChatPosted` above: this is what the moderation panel's
        // chat log reads back, so it is actually written.
        Event::ChatLogged { .. } => false,

        Event::ProfileCreated { .. } => false,
        Event::ProfileTitled { .. } => false,
        Event::ProfileChosen { .. } => false,
        Event::ProfileDeleted { .. } => false,
        Event::ProfileDataSaved { .. } => false,
        Event::CupSaved { .. } => false,
        Event::CupDeleted { .. } => false,
        Event::SeasonClosed { .. } => false,
        Event::MatchCompleted { .. } => false,
        Event::MatchAbandoned { .. } => false,
        Event::MatchTeamsRecorded { .. } => false,
        Event::FriendAdded { .. } => false,
        Event::FriendRemoved { .. } => false,
        Event::PlayerBlocked { .. } => false,
        Event::PlayerUnblocked { .. } => false,
        Event::PlayerFollowed { .. } => false,
        Event::PlayerUnfollowed { .. } => false,
        Event::FollowLockChanged { .. } => false,
        Event::MatchRejectAdded { .. } => false,
        Event::MatchRejectRemoved { .. } => false,
        Event::PublicProfileChanged { .. } => false,
        Event::MailSent { .. } => false,
        Event::MailDeleted { .. } => false,
        Event::MailRead { .. } => false,
        Event::GroupCreated { .. } => false,
        Event::GroupJoined { .. } => false,
        Event::GroupLeft { .. } => false,
        Event::GroupKicked { .. } => false,
        Event::GroupRoleChanged { .. } => false,
        Event::GroupDisbanded { .. } => false,
        Event::GroupDetailsChanged { .. } => false,
        Event::GroupMatchCounted { .. } => false,
        Event::GroupApplied { .. } => false,
        Event::GroupApplicationClosed { .. } => false,
        Event::GroupInvited { .. } => false,
        Event::GroupInvitationClosed { .. } => false,
        Event::CompetitionSaved { .. } => false,
        Event::AccountMuted { .. } => false,
        Event::AccountUnmuted { .. } => false,
    }
}

fn match_record(match_id: u64, home: i32, away: i32) -> MatchRecord {
    let side = |p: i32| MatchSide {
        profile: ProfileId(p),
        name: format!("p{p}"),
        team: None,
        goals: [0; PERIODS],
        progress: None,
    };
    MatchRecord {
        match_id: MatchId(match_id),
        date: 1,
        home: side(home),
        away: side(away),
        winner: Some(Side::Home),
        reason: MatchEndReason::Normal,
        abandoned_by: None,
        last_period: Period::FirstHalf,
        duration: 0,
        started_at: 0,
        extras: Vec::new(),
        ranked: true,
        coop: None,
        season: 0,
        extra: None,
    }
}

/// One sample of every `Event` variant, in an order that gives each a row to
/// act on: a delete needs something already inserted, an update needs
/// something already there to update, and `MatchTeamsRecorded` needs a match
/// row carrying a `record` (from a prior `MatchCompleted`) or it is a
/// documented no-op (see `apply_event`) rather than a bug - so this list
/// gives it one.
///
/// A setup-only entry that this file does not otherwise assert on is marked so
/// below; every other entry is checked against [`is_deliberately_not_stored`].
fn samples_in_order() -> Vec<(Event, bool)> {
    const SETUP: bool = false;
    const CHECKED: bool = true;
    vec![
        (
            Event::PlayerOnline {
                profile: ProfileId(1),
            },
            CHECKED,
        ),
        (
            Event::PlayerOffline {
                profile: ProfileId(1),
            },
            CHECKED,
        ),
        (
            Event::ProfileCreated {
                profile: ProfileId(1),
                user: UserId(1),
                name: "one".into(),
                slot: 0,
            },
            CHECKED,
        ),
        (
            Event::ProfileCreated {
                profile: ProfileId(2),
                user: UserId(2),
                name: "two".into(),
                slot: 0,
            },
            SETUP,
        ),
        (
            Event::ProfileCreated {
                profile: ProfileId(9),
                user: UserId(9),
                name: "scratch".into(),
                slot: 0,
            },
            SETUP,
        ),
        (
            Event::ProfileTitled {
                profile: ProfileId(1),
                title: "pes6".into(),
            },
            CHECKED,
        ),
        (
            Event::ProfileChosen {
                user: UserId(1),
                profile: ProfileId(1),
            },
            CHECKED,
        ),
        (
            Event::ProfileDeleted {
                profile: ProfileId(9),
                user: UserId(9),
            },
            CHECKED,
        ),
        (
            Event::ProfileDataSaved {
                profile: ProfileId(1),
                key: "k".into(),
                fields: vec![("a".into(), "b".into())],
            },
            CHECKED,
        ),
        (
            Event::RoomCreated {
                room: RoomId(1),
                lobby: LobbyId(1),
                by: ProfileId(1),
            },
            CHECKED,
        ),
        (
            Event::ChatPosted {
                lobby: LobbyId(1),
                from: ProfileId(1),
                text: "hi".into(),
            },
            CHECKED,
        ),
        (Event::ShutdownRequested { at: "23:00".into() }, CHECKED),
        (
            Event::BannedWordUsed {
                account: pes_world::ids::UserId(1),
                line: "rude".into(),
            },
            CHECKED,
        ),
        (
            Event::RosterHashSeen {
                account: pes_world::ids::UserId(1),
                roster: "00ff".into(),
            },
            CHECKED,
        ),
        (
            Event::LobbiesSaved {
                title: "pes6".into(),
                lobbies: Vec::new(),
            },
            CHECKED,
        ),
        (
            Event::StatsRecounted {
                profile: ProfileId(1),
                stats: Box::default(),
            },
            CHECKED,
        ),
        (
            Event::ProfileRenamed {
                profile: ProfileId(1),
                name: "n".into(),
            },
            CHECKED,
        ),
        (
            Event::SettingSaved {
                key: "server_name".into(),
                value: "x".into(),
            },
            CHECKED,
        ),
        (
            Event::LoginRecorded {
                account: pes_world::ids::UserId(1),
                address: "192.0.2.1".into(),
                title: "pes6".into(),
                at: 1,
            },
            CHECKED,
        ),
        (
            Event::LogoutRecorded {
                account: pes_world::ids::UserId(1),
                address: "192.0.2.1".into(),
                title: "pes6".into(),
                at: 2,
            },
            CHECKED,
        ),
        (
            Event::ChatLogged {
                at: 1,
                title: "pes6".into(),
                scope: pes_world::command::ChatScope::Lobby,
                lobby: LobbyId(1),
                from: ProfileId(1),
                from_name: "one".into(),
                text: "hi".into(),
            },
            CHECKED,
        ),
        (
            Event::MatchStarted {
                match_id: MatchId(1),
                room: RoomId(1),
                home: ProfileId(1),
                away: ProfileId(2),
            },
            CHECKED,
        ),
        (
            Event::MatchEndedEarly {
                room: RoomId(1),
                title: "pes6".into(),
                home: "a".into(),
                away: "b".into(),
                kicked_off: false,
            },
            CHECKED,
        ),
        (Event::RoomClosed { room: RoomId(1) }, CHECKED),
        (
            Event::MatchCompleted {
                match_id: MatchId(1),
                home: ProfileId(1),
                away: ProfileId(2),
                score: (1, 0),
                record: Some(Box::new(match_record(1, 1, 2))),
            },
            CHECKED,
        ),
        (
            Event::MatchTeamsRecorded {
                match_id: MatchId(1),
                home: Some(10),
                away: Some(20),
            },
            CHECKED,
        ),
        (
            Event::MatchAbandoned {
                match_id: MatchId(1),
                room: RoomId(1),
                by: ProfileId(1),
            },
            CHECKED,
        ),
        (
            Event::FriendAdded {
                a: UserId(1),
                b: UserId(2),
            },
            CHECKED,
        ),
        (
            Event::FriendRemoved {
                a: UserId(1),
                b: UserId(2),
            },
            CHECKED,
        ),
        (
            Event::PlayerBlocked {
                by: UserId(1),
                target: UserId(2),
            },
            CHECKED,
        ),
        (
            Event::PlayerUnblocked {
                by: UserId(1),
                target: UserId(2),
            },
            CHECKED,
        ),
        (
            Event::PlayerFollowed {
                by: UserId(1),
                target: UserId(2),
            },
            CHECKED,
        ),
        (
            Event::FollowLockChanged {
                by: UserId(1),
                target: UserId(2),
                locked: true,
            },
            CHECKED,
        ),
        (
            Event::PlayerUnfollowed {
                by: UserId(1),
                target: UserId(2),
            },
            CHECKED,
        ),
        (
            Event::MatchRejectAdded {
                by: UserId(1),
                target: UserId(2),
                list: RejectList::Match,
            },
            CHECKED,
        ),
        (
            Event::MatchRejectRemoved {
                by: UserId(1),
                target: UserId(2),
                list: RejectList::Match,
            },
            CHECKED,
        ),
        (
            Event::PublicProfileChanged {
                profile: ProfileId(1),
                favourite_team: "t".into(),
                favourite_player: "p".into(),
                intro: "i".into(),
            },
            CHECKED,
        ),
        (
            Event::MailSent {
                mail: MailId(1),
                from: ProfileId(1),
                to: ProfileId(2),
                subject: "s".into(),
                body: "b".into(),
                sent_at: 1,
            },
            CHECKED,
        ),
        (Event::MailRead { mail: MailId(1) }, CHECKED),
        (
            Event::MailDeleted {
                mail: MailId(1),
                folder: MailFolder::Inbox,
            },
            CHECKED,
        ),
        (
            Event::GroupCreated {
                group: GroupId(1),
                by: UserId(1),
                name: "g".into(),
            },
            CHECKED,
        ),
        (
            Event::GroupJoined {
                group: GroupId(1),
                user: UserId(2),
            },
            CHECKED,
        ),
        (
            Event::GroupRoleChanged {
                group: GroupId(1),
                user: UserId(2),
                role: GroupRole::Recruiter.code(),
            },
            CHECKED,
        ),
        (
            Event::GroupApplied {
                group: GroupId(1),
                user: UserId(3),
                at: 100,
            },
            CHECKED,
        ),
        (
            Event::GroupApplicationClosed {
                group: GroupId(1),
                user: UserId(3),
            },
            CHECKED,
        ),
        (
            Event::GroupInvited {
                group: GroupId(1),
                by: UserId(1),
                user: UserId(3),
                at: 100,
            },
            CHECKED,
        ),
        (
            Event::GroupInvitationClosed {
                group: GroupId(1),
                user: UserId(3),
            },
            CHECKED,
        ),
        (
            Event::GroupDetailsChanged {
                group: GroupId(1),
                name: Some("g2".into()),
                comment: "c".into(),
                recruiting: 1,
                recruit_comment: String::new(),
            },
            CHECKED,
        ),
        (
            Event::GroupMatchCounted {
                group: GroupId(1),
                matches: 3,
            },
            CHECKED,
        ),
        (
            Event::GroupLeft {
                group: GroupId(1),
                user: UserId(2),
            },
            CHECKED,
        ),
        // Setup: `GroupKicked` needs a member to kick, and `GroupLeft` above
        // just removed the only other one.
        (
            Event::GroupJoined {
                group: GroupId(1),
                user: UserId(3),
            },
            SETUP,
        ),
        (
            Event::GroupKicked {
                group: GroupId(1),
                user: UserId(3),
                by: UserId(1),
            },
            CHECKED,
        ),
        (
            Event::GroupDisbanded {
                group: GroupId(1),
                by: UserId(1),
            },
            CHECKED,
        ),
        (
            Event::CompetitionSaved {
                title: pes_proto::Title::Pes2013.as_str().to_string(),
                compe: 1,
                record: Some(
                    pes_world::competition::CompetitionRecord::new(1, 4)
                        .for_title(pes_proto::Title::Pes2013),
                ),
            },
            CHECKED,
        ),
        (
            Event::CompetitionSaved {
                title: pes_proto::Title::Pes2013.as_str().to_string(),
                compe: 1,
                record: None,
            },
            CHECKED,
        ),
        (
            Event::CupSaved {
                cup: Box::new(pes_world::cup::Cup::new(
                    1,
                    "Cup",
                    pes_world::cup::CupKind::Competition,
                )),
            },
            CHECKED,
        ),
        (Event::CupDeleted { cup: 1 }, CHECKED),
        (
            Event::AccountMuted {
                account: UserId(1),
                until: 1_000,
            },
            CHECKED,
        ),
        (Event::AccountUnmuted { account: UserId(1) }, CHECKED),
        // Last: deleting match 1 takes away the row the match samples above
        // write to.
        (
            Event::MatchEdited {
                match_id: MatchId(1),
                record: None,
            },
            CHECKED,
        ),
    ]
}

#[test]
fn every_event_variant_is_projected_or_documented_as_not_persisted() {
    let mut db = SqliteStorage::in_memory().unwrap();
    let mut seq = 0u64;
    let mut missing_projection: Vec<String> = Vec::new();
    let mut unexpectedly_silent: Vec<String> = Vec::new();

    for (event, checked) in samples_in_order() {
        let before = db.total_changes();
        seq += 1;
        db.apply(seq, std::slice::from_ref(&event))
            .expect("apply_event does not error on a realistic sample");
        // `Storage::apply` always writes the checkpoint row in the same
        // transaction, whatever the batch contains, so every call moves
        // `total_changes()` by at least one regardless of `apply_event`. A real
        // projection moves it by more than that.
        let wrote = db.total_changes() - before > 1;

        if !checked {
            continue;
        }
        let name = format!("{event:?}");
        let should_be_stored = !is_deliberately_not_stored(&event);
        match (should_be_stored, wrote) {
            (true, false) => missing_projection.push(name),
            (false, true) => unexpectedly_silent.push(name),
            _ => {}
        }
    }

    assert!(
        missing_projection.is_empty(),
        "classified as stored but wrote nothing to the database (a real regression, or this \
         sample needs a setup row added above): {missing_projection:?}"
    );
    assert!(
        unexpectedly_silent.is_empty(),
        "classified as deliberately not stored but actually wrote to the database: this now \
         persists and its `is_deliberately_not_stored` entry should be removed: {unexpectedly_silent:?}"
    );
}

/// The event log skips what [`pes_storage_sqlite::projects`] says the database
/// ignores. An event the database does store and the log skips is lost at the
/// next restart, so the two classifications are checked against each other on
/// every sample, setup rows included.
#[test]
fn what_the_log_skips_is_exactly_what_the_database_ignores() {
    let disagree: Vec<String> = samples_in_order()
        .into_iter()
        .map(|(event, _)| event)
        .filter(|event| pes_storage_sqlite::projects(event) == is_deliberately_not_stored(event))
        .map(|event| format!("{event:?}"))
        .collect();
    assert!(
        disagree.is_empty(),
        "`projects` and `is_deliberately_not_stored` disagree on {disagree:?}"
    );
}
