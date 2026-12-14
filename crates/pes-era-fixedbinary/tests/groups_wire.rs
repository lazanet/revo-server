//! Group records on the wire.
//!
//! Every layout here is inferred: the recorded session never sends any of these
//! packets, and there is no capture beyond the reply ids. So these tests check
//! that the inferred layout is what is sent, not that the layout is right. The
//! capture in `corpus/seam/captured-fb-groups.json` settles only the reply
//! ids, and it agrees on all twenty-two.

use pes_era_fixedbinary::groups::*;
use pes_era_fixedbinary::ids;
use pes_era_fixedbinary::*;
use pes_proto::Packet;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Command, GroupInviteOutcome, Message, Operation, Reject};
use pes_world::groups::{Group, GroupRole};
use pes_world::ids::{ConnId, GroupId, ProfileId};
use pes_world::model::{GroupDetail, GroupMember, GroupSummary, Name};

#[path = "support/mod.rs"]
mod support;

const CONN: ConnId = ConnId(1);

fn parse(id: u16, body: &[u8]) -> Parsed {
    Pes6Profile::new().parse(CONN, &Packet::new(id, 1, body.to_vec()))
}

fn command(id: u16, body: &[u8]) -> Command {
    match parse(id, body) {
        Parsed::Command(c) => c,
        other => panic!("{id:#06x} did not parse: {other:?}"),
    }
}

fn render(message: &Message) -> Vec<(u16, Vec<u8>)> {
    let mut out = PacketBuf::new();
    Pes6Profile::new().render(message, &mut out);
    out.iter().map(|(id, body)| (id, body.to_vec())).collect()
}

fn member(profile: i32, name: &str, role: GroupRole) -> GroupMember {
    GroupMember {
        profile: ProfileId(profile),
        name: Name::new(name),
        role,
        division: 2,
        rating: 1234,
        lobby: Some(3),
        lobby_name: "England".into(),
    }
}

fn group() -> Group {
    Group {
        id: GroupId(7),
        name: "Playmakers".into(),
        leader: pes_world::ids::UserId(1),
        slots: 16,
        comment: "come and join".into(),
        recruiting: 1,
        recruit_comment: "always recruiting".into(),
        position: 12,
        points: 3400,
        matches: 40,
        victories: 25,
        defeats: 10,
        draws: 5,
        level: 11,
        banned: Vec::new(),
    }
}

// --- Requests --------------------------------------------------------------

#[test]
fn the_bare_requests_carry_nothing() {
    // Most of this surface names nothing: the server already knows which group
    // the sender is in and what they may do in it.
    for (id, matches) in [
        (ids::GROUP_APPLY_CANCEL, 0),
        (ids::GROUP_APPLICANTS_GET, 1),
        (ids::GROUP_INVITE_CANCEL, 2),
        (ids::GROUP_MEMBERS_GET, 3),
        (ids::GROUP_BANS_GET, 4),
        (ids::GROUP_DISBAND, 5),
    ] {
        let _ = matches;
        assert!(matches!(parse(id, &[]), Parsed::Command(_)), "{id:#06x}");
    }
}

#[test]
fn the_id_carrying_requests_name_a_group_or_a_profile() {
    let body = 42i32.to_be_bytes();
    assert!(matches!(
        command(ids::GROUP_INFO_GET, &body),
        Command::GetGroupInfo {
            group: GroupId(42),
            ..
        }
    ));
    assert!(matches!(
        command(ids::GROUP_APPLY, &body),
        Command::ApplyToGroup {
            group: GroupId(42),
            ..
        }
    ));
    assert!(matches!(
        command(ids::GROUP_INVITE, &body),
        Command::InviteToGroup {
            profile: ProfileId(42),
            ..
        }
    ));
    assert!(matches!(
        command(ids::GROUP_LEADER_OFFER, &body),
        Command::OfferLeadership {
            profile: ProfileId(42),
            ..
        }
    ));
    assert!(matches!(
        command(ids::GROUP_PERMISSION_TOGGLE, &body),
        Command::ToggleInvitePermission {
            profile: ProfileId(42),
            ..
        }
    ));
}

