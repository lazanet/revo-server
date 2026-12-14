//! What only a room's owner, or only a player in its match, may do.
//!
//! Player 1 creates the room and owns it, 2 joins and is the away captain once
//! a match starts, and 3 joins last and only watches.

use pes_world::command::{Effect, Event, Message, Reject};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Participation, Profile, RelayPolicy, Side};
use pes_world::{Command, LobbyConfig, Outcome, World};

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

fn room() -> (World, ConnId, ConnId, ConnId) {
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }]);
    let (owner, guest, watcher) = (seated(&mut w, 1), seated(&mut w, 2), seated(&mut w, 3));
    w.apply(Command::CreateRoom {
        conn: owner,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: guest,
        room: RoomId(1),
        password: None,
    });
    w.apply(Command::JoinRoom {
        conn: watcher,
        room: RoomId(1),
        password: None,
    });
    (w, owner, guest, watcher)
}

fn refusal(out: &Outcome, conn: ConnId) -> Option<Reject> {
    out.effects.iter().find_map(|e| match e {
        Effect::Send {
            conn: c,
            message: Message::Rejected { reason, .. },
        } if *c == conn => Some(*reason),
        _ => None,
    })
}

fn room_name(out: &Outcome) -> Option<(String, bool)> {
    out.effects.iter().find_map(|e| match e {
        Effect::Broadcast {
            message: Message::RoomUpdated(d),
            ..
        } => Some((d.name.clone(), d.locked)),
        _ => None,
    })
}

#[test]
fn only_the_owner_renames_the_room_or_sets_its_password() {
    let (mut w, owner, guest, _) = room();
    let out = w.apply(Command::SetRoomName {
        conn: guest,
        name: "mine".into(),
        password: Some("x".into()),
    });
    assert_eq!(refusal(&out, guest), Some(Reject::NotRoomOwner));
    let out = w.apply(Command::SetRoomName {
        conn: owner,
        name: "ours".into(),
        password: Some("pw".into()),
    });
    assert_eq!(room_name(&out), Some(("ours".into(), true)));
}

#[test]
fn only_the_owner_announces_a_new_owner() {
    let (mut w, owner, guest, _) = room();
    let out = w.apply(Command::SetRoomOwner {
        conn: guest,
        profile: ProfileId(2),
    });
    assert_eq!(refusal(&out, guest), Some(Reject::NotRoomOwner));
    let out = w.apply(Command::SetRoomOwner {
        conn: owner,
        profile: ProfileId(2),
    });
    assert!(out.effects.iter().any(|e| matches!(
        e,
        Effect::Broadcast {
            message: Message::RoomOwnerChanged { .. },
            ..
        }
    )));
}

#[test]
fn only_the_owner_takes_somebody_else_out_of_the_match() {
    let (mut w, owner, guest, watcher) = room();
    for c in [guest, watcher] {
        w.apply(Command::SetParticipation {
            conn: c,
            participation: Participation::Playing,
        });
    }
    let out = w.apply(Command::CancelParticipationFor {
        conn: watcher,
        profile: ProfileId(2),
    });
    assert_eq!(refusal(&out, watcher), Some(Reject::NotRoomOwner));
    // Oneself, and the owner for anybody, still work.
    let out = w.apply(Command::CancelParticipationFor {
        conn: watcher,
        profile: ProfileId(3),
    });
    assert_eq!(refusal(&out, watcher), None);
    let out = w.apply(Command::CancelParticipationFor {
        conn: owner,
        profile: ProfileId(2),
    });
    assert_eq!(refusal(&out, owner), None);
}

#[test]
fn a_spectator_cannot_start_score_or_end_a_match() {
    let (mut w, owner, guest, watcher) = room();
    let out = w.apply(Command::StartMatch { conn: watcher });
    assert_eq!(refusal(&out, watcher), Some(Reject::NotACaptain));

    // The captured flow: the owner starts it and reports it.
    w.apply(Command::StartMatch { conn: owner });
    w.apply(Command::ReportMatchState {
        conn: owner,
        playing: true,
        state: 1,
    });
    let out = w.apply(Command::ReportGoal {
        conn: watcher,
        side: Side::Away,
    });
    assert_eq!(refusal(&out, watcher), Some(Reject::NotACaptain));
    // A spectator coming back to the match menu is answered, and the match
    // goes on: only a player in it ends it.
    let out = w.apply(Command::EndMatch { conn: watcher });
    assert_eq!(refusal(&out, watcher), None);
    assert!(
        !out.events
            .iter()
            .any(|e| matches!(e, Event::MatchCompleted { .. })),
        "{out:?}"
    );

    w.apply(Command::ReportGoal {
        conn: owner,
        side: Side::Home,
    });
    w.apply(Command::ReportGoal {
        conn: guest,
        side: Side::Away,
    });
    let out = w.apply(Command::EndMatch { conn: guest });
    assert!(
        out.events
            .iter()
            .any(|e| matches!(e, Event::MatchCompleted { score: (1, 1), .. })),
        "{out:?}"
    );
}

