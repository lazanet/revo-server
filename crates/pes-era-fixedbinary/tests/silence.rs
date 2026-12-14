//! Guards against a domain message that no title profile renders.
//!
//! The World produces `Message` values and knows nothing about packets; each
//! `TitleProfile::render` turns them into wire bytes for its own dialect. A
//! variant the World can emit and a profile does not render produces no bytes at
//! all: the client sits waiting and neither side reports anything, because
//! nothing on the server considers this a failure. `Message::TeamSelected` was
//! exactly that in both dialects until commit f415d44, and the answer had been
//! sitting untested in the corpus since it was recorded. This file is the guard
//! that failure needed and did not have.
//!
//! For every `Message` variant, one sample value is rendered through every
//! dialect. A pair that produces no packets at all is either a documented,
//! deliberate gap (a message that belongs to the other dialect, or a wire layout
//! with no source yet) or it is silence the World can actually put on the wire.
//! Only the first kind belongs in [`DELIBERATELY_SILENT`]; see that constant's
//! doc for what earns an entry.

use std::collections::BTreeSet;

use pes_era_fixedbinary::profile_pes2008::Pes2008Profile;
use pes_era_fixedbinary::profile_pes2009::Pes2009Profile;
use pes_era_fixedbinary::profile_pes5::Pes5Profile;
use pes_era_fixedbinary::Pes6Profile;
use pes_runtime::{PacketBuf, TitleProfile};
use pes_world::command::Message;

mod support;
use support::samples::samples;

/// Count of `Message` variants, as of this writing.
///
/// Move this number whenever `Message` gains or loses a variant, in the same
/// change that updates `variant_name` and `samples`.
const MESSAGE_VARIANT_COUNT: usize = 161;