#[test]
fn a_leaders_answer_to_an_applicant_is_an_id_then_a_decision_byte() {
    let mut body = 42i32.to_be_bytes().to_vec();
    body.push(GROUP_ACCEPT);
    let Command::DecideOnApplicant {
        profile, accept, ..
    } = command(ids::GROUP_APPLICANT_DECIDE, &body)
    else {
        panic!("wrong command");
    };
    assert_eq!(profile, ProfileId(42));
    assert!(accept);

    let mut refused = 42i32.to_be_bytes().to_vec();
    refused.push(0);
    let Command::DecideOnApplicant { accept, .. } = command(ids::GROUP_APPLICANT_DECIDE, &refused)
    else {
        panic!("wrong command");
    };
    assert!(!accept);

    // Four bytes with no decision byte is malformed, not a default.
    assert!(matches!(
        parse(ids::GROUP_APPLICANT_DECIDE, &42i32.to_be_bytes()),
        Parsed::Malformed
    ));
}

#[test]
fn a_kick_carries_an_id_then_the_reason_the_leader_typed() {
    let mut body = 42i32.to_be_bytes().to_vec();
    body.extend_from_slice(b"not playing\0");
    let Command::KickFromGroup {
        profile, reason, ..
    } = command(ids::GROUP_KICK, &body)
    else {
        panic!("wrong command");
    };
    assert_eq!(profile, ProfileId(42));
    assert_eq!(reason, "not playing");
}

#[test]
fn a_recruiting_change_is_a_flag_byte_then_a_comment() {
    // The flag is carried as a byte rather than a boolean: what values beyond
    // zero mean is not established.
    let mut body = vec![7u8];
    body.extend_from_slice(b"join us\0");
    let Command::SetRecruiting {
        recruiting,
        comment,
        ..
    } = command(ids::GROUP_RECRUITING_SET, &body)
    else {
        panic!("wrong command");
    };
    assert_eq!(recruiting, 7);
    assert_eq!(comment, "join us");
}

#[test]
fn a_string_request_with_no_terminator_runs_to_the_end_of_the_body() {
    // A body with no NUL is not refused (inferred: read up to a NUL or the
    // end).
    let Command::CreateGroup { name, .. } = command(ids::GROUP_CREATE, b"Playmakers") else {
        panic!("wrong command");
    };
    assert_eq!(name, "Playmakers");
    let Command::SetGroupComment { comment, .. } = command(ids::GROUP_COMMENT_SET, b"") else {
        panic!("wrong command");
    };
    assert_eq!(
        comment, "",
        "an empty body is an empty string, not a refusal"
    );
}

#[test]
fn both_one_byte_answers_accept_on_one_and_nothing_else() {
    for (id, build) in [
        (ids::GROUP_INVITE_RESPOND, 0),
        (ids::GROUP_LEADER_RESPOND, 1),
    ] {
        let _ = build;
        let accept = match command(id, &[GROUP_ACCEPT]) {
            Command::RespondToGroupInvite { accept, .. }
            | Command::RespondToLeadership { accept, .. } => accept,
            other => panic!("{id:#06x} produced {other:?}"),
        };
        assert!(accept, "{id:#06x}");
        for byte in [0u8, 2, 0xff] {
            let accept = match command(id, &[byte]) {
                Command::RespondToGroupInvite { accept, .. }
                | Command::RespondToLeadership { accept, .. } => accept,
                other => panic!("{other:?}"),
            };
            assert!(!accept, "{id:#06x} on {byte:#04x}");
        }
    }
}