#[test]
fn a_room_handed_over_stays_handed_over_and_nobody_moves() {
    let (mut w, owner, guest, watcher) = room();
    let out = w.apply(Command::SetRoomOwner {
        conn: owner,
        profile: ProfileId(2),
    });
    let acked: Vec<ConnId> = out
        .effects
        .iter()
        .filter_map(|e| match e {
            Effect::Send {
                conn,
                message: Message::Accepted { .. },
            } => Some(*conn),
            _ => None,
        })
        .collect();
    assert_eq!(acked, vec![owner], "only the requester is answered");
    let detail = out
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Broadcast {
                message: Message::RoomUpdated(d),
                ..
            } => Some(d.clone()),
            _ => None,
        })
        .expect("the room record goes out");
    let owners: Vec<ProfileId> = detail
        .occupants
        .iter()
        .filter(|o| o.is_owner)
        .map(|o| o.profile)
        .collect();
    assert_eq!(owners, vec![ProfileId(2)]);
    assert_eq!(
        detail.occupants[0].profile,
        ProfileId(1),
        "positions do not change"
    );

    // The new owner has the owner's rights, and the old one no longer does.
    let out = w.apply(Command::SetRoomName {
        conn: owner,
        name: "x".into(),
        password: None,
    });
    assert_eq!(refusal(&out, owner), Some(Reject::NotRoomOwner));
    let out = w.apply(Command::SetRoomName {
        conn: guest,
        name: "y".into(),
        password: None,
    });
    assert_eq!(refusal(&out, guest), None);

    // When the new owner leaves, the room goes back to its first occupant.
    let out = w.apply(Command::LeaveRoom { conn: guest });
    let _ = (out, watcher);
    let out = w.apply(Command::SetRoomName {
        conn: owner,
        name: "z".into(),
        password: None,
    });
    assert_eq!(refusal(&out, owner), None);
}

#[test]
fn the_players_left_in_a_room_see_it_and_taking_part_does_not_follow_a_leaver() {
    let (mut w, owner, guest, watcher) = room();
    w.apply(Command::SetParticipation {
        conn: guest,
        participation: Participation::Playing,
    });

    let out = w.apply(Command::LeaveRoom { conn: owner });
    for c in [guest, watcher] {
        let told = out.effects.iter().any(|e| match e {
            Effect::Broadcast {
                conns,
                message: Message::RoomUpdated(d),
            } => {
                conns.contains(&c)
                    && d.occupants
                        .iter()
                        .any(|o| o.is_owner && o.profile == ProfileId(2))
            }
            _ => false,
        });
        assert!(told, "{c} was not shown the room with its new owner");
    }

    // The guest leaves while taking part, and opens a room of its own.
    w.apply(Command::LeaveRoom { conn: guest });
    w.apply(Command::CreateRoom {
        conn: guest,
        name: "next".into(),
        password: None,
        capacity: None,
    });
    let out = w.apply(Command::RequestPeerAddresses { conn: guest });
    let slot = out.effects.iter().find_map(|e| match e {
        Effect::Send {
            message: Message::PeerAddresses { peers, .. },
            ..
        } => peers
            .iter()
            .find(|p| p.profile == ProfileId(2))
            .map(|p| p.participant_slot),
        _ => None,
    });
    assert_eq!(
        slot,
        Some(None),
        "taking part carried over into the next room"
    );
}