/// Name one `Message` variant.
///
/// Exhaustive on purpose, with no `_` arm: adding a variant to `Message` breaks
/// this match, and the compiler error is what tells whoever added it to add a
/// sample in `samples` too. Losing that guard to a wildcard would let a new
/// variant go unsampled and this whole file would stop meaning anything for it.
fn variant_name(m: &Message) -> &'static str {
    match m {
        Message::Rejected { .. } => "Rejected",
        Message::LoggedIn { .. } => "LoggedIn",
        Message::ProfileList(_) => "ProfileList",
        Message::ProfileCreated { .. } => "ProfileCreated",
        Message::ProfileDeleted { .. } => "ProfileDeleted",
        Message::SidesAssigned { .. } => "SidesAssigned",
        Message::GameSettings(_) => "GameSettings",
        Message::ParticipationChanged { .. } => "ParticipationChanged",
        Message::SidesAcknowledged => "SidesAcknowledged",
        Message::MatchStartAcknowledged => "MatchStartAcknowledged",
        Message::MatchStateAcknowledged => "MatchStateAcknowledged",
        Message::MenuFriendList(_) => "MenuFriendList",
        Message::LagOutAcknowledged => "LagOutAcknowledged",
        Message::QuickMatchReported(_) => "QuickMatchReported",
        Message::QuickMatchEnded { .. } => "QuickMatchEnded",
        Message::QuickMatchSettings(_) => "QuickMatchSettings",
        Message::QuickMatchSettingsTaken => "QuickMatchSettingsTaken",
        Message::QuickMatchRelayed { .. } => "QuickMatchRelayed",
        Message::QuickMatchRelayTaken { .. } => "QuickMatchRelayTaken",
        Message::QuickMatchReadyChanged { .. } => "QuickMatchReadyChanged",
        Message::QuickMatchOpponentLeft => "QuickMatchOpponentLeft",
        Message::RoomSetupAbandoned => "RoomSetupAbandoned",
        Message::Accepted { .. } => "Accepted",
        Message::GameSettingsAcknowledged => "GameSettingsAcknowledged",
        Message::SpectatingAcknowledged => "SpectatingAcknowledged",
        Message::MatchSetupAdvanced { .. } => "MatchSetupAdvanced",
        Message::LobbyUserList { .. } => "LobbyUserList",
        Message::ProfileDetail(_) => "ProfileDetail",
        Message::PeerLocation { .. } => "PeerLocation",
        Message::RoomOwnerChanged { .. } => "RoomOwnerChanged",
        Message::RoomSettings(_) => "RoomSettings",
        Message::SpectatorInfo(_) => "SpectatorInfo",
        Message::ProfileSelected { .. } => "ProfileSelected",
        Message::LobbyProfileSelected(_) => "LobbyProfileSelected",
        Message::LobbyList(_) => "LobbyList",
        Message::LobbyJoined { .. } => "LobbyJoined",
        Message::LobbyLeft { .. } => "LobbyLeft",
        Message::LobbyOccupantArrived { .. } => "LobbyOccupantArrived",
        Message::LobbyOccupantMoved { .. } => "LobbyOccupantMoved",
        Message::LobbyOccupantLeft { .. } => "LobbyOccupantLeft",
        Message::RoomList(_) => "RoomList",
        Message::RoomInvitations(_) => "RoomInvitations",
        Message::RoomInvitationReceived(_) => "RoomInvitationReceived",
        Message::RoomJoined { .. } => "RoomJoined",
        Message::RoomLeft { .. } => "RoomLeft",
        Message::RoomOccupantArrived { .. } => "RoomOccupantArrived",
        Message::RoomOccupantLeft { .. } => "RoomOccupantLeft",
        Message::PeerAddresses { .. } => "PeerAddresses",
        Message::ChatPosted(_) => "ChatPosted",
        Message::GuestSet { .. } => "GuestSet",
        Message::KickedFromRoom { .. } => "KickedFromRoom",
        Message::NoticeReceived { .. } => "NoticeReceived",
        Message::MatchResult { .. } => "MatchResult",
        Message::OpponentGaveUp => "OpponentGaveUp",
        Message::QuickMatchPaired { .. } => "QuickMatchPaired",
        Message::MatchCheckVerdict { .. } => "MatchCheckVerdict",
        Message::TurnAddressReceived { .. } => "TurnAddressReceived",
        Message::ReadyChanged { .. } => "ReadyChanged",
        Message::MatchStarting { .. } => "MatchStarting",
        Message::TeamSelected { .. } => "TeamSelected",
        Message::RoomUpdated(_) => "RoomUpdated",
        Message::MatchFinished { .. } => "MatchFinished",
        Message::QuickMatchSearching => "QuickMatchSearching",
        Message::QuickMatchCancelled => "QuickMatchCancelled",
        Message::QuickMatchFound { .. } => "QuickMatchFound",
        Message::QuickMatchRoom { .. } => "QuickMatchRoom",
        Message::QuickMatchLegacyEmpty => "QuickMatchLegacyEmpty",
        Message::LegacyQuickMatch(_) => "LegacyQuickMatch",
        Message::PlayerSearchResults(_) => "PlayerSearchResults",
        Message::FriendRequestSent => "FriendRequestSent",
        Message::FriendRequestReceived { .. } => "FriendRequestReceived",
        Message::FriendRequestAnswered => "FriendRequestAnswered",
        Message::FriendRequestAccepted => "FriendRequestAccepted",
        Message::FriendRequestFailed { .. } => "FriendRequestFailed",
        Message::FriendRequestCancelled => "FriendRequestCancelled",
        Message::FriendRemoved { .. } => "FriendRemoved",
        Message::FriendListEntryAdded(_) => "FriendListEntryAdded",
        Message::FriendListEntryRemoved { .. } => "FriendListEntryRemoved",
        Message::PlayerBlocked => "PlayerBlocked",
        Message::PlayerUnblocked => "PlayerUnblocked",
        Message::FriendList(_) => "FriendList",
        Message::InboxList(_) => "InboxList",
        Message::SocialOverview { .. } => "SocialOverview",
        Message::FollowsUpdated => "FollowsUpdated",
        Message::FollowLocked => "FollowLocked",
        Message::FollowList(_) => "FollowList",
        Message::MatchRejectsUpdated { .. } => "MatchRejectsUpdated",
        Message::MatchRejectList { .. } => "MatchRejectList",
        Message::PublicProfileSet => "PublicProfileSet",
        Message::PlayerCard(_) => "PlayerCard",
        Message::CoopProfile(_) => "CoopProfile",
        Message::MailSent { .. } => "MailSent",
        Message::MailReceived(_) => "MailReceived",
        Message::MailList { .. } => "MailList",
        Message::MailDetail { .. } => "MailDetail",
        Message::MailDeleted { .. } => "MailDeleted",
        Message::ChallengeReceived { .. } => "ChallengeReceived",
        Message::ChallengeAccepted { .. } => "ChallengeAccepted",
        Message::ChallengeRefused => "ChallengeRefused",
        Message::ChallengeSettled { .. } => "ChallengeSettled",
        Message::ChallengeWithdrawn => "ChallengeWithdrawn",
        Message::ChallengeCancelled => "ChallengeCancelled",
        Message::ChallengerDropped => "ChallengerDropped",
        Message::MatchAbandonedByDrop => "MatchAbandonedByDrop",
        Message::MatchTimeSet { .. } => "MatchTimeSet",
        Message::ParticipationAcknowledged { .. } => "ParticipationAcknowledged",
        Message::ReadyAcknowledged => "ReadyAcknowledged",
        Message::FavouritePlayerSet => "FavouritePlayerSet",
        Message::Settings { .. } => "Settings",
        Message::GoalRecorded => "GoalRecorded",
        Message::MatchExited { .. } => "MatchExited",
        Message::GroupSearchResults(_) => "GroupSearchResults",
        Message::GroupInfo(_) => "GroupInfo",
        Message::GroupCreated { .. } => "GroupCreated",
        Message::GroupApplied => "GroupApplied",
        Message::GroupApplicationCancelled => "GroupApplicationCancelled",
        Message::GroupApplicantDecided => "GroupApplicantDecided",
        Message::ApplicantList(_) => "ApplicantList",
        Message::GroupInviteSent => "GroupInviteSent",
        Message::GroupInviteReceived { .. } => "GroupInviteReceived",
        Message::GroupInviteAnswered => "GroupInviteAnswered",
        Message::GroupInviteResolved { .. } => "GroupInviteResolved",
        Message::GroupInviteCancelled => "GroupInviteCancelled",
        Message::GroupMemberKicked => "GroupMemberKicked",
        Message::GroupMemberList(_) => "GroupMemberList",
        Message::GroupMatchList(_) => "GroupMatchList",
        Message::GroupMessagePosted => "GroupMessagePosted",
        Message::GroupBanList(_) => "GroupBanList",
        Message::GroupBanLifted => "GroupBanLifted",
        Message::LeadershipOfferCancelled => "LeadershipOfferCancelled",
        Message::GroupPostKeyHandled => "GroupPostKeyHandled",
        Message::GroupPostIdHandled => "GroupPostIdHandled",
        Message::LeadershipOffered => "LeadershipOffered",
        Message::LeadershipOfferReceived { .. } => "LeadershipOfferReceived",
        Message::LeadershipAnswered => "LeadershipAnswered",
        Message::LeadershipResolved { .. } => "LeadershipResolved",
        Message::GroupLeft => "GroupLeft",
        Message::GroupDisbanded => "GroupDisbanded",
        Message::InvitePermissionChanged => "InvitePermissionChanged",
        Message::RecruitingChanged => "RecruitingChanged",
        Message::GroupCommentChanged => "GroupCommentChanged",
        Message::GroupRecords { .. } => "GroupRecords",
        Message::GroupRequests { .. } => "GroupRequests",
        Message::GroupPlaceOffered => "GroupPlaceOffered",
        Message::GroupOfferWithdrawn => "GroupOfferWithdrawn",
        Message::GroupOfferAnswered => "GroupOfferAnswered",
        Message::GroupRequestsAnswered { .. } => "GroupRequestsAnswered",
        Message::GroupSettingsChanged => "GroupSettingsChanged",
        Message::GroupEntered { .. } => "GroupEntered",
        Message::GroupCard { .. } => "GroupCard",
        Message::TeamMatch(_) => "TeamMatch",
        Message::SessionRoom(_) => "SessionRoom",
        Message::Competition(_) => "Competition",
        Message::MemberChallenge(_) => "MemberChallenge",
        Message::PlayerRecord(_) => "PlayerRecord",
        Message::RoomScore(_) => "RoomScore",
        Message::Ranking(_) => "Ranking",
        Message::Division(_) => "Division",
        Message::QuickMatchNumbers(_) => "QuickMatchNumbers",
        Message::RoomRelayed { .. } => "RoomRelayed",
        Message::Coop(_) => "Coop",
    }
}