#[test]
fn every_group_request_has_a_handler() {
    for (id, body) in [
        (ids::GROUP_SEARCH, vec![1, b'x', 0]),
        (ids::GROUP_INFO_GET, 1i32.to_be_bytes().to_vec()),
        (ids::GROUP_CREATE, b"x\0".to_vec()),
        (ids::GROUP_APPLY, 1i32.to_be_bytes().to_vec()),
        (ids::GROUP_APPLY_CANCEL, vec![]),
        (ids::GROUP_APPLICANT_DECIDE, vec![0, 0, 0, 1, 1]),
        (ids::GROUP_APPLICANTS_GET, vec![]),
        (ids::GROUP_INVITE, 1i32.to_be_bytes().to_vec()),
        (ids::GROUP_INVITE_RESPOND, vec![1]),
        (ids::GROUP_INVITE_CANCEL, vec![]),
        (ids::GROUP_KICK, vec![0, 0, 0, 1]),
        (ids::GROUP_MEMBERS_GET, vec![]),
        (ids::GROUP_MATCHES_GET, 1i32.to_be_bytes().to_vec()),
        (ids::GROUP_MESSAGE, vec![0, 0, 0, 1]),
        (ids::GROUP_POST_BY_KEY, vec![0, 3]),
        (ids::GROUP_POST_BY_ID, 1i32.to_be_bytes().to_vec()),
        (ids::GROUP_UNBAN, 1i32.to_be_bytes().to_vec()),
        (ids::GROUP_BANS_GET, vec![]),
        (ids::GROUP_LEADER_CANCEL, vec![]),
        (ids::GROUP_LEADER_OFFER, 1i32.to_be_bytes().to_vec()),
        (ids::GROUP_LEADER_RESPOND, vec![1]),
        (ids::GROUP_LEAVE, vec![]),
        (ids::GROUP_DISBAND, vec![]),
        (ids::GROUP_PERMISSION_TOGGLE, 1i32.to_be_bytes().to_vec()),
        (ids::GROUP_RECRUITING_SET, vec![1]),
        (ids::GROUP_COMMENT_SET, vec![]),
    ] {
        assert!(
            matches!(parse(id, &body), Parsed::Command(_)),
            "{id:#06x} fell through to the seam"
        );
    }
}

// --- Records ---------------------------------------------------------------

#[test]
fn a_member_row_puts_the_role_at_offset_52() {
    // Offset 52 (inferred). Zero there stops the
    // client loading the list, which is what a first implementation would have
    // written.
    let row = group_member_record(&member(9, "abcd", GroupRole::Leader));
    assert_eq!(row.len(), GROUP_MEMBER_LEN);
    assert_eq!(&row[0..4], &9i32.to_be_bytes());
    assert_eq!(&row[4..8], b"abcd");
    assert_eq!(row[52], GroupRole::Leader.code());
    assert_ne!(row[52], 0);
    assert_eq!(row[53], 2, "division");
    assert_eq!(&row[54..56], &1234u16.to_be_bytes());
}

#[test]
fn a_member_not_in_a_lobby_gets_a_sentinel_rather_than_a_zero() {
    // Zero is a valid lobby index, so 0xff is written instead (inferred).
    let mut m = member(9, "abcd", GroupRole::Member);
    m.lobby = None;
    let row = group_member_record(&m);
    assert_eq!(row[58], MEMBER_NO_LOBBY);
    assert!(row[59..91].iter().all(|b| *b == 0), "and no lobby name");

    let placed = group_member_record(&member(9, "abcd", GroupRole::Member));
    assert_eq!(placed[58], 3);
    assert_eq!(&placed[59..66], b"England");
    assert_eq!(placed[91], MEMBER_LOBBY_MARKER);
}

#[test]
fn a_member_row_round_trips() {
    let row = group_member_record(&member(9, "abcd", GroupRole::Recruiter));
    assert_eq!(
        read_group_member(&row),
        Some((9, "abcd".to_string(), GroupRole::Recruiter, Some(3)))
    );
}

#[test]
fn an_applicant_row_carries_the_profile_id_twice() {
    // Plainly in the encoder, and not a transcription slip. What the second copy
    // is for is not established.
    let row = group_applicant_record(&member(9, "abcd", GroupRole::Applicant));
    assert_eq!(row.len(), GROUP_APPLICANT_LEN);
    assert_eq!(&row[0..4], &9i32.to_be_bytes());
    assert_eq!(&row[4..8], &9i32.to_be_bytes());
    assert_eq!(&row[8..12], b"abcd");
}

#[test]
fn a_group_summary_row_is_an_id_then_a_name() {
    let row = group_summary_record(&GroupSummary {
        id: GroupId(7),
        name: "Playmakers".into(),
    });
    assert_eq!(row.len(), GROUP_SUMMARY_LEN);
    assert_eq!(&row[0..4], &7i32.to_be_bytes());
    assert_eq!(&row[4..14], b"Playmakers");
}

