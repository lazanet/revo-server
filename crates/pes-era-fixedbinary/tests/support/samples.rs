//! One sample value per `Message` variant, shared by the silence guard and the
//! gap report. Nothing here asserts on content; every field is the cheapest
//! valid value of its type.

#![allow(dead_code)]

use pes_world::command::{
    FriendFailure, GroupInviteOutcome, GroupView, Message, Operation, QuickMatchReport, Reject,
    RequestDirection, SideAssignment,
};
use pes_world::groups::{Group, GroupRole};
use pes_world::ids::{GroupId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{
    ChatMessage, GroupDetail, GroupMember, GroupSummary, InboxMessage, LobbySummary, MatchPhase,
    MatchState, Name, PeerAddresses, PeerRecord, PeriodGoals, Profile, RoomDetail, RoomOccupant,
    Score, Side, SocialEntry, SocketAddrPair,
};

// --- Trivial sample values --------------------------------------------------
//
// None of these are asserted on for content. They exist only to be valid enough
// to hand to `render`, so every field is the cheapest value of its type.

fn pid(n: i32) -> ProfileId {
    ProfileId(n)
}

fn rid(n: i32) -> RoomId {
    RoomId(n)
}

fn gid(n: i32) -> GroupId {
    GroupId(n)
}

fn name(s: &str) -> Name {
    Name::new(s)
}

fn profile() -> Profile {
    Profile::new(pid(1), UserId(1), name("Sample"))
}

fn peer_record() -> PeerRecord {
    PeerRecord {
        profile: pid(1),
        addresses: PeerAddresses {
            primary: SocketAddrPair {
                addr: "127.0.0.1".into(),
                port: 1000,
            },
            secondary: SocketAddrPair {
                addr: "127.0.0.1".into(),
                port: 1001,
            },
            ntl: None,
        },
        participant_slot: Some(0),
    }
}

fn lobby_summary() -> LobbySummary {
    LobbySummary {
        id: LobbyId(1),
        name: "Lobby".into(),
        occupants: 1,
        capacity: 10,
        type_code: 0,
    }
}

fn chat_message() -> ChatMessage {
    ChatMessage {
        from: pid(1),
        from_name: name("Sample"),
        text: "hi".into(),
        echo: None,
    }
}

fn room_detail() -> RoomDetail {
    RoomDetail {
        id: rid(1),
        name: "Room".into(),
        locked: false,
        occupants: vec![RoomOccupant {
            profile: pid(1),
            is_owner: true,
            is_match_starter: true,
            side: Some(Side::Home),
            spectator: false,
            position: 0,
            participant_slot: Some(0),
        }],
        match_state: MatchState {
            phase: MatchPhase::Idle,
            home: None,
            away: None,
            home_team: None,
            away_team: None,
            home_goals: PeriodGoals([0; 5]),
            away_goals: PeriodGoals([0; 5]),
            clock: 0,
            state: 0,
            setup_step: 0,
            extras: vec![],
            goals_scored: Vec::new(),
            returning: Vec::new(),
            walked_out: Vec::new(),
        },
        match_minutes: 10,
        client_options: Vec::new(),
    }
}

fn social_entry() -> SocialEntry {
    SocialEntry {
        profile: pid(1),
        name: name("Sample"),
        blocked: false,
        online: true,
        location: None,
    }
}

fn player_card() -> pes_world::model::PlayerCard {
    pes_world::model::PlayerCard {
        profile: pid(1),
        name: name("Sample"),
        public: Default::default(),
        following: false,
        followers: 0,
        online: true,
        stats: Default::default(),
    }
}

fn mail() -> pes_world::model::Mail {
    pes_world::model::Mail {
        id: pes_world::ids::MailId(1),
        from: pid(1),
        from_name: name("Sample"),
        to: pid(2),
        to_name: name("Other"),
        subject: "s".into(),
        body: "b".into(),
        sent_at: 0,
        read: false,
    }
}

fn inbox_message() -> InboxMessage {
    InboxMessage {
        from: pid(1),
        from_name: name("Sample"),
        subject: "Subject".into(),
        body: "Body".into(),
        sent_at: 0,
        read: false,
    }
}

fn group_summary() -> GroupSummary {
    GroupSummary {
        id: gid(1),
        name: "Group".into(),
    }
}

fn group_member() -> GroupMember {
    GroupMember {
        profile: pid(1),
        name: name("Sample"),
        role: GroupRole::Member,
        division: 0,
        rating: 0,
        lobby: None,
        lobby_name: String::new(),
    }
}

fn group_detail() -> GroupDetail {
    GroupDetail {
        group: Group {
            id: gid(1),
            name: "Group".into(),
            leader: UserId(1),
            slots: 16,
            comment: String::new(),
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
        },
        leader: None,
        members: 1,
    }
}

/// One value per `Message` variant, in the order the enum declares them.
///
/// Nothing here asserts on content; every field is a trivial but valid value.
/// This exists to be rendered, not inspected.
pub fn samples() -> Vec<Message> {
    vec![
        // A refused profile selection: every fixed-binary dialect answers it
        // (see `reply_packet_for` in lib.rs and in profile_pes5.rs), so this
        // sample does not itself trip the silence check, and the gap report
        // sees the id it goes out on, once `0x3041`, which neither client
        // routes. The Rejected variant's own coverage is what is sampled here.
        Message::Rejected {
            operation: Operation::SelectProfile,
            reason: Reject::NotAuthenticated,
        },
        Message::LoggedIn {
            display_name: name("Sample"),
            profiles: vec![profile()],
        },
        Message::ProfileList(vec![profile()]),
        Message::ProfileCreated {
            profile: profile(),
            slot: 0,
        },
        Message::ProfileDeleted {
            profile: pid(1),
            slot: 0,
        },
        Message::SidesAssigned {
            slots: vec![SideAssignment {
                profile: pid(1),
                side: Side::Home,
                leader: false,
            }],
            request: vec![0; 32],
        },
        Message::GameSettings(vec![1, 2, 3]),
        Message::ParticipationChanged {
            occupants: room_detail().occupants,
        },
        Message::SidesAcknowledged,
        Message::MatchStartAcknowledged,
        Message::MatchStateAcknowledged,
        Message::MenuFriendList(vec![]),
        Message::LagOutAcknowledged,
        Message::QuickMatchReported(QuickMatchReport::Goal { side: Side::Home }),
        Message::QuickMatchEnded {
            participants: vec![pid(1), pid(2)],
            lines: vec![],
        },
        Message::QuickMatchSettings(vec![0; 72]),
        Message::QuickMatchSettingsTaken,
        Message::QuickMatchRelayed {
            kind: pes_world::command::QuickMatchRelay::Sides,
            body: vec![0; 16],
        },
        Message::QuickMatchRelayTaken {
            kind: pes_world::command::QuickMatchRelay::Options,
        },
        Message::QuickMatchReadyChanged {
            profile: pid(1),
            code: 1,
        },
        Message::QuickMatchOpponentLeft,
        Message::RoomSetupAbandoned,
        Message::RoomRelayed {
            channel: 0x4420,
            body: vec![0, 0, 0, 1],
        },
        Message::Accepted {
            operation: Operation::SetComment,
        },
        Message::GameSettingsAcknowledged,
        Message::SpectatingAcknowledged,
        Message::MatchSetupAdvanced { step: 1 },
        Message::LobbyUserList {
            users: vec![profile()],
            seated: vec![(pid(1), rid(1))],
        },
        Message::ProfileDetail(profile()),
        Message::PeerLocation {
            peer: Some(peer_record()),
        },
        Message::RoomOwnerChanged {
            room: rid(1),
            owner: pid(1),
            password: None,
        },
        Message::RoomSettings(vec![1, 2, 3]),
        Message::SpectatorInfo(vec![1, 2, 3]),
        Message::ProfileSelected {
            profile: pid(1),
            name: name("Sample"),
            detail: None,
        },
        Message::LobbyProfileSelected(Box::new(profile())),
        Message::LobbyList(vec![lobby_summary()]),
        Message::LobbyJoined {
            lobby: LobbyId(1),
            scrollback: vec![chat_message()],
        },
        Message::LobbyLeft { lobby: LobbyId(1) },
        Message::LobbyOccupantArrived { profile: profile() },
        Message::LobbyOccupantLeft { profile: pid(1) },
        Message::LobbyOccupantMoved {
            profile: profile(),
            room: rid(1),
            seated: true,
        },
        Message::RoomList(vec![room_detail()]),
        Message::RoomInvitations(vec![pes_world::command::RoomInvitation {
            from: ProfileId(1),
            name: "Owner".into(),
            lobby: LobbyId(1),
            room: RoomId(1),
            at: 0,
        }]),
        Message::RoomInvitationReceived(pes_world::command::RoomInvitation {
            from: ProfileId(1),
            name: "Owner".into(),
            lobby: LobbyId(1),
            room: RoomId(1),
            at: 0,
        }),
        Message::RoomJoined {
            room: rid(1),
            match_time: None,
        },
        Message::RoomLeft { room: rid(1) },
        Message::RoomOccupantArrived { profile: pid(1) },
        Message::RoomOccupantLeft {
            profile: pid(1),
            name: name("Sample"),
            room_name: "Room".into(),
        },
        Message::PeerAddresses {
            room: rid(1),
            peers: vec![peer_record()],
            relay: None,
            arrived: None,
        },
        Message::ChatPosted(chat_message()),
        Message::GuestSet {
            profile: pid(1),
            guest: Some(name("Guest")),
        },
        Message::KickedFromRoom {
            room: rid(1),
            profile: pid(2),
            by: pid(1),
        },
        Message::NoticeReceived {
            from: ProfileId(1),
            data: "1".into(),
            channel: Default::default(),
        },
        Message::MatchResult {
            room: rid(1),
            winner: None,
            reason: pes_world::command::MatchEndReason::Normal,
            score: Default::default(),
            home: None,
            away: None,
            lines: Vec::new(),
            session: None,
        },
        Message::OpponentGaveUp,
        Message::QuickMatchPaired {
            room: rid(1),
            members: vec![pes_world::command::QuickMatchMember {
                profile: pes_world::model::Profile::new(
                    pid(2),
                    UserId(2),
                    pes_world::model::Name::new("Other"),
                ),
                addresses: Default::default(),
                guests: false,
            }],
        },
        Message::MatchCheckVerdict { ok: true },
        Message::TurnAddressReceived {
            address: "AAAA".into(),
            size: 3,
        },
        Message::ReadyChanged {
            profile: pid(1),
            ready: true,
            code: 1,
        },
        Message::MatchStarting {
            participants: vec![pid(1), pid(2)],
        },
        Message::TeamSelected {
            profile: pid(1),
            team: 3,
        },
        Message::RoomUpdated(room_detail()),
        Message::MatchFinished {
            room: rid(1),
            score: Score { home: 1, away: 0 },
        },
        Message::QuickMatchSearching,
        Message::QuickMatchCancelled,
        Message::QuickMatchFound { room: rid(1) },
        Message::QuickMatchRoom {
            room: Some(rid(1)),
            opponent: None,
        },
        Message::QuickMatchLegacyEmpty,
        Message::LegacyQuickMatch(Box::new(Message::QuickMatchSearching)),
        Message::PlayerSearchResults(vec![pes_world::model::SearchHit {
            profile: profile(),
            location: None,
        }]),
        Message::FriendRequestSent,
        Message::FriendRequestReceived { from: pid(1) },
        Message::FriendRequestAnswered,
        Message::FriendRequestAccepted,
        Message::FriendRequestFailed {
            reason: FriendFailure::Declined,
        },
        Message::FriendRequestCancelled,
        Message::FriendRemoved { profile: pid(2) },
        Message::FriendListEntryAdded(social_entry()),
        Message::FriendListEntryRemoved { profile: pid(2) },
        Message::PlayerBlocked,
        Message::PlayerUnblocked,
        Message::FriendList(vec![social_entry()]),
        Message::InboxList(vec![inbox_message()]),
        Message::SocialOverview {
            friends: vec![social_entry()],
            sent: vec![],
            received: vec![],
        },
        Message::FollowsUpdated,
        Message::FollowLocked,
        Message::FollowList(vec![pes_world::model::FollowEntry {
            profile: pid(1),
            name: name("Sample"),
            locked: false,
            online: true,
        }]),
        Message::MatchRejectsUpdated {
            list: pes_world::model::RejectList::Match,
            entries: vec![social_entry()],
        },
        Message::MatchRejectList {
            list: pes_world::model::RejectList::Match,
            entries: vec![social_entry()],
        },
        Message::PublicProfileSet,
        Message::PlayerCard(Box::new(player_card())),
        Message::CoopProfile(Box::new(player_card())),
        Message::MailSent {
            mail: pes_world::ids::MailId(1),
        },
        Message::MailReceived(Box::new(mail())),
        Message::MailList {
            folder: pes_world::model::MailFolder::Inbox,
            mails: vec![mail()],
        },
        Message::MailDetail {
            folder: pes_world::model::MailFolder::Inbox,
            mail: Box::new(mail()),
        },
        Message::MailDeleted {
            folder: pes_world::model::MailFolder::Inbox,
        },
        Message::ChallengeReceived {
            challenger: Box::new(profile()),
            ping: 20,
        },
        Message::ChallengeAccepted { room: rid(1) },
        Message::ChallengeRefused,
        Message::ChallengeSettled {
            challenger: name("Sample"),
            room: rid(1),
            room_name: "Room".into(),
        },
        Message::ChallengeWithdrawn,
        Message::ChallengeCancelled,
        Message::ChallengerDropped,
        Message::MatchAbandonedByDrop,
        Message::MatchTimeSet { minutes: 10 },
        Message::ParticipationAcknowledged {
            requested: true,
            effective: true,
            slot: Some(0),
        },
        Message::ReadyAcknowledged,
        Message::FavouritePlayerSet,
        Message::Settings {
            profile: pid(1),
            blobs: vec![vec![1, 2, 3]],
        },
        Message::GoalRecorded,
        Message::MatchExited {
            participants: vec![pid(1)],
            lines: vec![],
        },
        Message::GroupSearchResults(vec![group_summary()]),
        Message::GroupInfo(Box::new(group_detail())),
        Message::GroupCreated { group: gid(1) },
        Message::GroupApplied,
        Message::GroupApplicationCancelled,
        Message::GroupApplicantDecided,
        Message::ApplicantList(vec![group_member()]),
        Message::GroupInviteSent,
        Message::GroupInviteReceived { from: pid(1) },
        Message::GroupInviteAnswered,
        Message::GroupInviteResolved {
            outcome: GroupInviteOutcome::Accepted,
        },
        Message::GroupInviteCancelled,
        Message::GroupMemberKicked,
        Message::GroupMemberList(vec![group_member()]),
        Message::GroupMatchList(vec![Score { home: 1, away: 0 }]),
        Message::GroupMessagePosted,
        Message::GroupBanList(vec![group_member()]),
        Message::GroupBanLifted,
        Message::LeadershipOfferCancelled,
        Message::GroupPostKeyHandled,
        Message::GroupPostIdHandled,
        Message::LeadershipOffered,
        Message::LeadershipOfferReceived { from: pid(1) },
        Message::LeadershipAnswered,
        Message::LeadershipResolved { accepted: true },
        Message::GroupLeft,
        Message::GroupDisbanded,
        Message::InvitePermissionChanged,
        Message::RecruitingChanged,
        Message::GroupCommentChanged,
        Message::GroupRecords {
            view: GroupView::Info,
            groups: Vec::new(),
            total: 0,
            offset: 0,
        },
        Message::GroupRequests {
            direction: RequestDirection::Incoming,
            requests: Vec::new(),
        },
        Message::GroupPlaceOffered,
        Message::GroupOfferWithdrawn,
        Message::GroupOfferAnswered,
        Message::GroupRequestsAnswered { accepted: true },
        Message::GroupSettingsChanged,
        Message::GroupEntered { group: gid(1) },
        Message::GroupCard {
            profile: Some(pid(1)),
            name: name("Sample"),
            group: None,
        },
        Message::TeamMatch(pes_world::command::TeamMatchUpdate::Cancelled),
        Message::SessionRoom(pes_world::session_room::SessionRoomUpdate::Started),
        Message::Competition(pes_world::competition::CompetitionUpdate::Left),
        Message::MemberChallenge(pes_world::member_challenge::Notice::Listing {
            kind: pes_world::member_challenge::Kind::Match,
            views: Vec::new(),
        }),
        Message::PlayerRecord(Box::new(pes_world::records::PlayerRecord {
            view: pes_world::records::RecordView::Profile,
            profile: pid(1),
            name: "Sample".into(),
            stats: Default::default(),
            rank: 0,
            matches: Vec::new(),
            names: Vec::new(),
        })),
        Message::Ranking(Box::new(pes_world::records::Ranking {
            total: 0,
            from: 0,
            entries: Vec::new(),
        })),
        Message::Division(Box::new(pes_world::standings::DivisionReport {
            view: pes_world::standings::DivisionView::Info,
            profile: pid(1),
            name: "Sample".into(),
            standing: Default::default(),
            rules: Default::default(),
            stats: Default::default(),
            season: Vec::new(),
            rank: 1,
        })),
        Message::QuickMatchNumbers(pes_world::command::QuickMatchNumbers::default()),
        Message::Coop(pes_world::coop::CoopMessage::SearchEnded),
        Message::RoomScore(None),
    ]
}