#[test]
fn samples_cover_every_variant_exactly_once() {
    let all = samples();
    assert_eq!(
        all.len(),
        MESSAGE_VARIANT_COUNT,
        "samples() should hold exactly one value per Message variant"
    );

    let names: BTreeSet<&str> = all.iter().map(variant_name).collect();
    assert_eq!(
        names.len(),
        all.len(),
        "a variant appears more than once in samples() while another is missing entirely"
    );
    assert_eq!(
        names.len(),
        MESSAGE_VARIANT_COUNT,
        "samples() is missing a variant"
    );
}
/// Silence that is a gap rather than a decision.
///
/// Every pair here is a message the World can emit and the named dialect does
/// not render. None of them has a reason; they are listed so that the guard can
/// fail on *new* silence while the backlog is worked down, and so the size of
/// the backlog is a number in the repository rather than an impression.
///
/// **This list may only shrink.** Adding to it is how the failure this file
/// exists to catch would be re-admitted. A pair that starts rendering fails the
/// test until its entry is deleted.
///
/// Most of the PES5 entries are the same fact stated many times: that dialect's
/// `render` handles about fifteen messages and drops the rest, so its coverage
/// is roughly what `docs/coverage.md` calls "read from a captured
/// server's source, not confirmed against its wire". The PES6 entries are narrower and
/// more surprising, since that dialect is the one this project claims is
/// finished.
const UNRENDERED: &[(&str, &str)] = &[
    ("Pes5Profile", "GameSettings"),
    ("Pes5Profile", "LobbyLeft"),
    ("Pes5Profile", "MatchFinished"),
    ("Pes5Profile", "ParticipationAcknowledged"),
    ("Pes5Profile", "ParticipationChanged"),
    ("Pes5Profile", "PeerAddresses"),
    ("Pes5Profile", "RoomOccupantArrived"),
    ("Pes5Profile", "RoomOwnerChanged"),
    ("Pes5Profile", "SpectatorInfo"),
    ("Pes6Profile", "LobbyLeft"),
    ("Pes6Profile", "MatchFinished"),
    ("Pes6Profile", "RoomOccupantArrived"),
    // PES 2009 delegates every message whose layout it does not change to
    // PES6's renderer, so it inherits PES6's backlog, less the one arrival
    // notice its replay shows (`0x4220`).
    ("Pes2009Profile", "LobbyLeft"),
    ("Pes2009Profile", "MatchFinished"),
    ("Pes2009Profile", "RoomOccupantArrived"),
];

/// Pairs where a profile is known and provably meant to render nothing for a
/// message, with the specific reason.
///
/// A pair earns a place here only when the code states why: which dialect the
/// message actually belongs to, with the parse-side or comment evidence that it
/// can never be produced for the other one, or which wire layout genuinely has
/// no source yet, per the `_ => {}` arms in both profiles' `render`.
///
/// What does **not** earn a place here is "the other profile does not render it
/// either" or "this profile's own comment says silence is fine in general".
/// `Message::TeamSelected` had exactly that shape of justification in both
/// dialects and was still a real bug: nobody had rendered it, and a captured
/// answer sat untested until a new packet capture caught the silence. An entry
/// here is a claim this test can be wrong to trust, so it has to be checked
/// against the code, not against whether the test currently fails.
/// What PES 2008's profile leaves unrendered beyond what PES 2009's does.
const PES2008_SILENT: &[(&str, &str)] = &[
    // The client has no lobby: it is put in its title's lobby on `0x4100`,
    // and never asked to join one (READ, its message table has no `0x4202`).
    (
        "LobbyJoined",
        "the lobby join is the server's own, on 0x4100",
    ),
    (
        "LobbyOccupantArrived",
        "the lobby join is the server's own, on 0x4100",
    ),
    (
        "LobbyOccupantLeft",
        "the lobby join is the server's own, on 0x4100",
    ),
    // The match starts on the owner's own `0x4369`; the client never sends
    // `0x4360` and syncs its players over its own link (OBSERVED).
    (
        "MatchStarting",
        "the client starts its match itself, on 0x4369",
    ),
    (
        "MatchStartAcknowledged",
        "the client starts its match itself, on 0x4369",
    ),
    (
        "SidesAssigned",
        "the client starts its match itself, on 0x4369",
    ),
    (
        "QuickMatchRelayed",
        "the quick match's sides sync over the players' own link",
    ),
];