#[test]
fn the_info_record_places_every_field_at_its_inferred_offset() {
    let leader = member(1, "captain", GroupRole::Leader);
    let record = group_info_record(&group(), Some(&leader), 5);
    assert_eq!(record.len(), GROUP_INFO_LEN);
    assert_eq!(
        &record[0..4],
        &[0, 0, 0, 0],
        "the first four bytes are never written"
    );
    assert_eq!(&record[4..8], &7i32.to_be_bytes(), "group id");
    assert_eq!(&record[8..18], b"Playmakers");
    assert_eq!(&record[56..60], &12i32.to_be_bytes(), "league position");
    assert_eq!(&record[60..64], &3400i32.to_be_bytes(), "points");
    assert_eq!(&record[64..66], &40u16.to_be_bytes(), "matches");
    assert_eq!(&record[66..68], &25u16.to_be_bytes(), "victories");
    assert_eq!(&record[68..70], &10u16.to_be_bytes(), "defeats");
    assert_eq!(&record[70..72], &5u16.to_be_bytes(), "draws");
    assert_eq!(&record[72..76], &1i32.to_be_bytes(), "leader profile id");
    assert_eq!(&record[76..83], b"captain");
    assert_eq!(record[124], 5, "members");
    assert_eq!(record[125], 16, "seats");
    assert_eq!(&record[126..130], &11i32.to_be_bytes(), "level");
    assert_eq!(record[130], 1, "recruiting");
    assert_eq!(&record[131..148], b"always recruiting");
    assert_eq!(&record[387..400], b"come and join");
}

#[test]
fn a_group_whose_leader_is_unknown_still_renders_at_full_length() {
    // The record is fixed-length; a missing name cannot shorten it.
    let record = group_info_record(&group(), None, 0);
    assert_eq!(record.len(), GROUP_INFO_LEN);
    assert!(record[72..124].iter().all(|b| *b == 0));
}

#[test]
fn an_over_long_comment_is_truncated_rather_than_running_into_the_next_field() {
    let mut g = group();
    g.recruit_comment = "x".repeat(500);
    g.comment = "y".repeat(500);
    let record = group_info_record(&g, None, 0);
    assert_eq!(record.len(), GROUP_INFO_LEN);
    // The recruiting comment fills its field and stops one byte short, leaving
    // room for the terminator, so it cannot reach the group comment's field.
    assert_eq!(record[385], b'x', "last byte of the recruiting comment");
    assert_eq!(record[386], 0, "its terminator");
    assert_eq!(
        record[387], b'y',
        "the group comment starts here regardless"
    );
}

// --- Lists -----------------------------------------------------------------

#[test]
fn lists_pack_several_rows_into_one_packet_and_split_at_the_captured_count() {
    // Unlike the room and player lists, which send a packet per entry. Six for
    // groups and members, eight for applicants.
    let members: Vec<GroupMember> = (0..7)
        .map(|n| member(n, &format!("p{n}"), GroupRole::Member))
        .collect();
    let packets = render(&Message::GroupMemberList(members));
    let entries: Vec<&(u16, Vec<u8>)> = packets
        .iter()
        .filter(|(id, _)| *id == ids::GROUP_MEMBERS_ENTRY)
        .collect();
    assert_eq!(entries.len(), 2, "seven rows at six per packet");
    assert_eq!(entries[0].1.len(), MEMBERS_PER_PACKET * GROUP_MEMBER_LEN);
    assert_eq!(entries[1].1.len(), GROUP_MEMBER_LEN);

    let applicants: Vec<GroupMember> = (0..9)
        .map(|n| member(n, &format!("p{n}"), GroupRole::Applicant))
        .collect();
    let packets = render(&Message::ApplicantList(applicants));
    let entries: Vec<&(u16, Vec<u8>)> = packets
        .iter()
        .filter(|(id, _)| *id == ids::GROUP_APPLICANTS_ENTRY)
        .collect();
    assert_eq!(entries.len(), 2, "nine rows at eight per packet");
}