#[test]
fn asking_for_the_room_s_addresses_announces_the_asker_to_the_rest() {
    let (mut w, owner, guest, watcher) = room();
    let out = w.apply(Command::RequestPeerAddresses { conn: guest });
    let announced: Vec<ConnId> = out
        .effects
        .iter()
        .filter_map(|e| match e {
            Effect::Broadcast {
                conns,
                message:
                    Message::PeerAddresses {
                        arrived: Some(p), ..
                    },
            } if *p == ProfileId(2) => Some(conns.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(announced.contains(&owner) && announced.contains(&watcher));
    assert!(!announced.contains(&guest));
}

#[test]
fn players_with_different_game_data_cannot_both_take_part_when_compared() {
    let (mut w, owner, guest, _) = room();
    w.set_roster_comparison(true);
    for (conn, roster) in [(owner, [1u8; 16]), (guest, [2u8; 16])] {
        let n = conn.0 as u32;
        w.apply(Command::AuthenticatedWithRoster {
            conn,
            account: Account {
                id: UserId(n),
                display_name: Name::new(format!("user{n}")),
                external_id: None,
                relay: RelayPolicy::Direct,
            },
            roster,
        });
        w.apply(Command::SelectProfile {
            conn,
            profile: ProfileId(n as i32),
        });
    }
    w.apply(Command::SetParticipation {
        conn: owner,
        participation: Participation::Playing,
    });
    let out = w.apply(Command::SetParticipation {
        conn: guest,
        participation: Participation::Playing,
    });
    assert_eq!(refusal(&out, guest), Some(Reject::RosterMismatch));
}

#[test]
fn players_with_different_check_cheat_checksums_cannot_both_take_part_when_compared() {
    let (mut w, owner, guest, _) = room();
    w.set_checksum_comparison(true);
    w.apply(Command::ReportChecksums {
        conn: owner,
        entry_check_sum: "e1".into(),
        param_check_sum: "p1".into(),
        dlc_version: "1".into(),
        ranked_barred: false,
    });
    w.apply(Command::ReportChecksums {
        conn: guest,
        entry_check_sum: "e1".into(),
        param_check_sum: "p2".into(),
        dlc_version: "1".into(),
        ranked_barred: false,
    });
    w.apply(Command::SetParticipation {
        conn: owner,
        participation: Participation::Playing,
    });
    let out = w.apply(Command::SetParticipation {
        conn: guest,
        participation: Participation::Playing,
    });
    assert_eq!(refusal(&out, guest), Some(Reject::ChecksumMismatch));
}

#[test]
fn a_missing_checksum_report_does_not_block_a_match() {
    // Only one side ever sent `CMD_CHECK_CHEAT` - the other title has not been
    // read yet, or the report has not arrived. Refusing here would be refusing
    // on the absence of evidence, not on evidence of a mismatch.
    let (mut w, owner, guest, _) = room();
    w.set_checksum_comparison(true);
    w.apply(Command::ReportChecksums {
        conn: owner,
        entry_check_sum: "e1".into(),
        param_check_sum: "p1".into(),
        dlc_version: "1".into(),
        ranked_barred: false,
    });
    w.apply(Command::SetParticipation {
        conn: owner,
        participation: Participation::Playing,
    });
    let out = w.apply(Command::SetParticipation {
        conn: guest,
        participation: Participation::Playing,
    });
    assert_eq!(refusal(&out, guest), None);
}

fn report_build(w: &mut World, conn: ConnId, patch: &str, dlc: &str) {
    w.apply(Command::ReportClientBuild {
        conn,
        patch_version: patch.into(),
        dlc_version: dlc.into(),
    });
}

#[test]
fn players_on_different_builds_cannot_both_take_part_when_versions_are_compared() {
    let (mut w, owner, guest, _) = room();
    w.set_version_comparison(true);
    report_build(&mut w, owner, "1.05.02", "4.01");
    report_build(&mut w, guest, "1.07.02", "7.00");
    w.apply(Command::SetParticipation {
        conn: owner,
        participation: Participation::Playing,
    });
    let out = w.apply(Command::SetParticipation {
        conn: guest,
        participation: Participation::Playing,
    });
    assert_eq!(refusal(&out, guest), Some(Reject::ChecksumMismatch));
}

#[test]
fn a_differing_data_pack_alone_is_enough_to_refuse() {
    let (mut w, owner, guest, _) = room();
    w.set_version_comparison(true);
    report_build(&mut w, owner, "1.05.02", "4.01");
    report_build(&mut w, guest, "1.05.02", "7.00");
    w.apply(Command::SetParticipation {
        conn: owner,
        participation: Participation::Playing,
    });
    let out = w.apply(Command::SetParticipation {
        conn: guest,
        participation: Participation::Playing,
    });
    assert_eq!(refusal(&out, guest), Some(Reject::ChecksumMismatch));
}

#[test]
fn identical_builds_and_the_switch_off_both_take_part() {
    let (mut w, owner, guest, _) = room();
    w.set_version_comparison(true);
    report_build(&mut w, owner, "1.05.02", "4.01");
    report_build(&mut w, guest, "1.05.02", "4.01");
    w.apply(Command::SetParticipation {
        conn: owner,
        participation: Participation::Playing,
    });
    let out = w.apply(Command::SetParticipation {
        conn: guest,
        participation: Participation::Playing,
    });
    assert_eq!(refusal(&out, guest), None);

    // Different builds, comparison off (the default): no refusal.
    let (mut w, owner, guest, _) = room();
    report_build(&mut w, owner, "1.05.02", "4.01");
    report_build(&mut w, guest, "1.07.02", "7.00");
    w.apply(Command::SetParticipation {
        conn: owner,
        participation: Participation::Playing,
    });
    let out = w.apply(Command::SetParticipation {
        conn: guest,
        participation: Participation::Playing,
    });
    assert_eq!(refusal(&out, guest), None);
}

#[test]
fn an_unreported_build_does_not_block_a_match() {
    let (mut w, owner, guest, _) = room();
    w.set_version_comparison(true);
    report_build(&mut w, owner, "1.05.02", "4.01");
    w.apply(Command::SetParticipation {
        conn: owner,
        participation: Participation::Playing,
    });
    let out = w.apply(Command::SetParticipation {
        conn: guest,
        participation: Participation::Playing,
    });
    assert_eq!(refusal(&out, guest), None);
}

/// The line the room was told when a roster clash refused someone.
fn system_line(out: &Outcome) -> Option<String> {
    out.effects.iter().find_map(|e| match e {
        Effect::Broadcast {
            message: Message::ChatPosted(line),
            ..
        } if line.from_name.as_str() == "SYSTEM" => Some(line.text.clone()),
        _ => None,
    })
}

/// A connection that reports a roster hash at login, with a profile made after.
fn seated_with_roster(w: &mut World, n: u32, roster: Option<[u8; 16]>) -> ConnId {
    let conn = ConnId(n as u64);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
    });
    let account = Account {
        id: UserId(n),
        display_name: Name::new(format!("user{n}")),
        external_id: None,
        relay: RelayPolicy::Direct,
    };
    match roster {
        Some(roster) => w.apply(Command::AuthenticatedWithRoster {
            conn,
            account,
            roster,
        }),
        None => w.apply(Command::Authenticated {
            conn,
            account,
            profiles: Vec::new(),
        }),
    };
    w.apply(Command::CreateProfile {
        conn,
        slot: 0,
        name: format!("p{n}"),
    });
    w.apply(Command::SelectProfileSlot { conn, slot: 0 });
    w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    conn
}

#[test]
fn the_different_data_line_names_the_player_it_actually_clashes_with() {
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }]);
    w.set_roster_comparison(true);
    // The owner never reports a roster, so it agrees with everyone. The guest
    // and the watcher report different ones.
    let owner = seated_with_roster(&mut w, 1, None);
    let guest = seated_with_roster(&mut w, 2, Some([2u8; 16]));
    let watcher = seated_with_roster(&mut w, 3, Some([3u8; 16]));
    w.apply(Command::CreateRoom {
        conn: owner,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    for conn in [guest, watcher] {
        w.apply(Command::JoinRoom {
            conn,
            room: RoomId(1),
            password: None,
        });
    }
    for conn in [owner, guest] {
        w.apply(Command::SetParticipation {
            conn,
            participation: Participation::Playing,
        });
    }
    let out = w.apply(Command::SetParticipation {
        conn: watcher,
        participation: Participation::Playing,
    });
    assert_eq!(refusal(&out, watcher), Some(Reject::RosterMismatch));
    let text = system_line(&out).expect("the room is told");
    assert!(
        text.contains(&format!(
            "{} vs {}",
            name_of(&w, guest),
            name_of(&w, watcher)
        )),
        "names the guest it differs from, not the owner who agrees: {text}"
    );
}

fn name_of(w: &World, conn: ConnId) -> String {
    w.online_players()
        .into_iter()
        .find(|p| p.conn == conn)
        .map(|p| p.name)
        .unwrap_or_default()
}