const DELIBERATELY_SILENT: &[(&str, &str, &str)] = &[
    // Only `Command::LegacyQuickMatch` makes the World wrap quick match
    // messages this way, and only PES6's parse table produces that command.
    ("Pes5Profile", "LegacyQuickMatch", "only PES6's 0x4a00 produces Command::LegacyQuickMatch"),
    // PES5 and PES6 have no room invitations; PES 2009 lists its invitations
    // when its Messages menu is opened (OBSERVED), so none needs telling.
    ("Pes5Profile", "RoomInvitationReceived", "no room invitations on PES5"),
    ("Pes6Profile", "RoomInvitationReceived", "no room invitations on PES6"),
    ("Pes2009Profile", "RoomInvitationReceived", "PES 2009 fetches its list when its Messages menu opens"),
    // The one `Accepted` sample is `Operation::SetComment`, PES6's `0x4110`.
    // PES5's `0x4110` is the favourite team (READ, a u16 from `0x83c750`), so
    // no PES5 parse produces `SetComment`, and the client routes no `0x4111`.
    // Every other `Accepted` renders on PES5 through `reply_packet_for`.
    ("Pes5Profile", "Accepted", "the sample is Accepted{SetComment}; PES5 has no comment request and routes no 0x4111"),
    // READ from pes5.exe: the client routes no reply to its friend offer
    // `0x4504` (no `0x4505` in any dispatcher); the asker waits for `0x4506`,
    // which `FriendRequestAccepted` and `FriendRequestFailed` render.
    ("Pes5Profile", "FriendRequestSent", "the PES5 client routes no answer to 0x4504; it waits for 0x4506"),
    // Command::SendNotice comes only from the key-value era's CMD_SEND_NOTICE;
    // neither fixed-binary parse table produces it, so the World never emits
    // this message for a PES5 or PES6 connection.
    ("Pes5Profile", "NoticeReceived", "key-value era only (CMD_SEND_NOTICE)"),
    ("Pes6Profile", "NoticeReceived", "key-value era only (CMD_SEND_NOTICE)"),
    // Command::ReportMatch comes only from the key-value era's in-match
    // reports; the fixed-binary era reports its matches through its own
    // commands and messages.
    ("Pes5Profile", "MatchResult", "key-value era only (Command::ReportMatch)"),
    ("Pes6Profile", "MatchResult", "key-value era only (Command::ReportMatch)"),
    ("Pes5Profile", "OpponentGaveUp", "key-value era only (Command::ReportMatch)"),
    ("Pes6Profile", "OpponentGaveUp", "key-value era only (Command::ReportMatch)"),
    // The fixed-binary quick match joins through GetQuickMatch and the room's
    // own address exchange; the member list is PES 2013's.
    ("Pes6Profile", "QuickMatchPaired", "sent alongside QuickMatchFound; PES 2013 member notice"),
    // Command::SetGuest and Command::KickFromRoom come only from the key-value
    // era's CMD_SET_GUEST and CMD_KICK_ROOMMEMBER; neither fixed-binary parse
    // table produces them.
    ("Pes5Profile", "GuestSet", "key-value era only (CMD_SET_GUEST)"),
    ("Pes6Profile", "GuestSet", "key-value era only (CMD_SET_GUEST)"),
    ("Pes5Profile", "KickedFromRoom", "key-value era only (CMD_KICK_ROOMMEMBER)"),
    ("Pes6Profile", "KickedFromRoom", "key-value era only (CMD_KICK_ROOMMEMBER)"),
    // Command::ReportMatchCheck comes only from PES 2021's relay-check report.
    ("Pes5Profile", "MatchCheckVerdict", "PES 2021 only (CMD_SET_GAMERELAY_CHECK_RES)"),
    ("Pes5Profile", "TurnAddressReceived", "PES 2021 only (CMD_SEND_TURN_ADDRESS_DATA)"),
    ("Pes6Profile", "TurnAddressReceived", "PES 2021 only (CMD_SEND_TURN_ADDRESS_DATA)"),
    ("Pes2009Profile", "TurnAddressReceived", "PES 2021 only (CMD_SEND_TURN_ADDRESS_DATA)"),
    ("Pes6Profile", "MatchCheckVerdict", "PES 2021 only (CMD_SET_GAMERELAY_CHECK_RES)"),
    // PES6 joins a room directly on 0x4320; PES5 asks its owner on the same id.
    // Only Pes5Profile's parse table produces Command::Challenge,
    // Command::RespondToChallenge and Command::CancelChallenge with the meaning
    // that leads here (Pes6Profile parses the two response ids too, for a
    // client that sent one anyway, but a PES6 room can never hold an
    // outstanding challenge in the first place, since nothing on that dialect
    // can open one). See command.rs's "The PES5 challenge flow" section and
    // profile_pes5.rs's module doc, which lists the challenge ids under "Ids
    // this dialect has that PES6 does not".
    ("Pes6Profile", "ChallengeReceived", "PES5-only challenge flow; PES6 joins rooms directly"),
    ("Pes6Profile", "ChallengeAccepted", "PES5-only challenge flow; PES6 joins rooms directly"),
    ("Pes6Profile", "ChallengeRefused", "PES5-only challenge flow; PES6 joins rooms directly"),
    ("Pes6Profile", "ChallengeSettled", "PES5-only challenge flow; PES6 joins rooms directly"),
    ("Pes6Profile", "ChallengeWithdrawn", "PES5-only challenge flow; PES6 joins rooms directly"),
    ("Pes6Profile", "ChallengerDropped", "PES5-only challenge flow; PES6 joins rooms directly"),
    ("Pes6Profile", "MatchAbandonedByDrop", "PES5's 0x4375 notice; PES6 reports goals on 0x4375 and learns a drop from its own peer link"),
    ("Pes6Profile", "ChallengeCancelled", "PES5-only challenge flow; PES6 joins rooms directly"),
    // PES6 sets match length inside its opaque game-settings blob
    // (Message::GameSettings), not through a decoded command. Pes6Profile's
    // parse table has no arm producing Command::SetMatchTime, so the World
    // never emits this message for a PES6 connection. See profile_pes5.rs's
    // "the match, which PES5 drives on its own ids" comment, which names
    // 0x4364 as a PES5-only id with "different bodies" on PES6's side.
    (
        "Pes6Profile",
        "MatchTimeSet",
        "PES6 carries match length inside its opaque game-settings blob, not a decoded command",
    ),
    // "So `AssignSides` and the four-slot player-settings packet have no PES5
    // equivalent" - profile_pes5.rs's module doc, under "What PES5 does not
    // have". PES5 plays one-a-side with no rating, so there is no wire record
    // for this to fill.
    ("Pes5Profile", "SidesAssigned", "PES5 has no two-a-side match; no AssignSides equivalent exists"),
    ("Pes5Profile", "SidesAcknowledged", "PES5 has no two-a-side match; no AssignSides equivalent exists"),
    // Only Pes6Profile's table produces Command::StartMatch; 0x4360 is PES5's
    // ready toggle, and PES5's match starts from readiness.
    ("Pes5Profile", "MatchStartAcknowledged", "0x4360 is PES5's ready toggle; Command::StartMatch is PES6's"),
    ("Pes5Profile", "LagOutAcknowledged", "only Pes6Profile's table produces Command::LagOut"),
    ("Pes5Profile", "QuickMatchReported", "the 0x60xx quick match reports are in Pes6Profile's table only"),
    ("Pes5Profile", "QuickMatchEnded", "the 0x60xx quick match reports are in Pes6Profile's table only"),
    ("Pes5Profile", "QuickMatchSettings", "the 0x60xx quick match reports are in Pes6Profile's table only"),
    ("Pes5Profile", "QuickMatchSettingsTaken", "the 0x60xx quick match reports are in Pes6Profile's table only"),
    ("Pes5Profile", "QuickMatchRelayed", "the 0x60xx quick match reports are in Pes6Profile's table only"),
    ("Pes5Profile", "QuickMatchRelayTaken", "the 0x60xx quick match reports are in Pes6Profile's table only"),
    ("Pes5Profile", "QuickMatchReadyChanged", "the 0x60xx quick match reports are in Pes6Profile's table only"),
    ("Pes5Profile", "QuickMatchOpponentLeft", "the 0x60xx quick match reports are in Pes6Profile's table only"),
    // Pes5Profile's parse table has no 0x436c arm, so Command::SetGameSettings
    // is never produced for a PES5 connection.
    ("Pes5Profile", "GameSettingsAcknowledged", "PES5 has no game-settings request; 0x436c is not in its table"),
    // 0x4366 is PES5's team pick; only Pes6Profile's table produces
    // Command::Spectate.
    ("Pes5Profile", "SpectatingAcknowledged", "0x4366 is PES5's team pick; Command::Spectate is PES6's"),
    // TitleSpec::steps_match_setup is false for PES5, so the World never
    // steps a PES5 room through the pre-match screens.
    ("Pes5Profile", "MatchSetupAdvanced", "PES5 does not step through pre-match screens (TitleSpec::steps_match_setup)"),
    // Pes5Profile answers 0x3003 itself in handle_directly, with the gate's
    // verdict, before Command::Authenticated reaches the World. Rendering the
    // LoggedIn that command produces would put a second 0x3004 on the wire,
    // where one is expected.
    ("Pes5Profile", "LoggedIn", "0x3004 is answered in handle_directly; a render would send it twice"),
    // The same holds for both PES6 and PES 2009, whose render used to send a
    // second 0x3004 after the direct one (tests/room_and_login_wire.rs).
    ("Pes6Profile", "LoggedIn", "0x3004 is answered in handle_directly; a render would send it twice"),
    ("Pes2009Profile", "LoggedIn", "0x3004 is answered in handle_directly; a render would send it twice"),
    // PES5 has no group surface: its client's message table
    // (corpus/pes5/reference/message-table.txt, READ) has no 0x50xx id, and
    // none appears in profile_pes5.rs or pes5.rs.
    ("Pes5Profile", "GroupSearchResults", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupInfo", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupCreated", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupApplied", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    (
        "Pes5Profile",
        "GroupApplicationCancelled",
        "PES5 has no group packets: pes5.exe routes no 0x50xx id",
    ),
    ("Pes5Profile", "GroupApplicantDecided", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "ApplicantList", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupInviteSent", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupInviteReceived", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupInviteAnswered", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupInviteResolved", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupInviteCancelled", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupMemberKicked", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupMemberList", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupMatchList", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupMessagePosted", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupBanList", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupBanLifted", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "LeadershipOfferCancelled", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupPostKeyHandled", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupPostIdHandled", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "LeadershipOffered", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    (
        "Pes5Profile",
        "LeadershipOfferReceived",
        "PES5 has no group packets: pes5.exe routes no 0x50xx id",
    ),
    ("Pes5Profile", "LeadershipAnswered", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "LeadershipResolved", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupLeft", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupDisbanded", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    (
        "Pes5Profile",
        "InvitePermissionChanged",
        "PES5 has no group packets: pes5.exe routes no 0x50xx id",
    ),
    ("Pes5Profile", "RecruitingChanged", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    ("Pes5Profile", "GroupCommentChanged", "PES5 has no group packets: pes5.exe routes no 0x50xx id"),
    // Produced only by commands the key-value era routes: PES 2013's friend
    // overview, match rejects and mail, and PES 2017/2021's follows, reject
    // list, player card and profile text. Neither dialect has a request that
    // leads to any of them.
    ("Pes5Profile", "SocialOverview", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes6Profile", "SocialOverview", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes5Profile", "FollowsUpdated", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes6Profile", "FollowsUpdated", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes5Profile", "FollowLocked", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes6Profile", "FollowLocked", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes5Profile", "FollowList", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes6Profile", "FollowList", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes5Profile", "MatchRejectsUpdated", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes6Profile", "MatchRejectsUpdated", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes5Profile", "MatchRejectList", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes6Profile", "MatchRejectList", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes5Profile", "PublicProfileSet", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes6Profile", "PublicProfileSet", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes5Profile", "PlayerCard", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes5Profile", "CoopProfile", "PES 2021 only (co-op profile)"),
    ("Pes6Profile", "CoopProfile", "PES 2021 only (co-op profile)"),
    ("Pes2009Profile", "CoopProfile", "PES 2021 only (co-op profile)"),
    ("Pes6Profile", "PlayerCard", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes5Profile", "MailReceived", "PES5 routes a bodyless 0x4704 whose meaning is not read; new mail shows on the next 0x4780"),
    ("Pes6Profile", "MailReceived", "PES6 routes a bodyless 0x4704 whose meaning is not read; new mail shows on the next 0x4780"),
    // Command::DescribeGroups, ListGroupRequests, OfferGroupPlace,
    // WithdrawGroupOffer, AnswerGroupOffer, AnswerGroupRequests and
    // SetGroupSettings come only from PES 2021's clan commands
    // (pes-era-keyvalue's pes2021_clan); neither fixed-binary parse table
    // produces them, so the World never sends these to a PES5 or PES6
    // connection.
    ("Pes5Profile", "GroupRecords", "PES 2021 clans only (commands named by the leader)"),
    ("Pes6Profile", "GroupRecords", "PES 2021 clans only (commands named by the leader)"),
    ("Pes5Profile", "GroupRequests", "PES 2021 clans only (commands named by the leader)"),
    ("Pes6Profile", "GroupRequests", "PES 2021 clans only (commands named by the leader)"),
    ("Pes5Profile", "GroupPlaceOffered", "PES 2021 clans only (commands named by the leader)"),
    ("Pes6Profile", "GroupPlaceOffered", "PES 2021 clans only (commands named by the leader)"),
    ("Pes5Profile", "GroupOfferWithdrawn", "PES 2021 clans only (commands named by the leader)"),
    ("Pes6Profile", "GroupOfferWithdrawn", "PES 2021 clans only (commands named by the leader)"),
    ("Pes5Profile", "GroupOfferAnswered", "PES 2021 clans only (commands named by the leader)"),
    ("Pes6Profile", "GroupOfferAnswered", "PES 2021 clans only (commands named by the leader)"),
    ("Pes5Profile", "GroupRequestsAnswered", "PES 2021 clans only (commands named by the leader)"),
    ("Pes6Profile", "GroupRequestsAnswered", "PES 2021 clans only (commands named by the leader)"),
    ("Pes5Profile", "GroupSettingsChanged", "PES 2021 clans only (commands named by the leader)"),
    ("Pes6Profile", "GroupSettingsChanged", "PES 2021 clans only (commands named by the leader)"),
    // Command::JoinGroup comes only from PES 2013's CMD_JOIN_COMMU.
    ("Pes5Profile", "GroupEntered", "PES 2013 communities only (CMD_JOIN_COMMU)"),
    ("Pes6Profile", "GroupEntered", "PES 2013 communities only (CMD_JOIN_COMMU)"),
    // Command::DescribeGroupOf comes only from PES 2013's CMD_GET_COMMU_CARD.
    ("Pes5Profile", "GroupCard", "PES 2013 communities only (CMD_GET_COMMU_CARD)"),
    ("Pes6Profile", "GroupCard", "PES 2013 communities only (CMD_GET_COMMU_CARD)"),
    // Command::StartTeamMatch and CancelTeamMatch come only from PES 2013's
    // widget matching commands.
    ("Pes5Profile", "TeamMatch", "PES 2013 team-rank matching only (CMD_START_WIDGET_MATCHING)"),
    ("Pes6Profile", "TeamMatch", "PES 2013 team-rank matching only (CMD_START_WIDGET_MATCHING)"),
    // The session-room commands come only from PES 2013's session module.
    ("Pes5Profile", "SessionRoom", "PES 2013 session rooms only (CMD_JOIN_SESSION)"),
    ("Pes6Profile", "SessionRoom", "PES 2013 session rooms only (CMD_JOIN_SESSION)"),
    // Every competition command comes from PES 2013's competition league.
    ("Pes5Profile", "Competition", "PES 2013 competition league only (CMD_JOIN_COMPLG)"),
    ("Pes5Profile", "MemberChallenge", "key-value era community matches only (PES 2011 and PES 2012)"),
    ("Pes6Profile", "MemberChallenge", "key-value era community matches only (PES 2011 and PES 2012)"),
    // Command::GetRanking comes only from the key-value era's record reads.
    ("Pes5Profile", "Ranking", "key-value era only (match records)"),
    ("Pes6Profile", "Ranking", "key-value era only (match records)"),
    // Command::GetDivision comes only from PES 2017's and PES 2021's Online
    // Divisions reads; the fixed-binary era's division is derived from points
    // inside its profile records.
    ("Pes5Profile", "Division", "PES 2017 and PES 2021 only (Online Divisions)"),
    ("Pes6Profile", "Division", "PES 2017 and PES 2021 only (Online Divisions)"),
    // Command::GetQuickMatchNumbers comes only from the key-value era's Quick
    // Match menu panel.
    ("Pes5Profile", "QuickMatchNumbers", "key-value era only (Quick Match menu panel)"),
    ("Pes6Profile", "QuickMatchNumbers", "key-value era only (Quick Match menu panel)"),

    // PES 2009 parses every request with PES6's table, so the World can put on
    // its wire no message it cannot put on PES6's: the same reasons hold.
    ("Pes2009Profile", "NoticeReceived", "key-value era only (CMD_SEND_NOTICE)"),
    ("Pes2009Profile", "MatchResult", "key-value era only (Command::ReportMatch)"),
    ("Pes2009Profile", "OpponentGaveUp", "key-value era only (Command::ReportMatch)"),
    // PES 2009's 0x6022 names the opponent's addresses, which the pairing
    // carries, so it is sent from QuickMatchPaired and the bare notice is not.
    ("Pes2009Profile", "QuickMatchFound", "0x6022 is sent from QuickMatchPaired, which names the opponent"),
    ("Pes5Profile", "QuickMatchFound", "the 0x4a04 \"opponent found\" is sent from QuickMatchPaired, which reaches both players"),
    // The invitation list is PES 2009's 0x4c00; PES5 and PES6 have no such id.
    ("Pes5Profile", "RoomInvitations", "PES 2009 only (0x4c00)"),
    ("Pes6Profile", "RoomInvitations", "PES 2009 only (0x4c00)"),
    ("Pes2009Profile", "GuestSet", "key-value era only (CMD_SET_GUEST)"),
    ("Pes2009Profile", "KickedFromRoom", "key-value era only (CMD_KICK_ROOMMEMBER)"),
    ("Pes2009Profile", "MatchCheckVerdict", "PES 2021 only (CMD_SET_GAMERELAY_CHECK_RES)"),
    ("Pes2009Profile", "ChallengeReceived", "PES5-only challenge flow; PES6 joins rooms directly"),
    ("Pes2009Profile", "ChallengeAccepted", "PES5-only challenge flow; PES6 joins rooms directly"),
    ("Pes2009Profile", "ChallengeRefused", "PES5-only challenge flow; PES6 joins rooms directly"),
    ("Pes2009Profile", "ChallengeSettled", "PES5-only challenge flow; PES6 joins rooms directly"),
    ("Pes2009Profile", "ChallengeWithdrawn", "PES5-only challenge flow; PES6 joins rooms directly"),
    ("Pes2009Profile", "ChallengerDropped", "PES5-only challenge flow; PES6 joins rooms directly"),
    ("Pes2009Profile", "RoomSetupAbandoned", "PES 2009 sends 0x437e (an acknowledgement of a server 0x437d) and routes none; its setup drop is not read"),
    ("Pes2009Profile", "MatchAbandonedByDrop", "PES5's 0x4375 notice; PES6 reports goals on 0x4375 and learns a drop from its own peer link"),
    ("Pes2009Profile", "ChallengeCancelled", "PES5-only challenge flow; PES6 joins rooms directly"),
    ("Pes2009Profile", "MatchTimeSet", "PES6 carries match length inside its opaque game-settings blob, not a decoded command"),
    ("Pes2009Profile", "SocialOverview", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes2009Profile", "FollowsUpdated", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes2009Profile", "FollowLocked", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes2009Profile", "FollowList", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes2009Profile", "MatchRejectsUpdated", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes2009Profile", "MatchRejectList", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes2009Profile", "PublicProfileSet", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes2009Profile", "PlayerCard", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes2009Profile", "MailReceived", "key-value era only (follows, match rejects, player cards, mail)"),
    ("Pes2009Profile", "GroupRecords", "PES 2021 clans only (commands named by the leader)"),
    ("Pes2009Profile", "GroupRequests", "PES 2021 clans only (commands named by the leader)"),
    ("Pes2009Profile", "GroupPlaceOffered", "PES 2021 clans only (commands named by the leader)"),
    ("Pes2009Profile", "GroupOfferWithdrawn", "PES 2021 clans only (commands named by the leader)"),
    ("Pes2009Profile", "GroupOfferAnswered", "PES 2021 clans only (commands named by the leader)"),
    ("Pes2009Profile", "GroupRequestsAnswered", "PES 2021 clans only (commands named by the leader)"),
    ("Pes2009Profile", "GroupSettingsChanged", "PES 2021 clans only (commands named by the leader)"),
    ("Pes2009Profile", "GroupEntered", "PES 2013 communities only (CMD_JOIN_COMMU)"),
    ("Pes2009Profile", "GroupCard", "PES 2013 communities only (CMD_GET_COMMU_CARD)"),
    ("Pes2009Profile", "TeamMatch", "PES 2013 team-rank matching only (CMD_START_WIDGET_MATCHING)"),
    ("Pes2009Profile", "SessionRoom", "PES 2013 session rooms only (CMD_JOIN_SESSION)"),
    ("Pes2009Profile", "Competition", "PES 2013 competition league only (CMD_JOIN_COMPLG)"),
    ("Pes2009Profile", "MemberChallenge", "key-value era community matches only (PES 2011 and PES 2012)"),
    ("Pes2009Profile", "Ranking", "key-value era only (match records)"),
    ("Pes2009Profile", "Division", "PES 2017 and PES 2021 only (Online Divisions)"),
    ("Pes2009Profile", "QuickMatchNumbers", "key-value era only (Quick Match menu panel)"),

    // Command::RelayToRoom comes only from PES 2009's demo chat ids
    // (0x4410, 0x4420); PES5 and PES6 parse neither.
    ("Pes5Profile", "RoomRelayed", "only PES 2009's demo chat 0x4410/0x4420 produces Command::RelayToRoom"),
    ("Pes6Profile", "RoomRelayed", "only PES 2009's demo chat 0x4410/0x4420 produces Command::RelayToRoom"),

    // Command::Coop comes only from PES 2021's co-op commands.
    ("Pes5Profile", "Coop", "PES 2021 only (co-op)"),
    ("Pes6Profile", "Coop", "PES 2021 only (co-op)"),
    ("Pes2009Profile", "Coop", "PES 2021 only (co-op)"),

    // Command::GetRoomScore comes only from PES 2021's CMD_GET_GAME_SCORE.
    ("Pes5Profile", "RoomScore", "PES 2021 only (CMD_GET_GAME_SCORE)"),
    ("Pes6Profile", "RoomScore", "PES 2021 only (CMD_GET_GAME_SCORE)"),
    ("Pes2009Profile", "RoomScore", "PES 2021 only (CMD_GET_GAME_SCORE)"),
];

/// Whether `profile` puts at least one packet on the wire for `message`.
///
/// A packet with a zero-length body still counts: `PEER_ADDR_BEGIN` and its kin
/// carry no bytes and are real answers. What this checks is whether anything at
/// all left `render`, which is the one thing a waiting client can never detect
/// the absence of on its own.
fn render_produces_packets(profile: &impl TitleProfile, message: &Message) -> bool {
    let mut out = PacketBuf::new();
    profile.render(message, &mut out);
    !out.is_empty()
}

#[test]
fn every_message_a_dialect_can_receive_reaches_the_wire() {
    let pes6 = Pes6Profile::new();
    let pes5 = Pes5Profile::new();
    let pes2009 = Pes2009Profile::new();
    let pes2008 = Pes2008Profile::new();

    let mut observed_silence: BTreeSet<(&str, &str)> = BTreeSet::new();
    let mut unexplained: Vec<String> = Vec::new();

    for message in samples() {
        let variant = variant_name(&message);
        let renders: [(&str, bool); 4] = [
            ("Pes6Profile", render_produces_packets(&pes6, &message)),
            ("Pes5Profile", render_produces_packets(&pes5, &message)),
            (
                "Pes2009Profile",
                render_produces_packets(&pes2009, &message),
            ),
            (
                "Pes2008Profile",
                render_produces_packets(&pes2008, &message),
            ),
        ];
        for (profile_name, produced) in renders {
            if produced {
                continue;
            }
            // PES 2008's profile wraps PES 2009's, so what is deliberately
            // silent there is here too; its own additions are listed apart.
            let profile_name = if profile_name == "Pes2008Profile" {
                if PES2008_SILENT.iter().any(|(v, _)| *v == variant) {
                    continue;
                }
                "Pes2009Profile"
            } else {
                profile_name
            };
            observed_silence.insert((profile_name, variant));
            let allowed = DELIBERATELY_SILENT
                .iter()
                .any(|(p, v, _)| *p == profile_name && *v == variant);
            if !allowed {
                unexplained.push(format!(
                    "{profile_name} renders nothing for Message::{variant}: a message the World \
                     can emit reaches no client, with nothing on either side reporting it"
                ));
            }
        }
    }

    // Anything silent that is neither deliberate nor already known is new, and
    // fails immediately. That is the guard this file exists for.
    let novel: Vec<&String> = unexplained
        .iter()
        .filter(|line| {
            !UNRENDERED
                .iter()
                .any(|(p, v)| line.starts_with(&format!("{p} renders nothing for Message::{v}:")))
        })
        .collect();
    assert!(
        novel.is_empty(),
        "found {} (profile, variant) pair(s) with unexplained silence:\n{}",
        novel.len(),
        novel
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );

    // And the known list may only shrink. An entry that starts rendering has to
    // be deleted, so the count is a ratchet rather than a place things
    // accumulate.
    let still_silent: Vec<&(&str, &str)> = UNRENDERED
        .iter()
        .filter(|(p, v)| observed_silence.contains(&(*p, *v)))
        .collect();
    assert_eq!(
        still_silent.len(),
        UNRENDERED.len(),
        "these are rendered now and should be struck from UNRENDERED: {:?}",
        UNRENDERED
            .iter()
            .filter(|pair| !still_silent.contains(pair))
            .collect::<Vec<_>>(),
    );

    // A `DELIBERATELY_SILENT` entry is a claim about the current code. If a
    // later change makes a profile render the message, the claim is stale and
    // the entry should be deleted, not left granting permission nothing needs
    // any more.
    for (profile_name, variant, reason) in DELIBERATELY_SILENT {
        assert!(
            observed_silence.contains(&(*profile_name, *variant)),
            "{profile_name} now renders Message::{variant}; remove its DELIBERATELY_SILENT entry \
             (recorded reason: {reason})"
        );
    }
}