#[test]
fn every_list_is_bracketed_even_when_empty() {
    for (message, begin, end) in [
        (
            Message::GroupMemberList(vec![]),
            ids::GROUP_MEMBERS_BEGIN,
            ids::GROUP_MEMBERS_END,
        ),
        (
            Message::ApplicantList(vec![]),
            ids::GROUP_APPLICANTS_BEGIN,
            ids::GROUP_APPLICANTS_END,
        ),
        (
            Message::GroupSearchResults(vec![]),
            ids::GROUP_SEARCH_BEGIN,
            ids::GROUP_SEARCH_END,
        ),
        (
            Message::GroupMatchList(vec![]),
            ids::GROUP_MATCHES_BEGIN,
            ids::GROUP_MATCHES_END,
        ),
        (
            Message::GroupBanList(vec![]),
            ids::GROUP_BANS_BEGIN,
            ids::GROUP_BANS_END,
        ),
    ] {
        let packets = render(&message);
        assert_eq!(
            packets.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![begin, end],
            "{message:?}"
        );
    }
}

// --- Replies ---------------------------------------------------------------

#[test]
fn each_acknowledgement_lands_on_request_plus_one() {
    for (message, id) in [
        (
            Message::GroupCreated { group: GroupId(1) },
            ids::GROUP_CREATE_REPLY,
        ),
        (Message::GroupApplied, ids::GROUP_APPLY_REPLY),
        (
            Message::GroupApplicationCancelled,
            ids::GROUP_APPLY_CANCEL_REPLY,
        ),
        (
            Message::GroupApplicantDecided,
            ids::GROUP_APPLICANT_DECIDE_REPLY,
        ),
        (Message::GroupInviteSent, ids::GROUP_INVITE_REPLY),
        (
            Message::GroupInviteAnswered,
            ids::GROUP_INVITE_RESPOND_REPLY,
        ),
        (
            Message::GroupInviteCancelled,
            ids::GROUP_INVITE_CANCEL_REPLY,
        ),
        (Message::GroupMemberKicked, ids::GROUP_KICK_REPLY),
        (Message::GroupMessagePosted, ids::GROUP_MESSAGE_REPLY),
        (Message::LeadershipOffered, ids::GROUP_LEADER_OFFER_REPLY),
        (Message::GroupLeft, ids::GROUP_LEAVE_REPLY),
        (Message::GroupDisbanded, ids::GROUP_DISBAND_REPLY),
        (
            Message::InvitePermissionChanged,
            ids::GROUP_PERMISSION_TOGGLE_REPLY,
        ),
        (Message::RecruitingChanged, ids::GROUP_RECRUITING_SET_REPLY),
        (Message::GroupCommentChanged, ids::GROUP_COMMENT_SET_REPLY),
    ] {
        let packets = render(&message);
        assert_eq!(packets.len(), 1, "{message:?}");
        assert_eq!(packets[0].0, id, "{message:?}");
        assert_eq!(packets[0].1.len(), 4, "{message:?}");
        assert_eq!(read_status(&packets[0].1), Some(STATUS_OK), "{message:?}");
    }
}

#[test]
fn the_leadership_answer_is_the_one_five_byte_status_in_this_protocol() {
    // Five bytes (inferred).
    let packets = render(&Message::LeadershipAnswered);
    assert_eq!(packets[0].0, ids::GROUP_LEADER_RESPOND_REPLY);
    assert_eq!(packets[0].1.len(), LEADERSHIP_REPLY_LEN);
    assert_eq!(LEADERSHIP_REPLY_LEN, 5);
    assert!(packets[0].1.iter().all(|b| *b == 0));
}

#[test]
fn the_leadership_outcome_is_one_byte_and_not_a_status() {
    // Zero for accepted, two for declined. Why two rather than one is not
    // established.
    let accepted = render(&Message::LeadershipResolved { accepted: true });
    let declined = render(&Message::LeadershipResolved { accepted: false });
    assert_eq!(accepted[0].0, ids::GROUP_LEADER_RESOLVED);
    assert_eq!(accepted[0].1, vec![LEADERSHIP_ACCEPTED]);
    assert_eq!(declined[0].1, vec![LEADERSHIP_DECLINED]);
    assert_eq!(LEADERSHIP_DECLINED, 2);
}

#[test]
fn an_invitation_outcome_keeps_its_two_shapes() {
    // One byte on acceptance, four on a full group, both inferred and both on
    // the same packet. Smoothing it over would be a guess about
    // which one the client actually reads.
    let accepted = render(&Message::GroupInviteResolved {
        outcome: GroupInviteOutcome::Accepted,
    });
    assert_eq!(accepted[0].0, ids::GROUP_INVITE_RESOLVED);
    assert_eq!(accepted[0].1.len(), 1);

    let full = render(&Message::GroupInviteResolved {
        outcome: GroupInviteOutcome::GroupFull,
    });
    assert_eq!(full[0].0, ids::GROUP_INVITE_RESOLVED);
    assert_eq!(full[0].1.len(), 4);
    assert_eq!(read_status(&full[0].1), Some(FRIEND_LIST_FULL));

    // A withdrawn or declined offer goes on a different packet entirely.
    let declined = render(&Message::GroupInviteResolved {
        outcome: GroupInviteOutcome::Declined,
    });
    assert_eq!(declined[0].0, ids::GROUP_INVITE_WITHDRAWN);
    assert_eq!(read_status(&declined[0].1), Some(FRIEND_OFFER_DECLINED));
}

#[test]
fn both_offers_arrive_carrying_who_made_them() {
    for (message, id) in [
        (
            Message::GroupInviteReceived { from: ProfileId(9) },
            ids::GROUP_INVITE_OFFER,
        ),
        (
            Message::LeadershipOfferReceived { from: ProfileId(9) },
            ids::GROUP_LEADER_OFFERED,
        ),
    ] {
        let packets = render(&message);
        assert_eq!(packets[0].0, id, "{message:?}");
        assert_eq!(packets[0].1, 9i32.to_be_bytes(), "{message:?}");
    }
}

#[test]
fn the_info_reply_carries_the_whole_record() {
    let detail = GroupDetail {
        group: group(),
        leader: None,
        members: 1,
    };
    let packets = render(&Message::GroupInfo(Box::new(detail)));
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0].0, ids::GROUP_INFO);
    assert_eq!(packets[0].1.len(), GROUP_INFO_LEN);
}

// --- Refusals --------------------------------------------------------------

#[test]
fn a_refused_group_operation_lands_on_its_own_reply_packet() {
    for (operation, expected) in [
        (Operation::CreateGroup, ids::GROUP_CREATE_REPLY),
        (Operation::ApplyToGroup, ids::GROUP_APPLY_REPLY),
        (Operation::InviteToGroup, ids::GROUP_INVITE_REPLY),
        (Operation::KickFromGroup, ids::GROUP_KICK_REPLY),
        (Operation::DisbandGroup, ids::GROUP_DISBAND_REPLY),
        (Operation::LeaveGroup, ids::GROUP_LEAVE_REPLY),
        (
            Operation::RespondToLeadership,
            ids::GROUP_LEADER_RESPOND_REPLY,
        ),
    ] {
        let msg = Message::Rejected {
            operation,
            reason: Reject::NotLeader,
        };
        let packets = render(&msg);
        assert_eq!(packets[0].0, expected, "{operation:?}");
        assert!(
            read_status(&packets[0].1).is_some_and(|c| c < 0),
            "{operation:?}"
        );
    }
}

#[test]
fn a_refused_group_list_gets_an_empty_run() {
    for (operation, begin, end) in [
        (
            Operation::SearchGroups,
            ids::GROUP_SEARCH_BEGIN,
            ids::GROUP_SEARCH_END,
        ),
        (
            Operation::ListApplicants,
            ids::GROUP_APPLICANTS_BEGIN,
            ids::GROUP_APPLICANTS_END,
        ),
        (
            Operation::ListGroupMembers,
            ids::GROUP_MEMBERS_BEGIN,
            ids::GROUP_MEMBERS_END,
        ),
        (
            Operation::ListGroupMatches,
            ids::GROUP_MATCHES_BEGIN,
            ids::GROUP_MATCHES_END,
        ),
        (
            Operation::ListGroupBans,
            ids::GROUP_BANS_BEGIN,
            ids::GROUP_BANS_END,
        ),
    ] {
        let msg = Message::Rejected {
            operation,
            reason: Reject::NotAuthenticated,
        };
        let packets = render(&msg);
        assert_eq!(
            packets.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![begin, end],
            "{operation:?}"
        );
    }
}

#[test]
fn a_taken_group_name_draws_its_own_code() {
    let msg = Message::Rejected {
        operation: Operation::CreateGroup,
        reason: Reject::GroupNameTaken,
    };
    assert_eq!(read_status(&render(&msg)[0].1), Some(GROUP_NAME_TAKEN));
    // Same family as every other code in this protocol.
    assert_eq!((GROUP_NAME_TAKEN as u32) & 0xffffff00, 0xfffffd00);
}

// --- Against the recorded session -----------------------------------------------

/// What the recorded session shows all twenty-two with, which is its default
/// answer.
///
/// It settles the reply ids and nothing else: there is no group surface there
/// to compare behaviour against.
fn captured_corpus() -> Option<serde_json::Value> {
    let text = support::capture("seam/captured-fb-groups.json")?;
    Some(serde_json::from_str(&text).expect("valid corpus"))
}

#[test]
fn the_five_list_requests_are_where_we_deliberately_send_more_than_the_capture() {
    // Probed: the recorded session answers each of these with one packet,
    // because its default answer is request + 1 and knows nothing about
    // lists. We send a begin and an end (inferred). A client waiting on an
    // end marker that never arrives hangs, which is the failure the whole
    // seam discipline exists to prevent.
    //
    // Every other group request matches the capture packet for packet;
    // this test names the five that do not so the divergence cannot quietly
    // grow.
    let Some(v) = captured_corpus() else { return };
    for (case, message, begin, end) in [
        (
            "group_search",
            Message::GroupSearchResults(vec![]),
            ids::GROUP_SEARCH_BEGIN,
            ids::GROUP_SEARCH_END,
        ),
        (
            "group_applicants",
            Message::ApplicantList(vec![]),
            ids::GROUP_APPLICANTS_BEGIN,
            ids::GROUP_APPLICANTS_END,
        ),
        (
            "group_members",
            Message::GroupMemberList(vec![]),
            ids::GROUP_MEMBERS_BEGIN,
            ids::GROUP_MEMBERS_END,
        ),
        (
            "group_matches",
            Message::GroupMatchList(vec![]),
            ids::GROUP_MATCHES_BEGIN,
            ids::GROUP_MATCHES_END,
        ),
        (
            "group_bans",
            Message::GroupBanList(vec![]),
            ids::GROUP_BANS_BEGIN,
            ids::GROUP_BANS_END,
        ),
    ] {
        let captured_reply = v[case]["packets"].as_array().expect("packets");
        assert_eq!(
            captured_reply.len(),
            1,
            "{case}: the recorded session sends only a begin"
        );
        assert_eq!(
            captured_reply[0]["id"].as_u64().unwrap() as u16,
            begin,
            "{case}"
        );
        assert_eq!(
            render(&message)
                .iter()
                .map(|(id, _)| *id)
                .collect::<Vec<_>>(),
            vec![begin, end],
            "{case}"
        );
    }
}

#[test]
fn the_capture_agrees_on_every_reply_id() {
    let Some(v) = captured_corpus() else { return };
    for (name, case) in v.as_object().expect("object") {
        let request = case["request"].as_u64().expect("request") as u16;
        let packets = case["packets"].as_array().expect("packets");
        assert_eq!(packets.len(), 1, "{name}");
        let reply = packets[0]["id"].as_u64().expect("id") as u16;
        assert_eq!(reply, request + 1, "{name}");
    }
}

#[test]
fn the_captured_request_bodies_are_the_ones_we_parse() {
    let Some(v) = captured_corpus() else { return };
    for (name, case) in v.as_object().expect("object") {
        let id = case["request"].as_u64().expect("request") as u16;
        let hex = case["request_body"].as_str().expect("request_body");
        let body: Vec<u8> = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
            .collect();
        assert!(
            matches!(parse(id, &body), Parsed::Command(_)),
            "{name} ({id:#06x})"
        );
    }
}

// --- The four requests that were answered by the default status --------------

#[test]
fn the_board_post_requests_carry_one_key_each() {
    // READ: 0xb74d8f writes one big-endian u16, 0xb74e5f one big-endian u32.
    assert!(matches!(
        command(ids::GROUP_POST_BY_KEY, &[0x01, 0x02]),
        Command::ActOnGroupPostByKey { key: 0x0102, .. }
    ));
    assert!(matches!(
        command(ids::GROUP_POST_BY_ID, &0x0102_0304i32.to_be_bytes()),
        Command::ActOnGroupPostById {
            id: 0x0102_0304,
            ..
        }
    ));
    assert!(matches!(
        parse(ids::GROUP_POST_BY_KEY, &[1]),
        Parsed::Malformed
    ));
}

#[test]
fn unban_names_a_ban_list_row_and_the_leader_cancel_is_bare() {
    assert!(matches!(
        command(ids::GROUP_UNBAN, &9i32.to_be_bytes()),
        Command::UnbanFromGroup {
            profile: ProfileId(9),
            ..
        }
    ));
    assert!(matches!(
        command(ids::GROUP_LEADER_CANCEL, &[]),
        Command::CancelLeadershipOffer { .. }
    ));
}

#[test]
fn the_four_answers_are_one_u32_status_on_the_id_the_client_reads() {
    // READ: the parsers at 0xb74cd0-0xb74f90 take id + 1 and read one u32.
    for (message, id) in [
        (Message::GroupPostKeyHandled, ids::GROUP_POST_BY_KEY_REPLY),
        (Message::GroupPostIdHandled, ids::GROUP_POST_BY_ID_REPLY),
        (Message::GroupBanLifted, ids::GROUP_UNBAN_REPLY),
        (
            Message::LeadershipOfferCancelled,
            ids::GROUP_LEADER_CANCEL_REPLY,
        ),
    ] {
        let packets = render(&message);
        assert_eq!(packets.len(), 1, "{message:?}");
        assert_eq!(packets[0].0, id);
        assert_eq!(read_status(&packets[0].1), Some(STATUS_OK));
    }
}

#[test]
fn a_refusal_of_each_goes_to_its_own_reply_id() {
    for (operation, id) in [
        (Operation::ActOnGroupPostByKey, ids::GROUP_POST_BY_KEY_REPLY),
        (Operation::ActOnGroupPostById, ids::GROUP_POST_BY_ID_REPLY),
        (Operation::UnbanFromGroup, ids::GROUP_UNBAN_REPLY),
        (
            Operation::CancelLeadershipOffer,
            ids::GROUP_LEADER_CANCEL_REPLY,
        ),
    ] {
        let packets = render(&Message::Rejected {
            operation,
            reason: Reject::NotLeader,
        });
        assert_eq!(packets.len(), 1, "{operation:?}");
        assert_eq!(packets[0].0, id);
        assert_ne!(read_status(&packets[0].1), Some(STATUS_OK));
    }
}

#[test]
fn a_ban_list_row_is_an_id_then_a_name_padded_to_48() {
    // READ: the entry parser at 0xb750f0 takes a u32 then 0x30 bytes per row.
    let row = group_ban_record(&member(9, "Rival", GroupRole::Member));
    assert_eq!(row.len(), GROUP_BAN_LEN);
    assert_eq!(&row[..4], &9i32.to_be_bytes());
    assert_eq!(&row[4..9], b"Rival");
    assert!(row[9..].iter().all(|b| *b == 0));
}

#[test]
fn a_ban_list_is_bracketed_and_its_rows_are_packed() {
    let rows: Vec<GroupMember> = (1..=7)
        .map(|i| member(i, &format!("p{i}"), GroupRole::Member))
        .collect();
    let packets = render(&Message::GroupBanList(rows));
    let ids_seen: Vec<u16> = packets.iter().map(|(id, _)| *id).collect();
    assert_eq!(
        ids_seen,
        vec![
            ids::GROUP_BANS_BEGIN,
            ids::GROUP_BANS_ENTRY,
            ids::GROUP_BANS_ENTRY,
            ids::GROUP_BANS_END
        ]
    );
    assert_eq!(packets[1].1.len(), BANS_PER_PACKET * GROUP_BAN_LEN);
    assert_eq!(packets[2].1.len(), GROUP_BAN_LEN);
}
