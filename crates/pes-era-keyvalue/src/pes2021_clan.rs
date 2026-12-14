//! PES 2021's clans, on the World's groups.
//!
//! A clan is a group ([`pes_world::groups`]): the same membership, roles and
//! refusals every title shares. What this title adds is the way it names one -
//! by its owner's player id, never by a group id -- and requests that wait:
//! an application or an invitation is listed for the other side to answer
//! whenever they next look, and every list is asked for, because the client
//! has no clan watch at all. Every request here is a World command, every
//! change is a World event that reaches storage, and every read is answered
//! from the World's state.
//!
//! # Reply shapes
//!
//! Which field sits in which record or list, and the type each is stored as,
//! is OBSERVED from the reply decoders in the retail binary
//! (`clan-decoders.txt`), as are the
//! enumerations `type` (`JOIN`, `INVITE`), `status` (`PENDING`, `REQUEST`,
//! `ACCEPT`, `REJECT`), `current_online_mode` and the `ERR_*` names. Nothing
//! here has been checked against recorded traffic or a running client.
//!
//! INFERRED, from the commands' field names and not traced into the client's
//! screens:
//! - the request list holds what waits on the asker (applications to the clan
//!   it owns, invitations to it) and the pending list what the asker waits on;
//! - `appliciant_user_id` names the player a follow-up command names:
//!   `ACCEPT_CLAN_ENTRY`'s `target_pid` is the applicant, `ACCEPT_CLAN_INVITE`'s
//!   and `CANCEL_CLAN_ENTRY`'s the owner, `CANCEL_CLAN_INVITE`'s the invitee;
//! - `CMD_CONFIRM_CLAN_REQUEST` accepts the listed requests and
//!   `CMD_REJECT_CLAN_REQUEST` declines them;
//! - the request fields that name a record (`owner_id`, `target_id`,
//!   `search_options`, `clan_basic_settings`, `request_list`) arrive as nested
//!   records; each is also read flat, and a player id also as a bare number,
//!   because the request encoders' nesting was not read.
//!
//! CHOSEN, because nothing establishes Konami's value: one clan per player (the
//! World's group rule; a second is refused with the client's own
//! `ERR_SELF_JOIN_CLAN_FULL`), a page of [`LIST_PAGE`] clans, statistics of
//! the sum of the members' records (no match is recorded for a clan as such), the best member's division and rating, and `NONE` before any match, `coop_level` 1,
//! `last_login` now for a connected member and 0 otherwise, and the `ERR_*` name each refusal maps to.
//!
//! Not here: `CMD_GET_CLAN_RANKING` and `CMD_GET_CLAN_RANKING_BYID` are HTTP,
//! answered by `pes_service_gate::rankings` from the members' match records.

use pes_proto::{KvMessage, Title};
use pes_runtime::parked::{Correlation, Parked, UNCORRELATED};
use pes_world::command::{
    GroupRequestRef, GroupSelect, GroupView, Message, Operation, Reject, RequestDirection,
};
use pes_world::groups::GroupRequestKind;
use pes_world::ids::ProfileId;
use pes_world::model::{GroupMember, GroupRecord, GroupRequestRow};
use pes_world::{Command, ConnId};

use crate::context::Context;
use crate::envelope;
use crate::service::{ContextHandler, Fidelity};

/// Every clan command this handler routes, in the schema's order.
pub const COMMANDS: &[&str] = &[
    "CMD_ACCEPT_CLAN_ENTRY",
    "CMD_ACCEPT_CLAN_INVITE",
    "CMD_CANCEL_CLAN_ENTRY",
    "CMD_CANCEL_CLAN_INVITE",
    "CMD_CONFIRM_CLAN_REQUEST",
    "CMD_CREATE_CLAN",
    "CMD_ENTRY_CLAN",
    "CMD_EXPEL_CLAN_MEMBER",
    "CMD_GET_CLAN_INFO",
    "CMD_GET_CLAN_LIST",
    "CMD_GET_CLAN_MEMBER_MODE",
    "CMD_GET_CLAN_PENDING_LIST",
    "CMD_GET_CLAN_REQUEST_LIST",
    "CMD_GET_CLAN_SETTINGS",
    "CMD_GET_CLAN_SIMPLE_INFO_LIST",
    "CMD_INVITE_CLAN",
    "CMD_LEAVE_CLAN",
    "CMD_REJECT_CLAN_REQUEST",
    "CMD_SET_CLAN_SETTINGS",
];

/// Clans a search returns at once. CHOSEN; the client sends `start_index`
/// and reads `all_list_num`, so it pages whatever the size.
pub const LIST_PAGE: usize = 20;

/// The client's yes/no values, compared `== "YES"` (observed, getter
/// `0x141b9fbd0`).
const YES: &str = "YES";
const NO: &str = "NO";

/// What a connected member is shown doing. CHOSEN from the client's own
/// table (`COOP` is index 8; any string not in it reads as no mode): the clan
/// screens live under the co-op menus (`Online/CoopMatch/...`), so a member
/// the server sees connected is taken to be there.
const ONLINE_MODE: &str = "COOP";

/// Who a request names when it names nobody readable. No player has id 0, so
/// the World refuses it as it would any unknown player, and the client hears
/// a refusal rather than a success nothing stands behind.
const NOBODY: ProfileId = ProfileId(0);

/// The division a clan with no rated match has: the first entry of the
/// client's division table. CHOSEN.
const NO_DIVISION: &str = "NONE";

/// `text_names` is set for PES 2018, which reads `pname` as text. See
/// [`crate::pairing::plain_names`].
#[derive(Debug, Clone, Default)]
pub struct Pes2021Clans {
    pub text_names: bool,
}

impl Pes2021Clans {
    pub fn for_title(title: Title) -> Self {
        Self {
            text_names: title == Title::Pes2018,
        }
    }
}

impl ContextHandler for Pes2021Clans {
    fn context(&self) -> Context {
        Context::Menu
    }

    /// No context of its own: it shares the menu listener the chain names.
    fn serves(&self, _context: Context) -> bool {
        false
    }

    fn commands(&self) -> &'static [&'static str] {
        COMMANDS
    }

    /// Every field the decoders read is sent. What some of them hold is
    /// chosen (see the module doc), not unknown.
    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        COMMANDS.contains(&command).then_some(Fidelity::Full)
    }

    fn routes_to_world(&self) -> bool {
        true
    }

    /// Nothing is answered here: every clan command goes to the World.
    fn answer(&self, _request: &KvMessage) -> Option<KvMessage> {
        None
    }

    fn world_command(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        let command = request.command()?;
        if !COMMANDS.contains(&command) {
            return None;
        }
        Some(match command {
            "CMD_CREATE_CLAN" => Command::CreateGroup {
                conn,
                name: request.text("clan_name").unwrap_or_default().to_string(),
            },
            // Asked by owner; without one, the asker's own clan.
            "CMD_GET_CLAN_INFO" => Command::DescribeGroups {
                conn,
                // PES 2018 sends the owner as `owner_pid`, a bare pid (INFERRED from
                // its encoder: `CMD_GET_CLAN_INFO` sends `owner_pid`).
                select: match player(request, "owner_id").or_else(|| player(request, "owner_pid")) {
                    Some(owner) => GroupSelect::LedBy(vec![owner]),
                    None => GroupSelect::Own,
                },
                view: GroupView::Info,
            },
            "CMD_GET_CLAN_SETTINGS" => Command::DescribeGroups {
                conn,
                select: GroupSelect::Own,
                view: GroupView::Settings,
            },
            "CMD_GET_CLAN_MEMBER_MODE" => Command::DescribeGroups {
                conn,
                select: GroupSelect::Own,
                view: GroupView::Roster,
            },
            "CMD_GET_CLAN_LIST" => {
                let options = request.record("search_options").unwrap_or(request);
                let flag = |key: &str| options.text(key).or_else(|| request.text(key)) == Some(YES);
                Command::DescribeGroups {
                    conn,
                    select: GroupSelect::Search {
                        name: options
                            .text("clan_name")
                            .or_else(|| request.text("clan_name"))
                            .unwrap_or_default()
                            .to_string(),
                        recruiting_only: flag("enable_request"),
                        joined_only: flag("is_joined_clan"),
                        offset: request.num("start_index").unwrap_or(0).max(0) as usize,
                        limit: LIST_PAGE,
                    },
                    view: GroupView::Listing,
                }
            }
            "CMD_GET_CLAN_SIMPLE_INFO_LIST" => Command::DescribeGroups {
                conn,
                select: GroupSelect::LedBy(players(request, "owner_pid_list")),
                view: GroupView::Summaries,
            },
            // "Requests Made" sends CMD_GET_CLAN_REQUEST_LIST and "Requests
            // Received" sends CMD_GET_CLAN_PENDING_LIST (observed, a retail
            // client's two menu entries): the request list is what the
            // player sent, the pending list what waits on the player.
            "CMD_GET_CLAN_REQUEST_LIST" => Command::ListGroupRequests {
                conn,
                direction: RequestDirection::Outgoing,
            },
            "CMD_GET_CLAN_PENDING_LIST" => Command::ListGroupRequests {
                conn,
                direction: RequestDirection::Incoming,
            },
            "CMD_ENTRY_CLAN" => Command::ApplyToGroupLedBy {
                conn,
                leader: player(request, "target_pid").unwrap_or(NOBODY),
                at: now(),
            },
            // A player waits on one clan at a time, so the owner named is the
            // one already known.
            "CMD_CANCEL_CLAN_ENTRY" => Command::CancelGroupApplication { conn },
            "CMD_ACCEPT_CLAN_ENTRY" => Command::DecideOnApplicant {
                conn,
                profile: player(request, "target_pid").unwrap_or(NOBODY),
                accept: true,
            },
            "CMD_INVITE_CLAN" => Command::OfferGroupPlace {
                conn,
                // `target_pid` is PES 2018's spelling (`CMD_INVITE_CLAN`).
                profile: player(request, "target_id")
                    .or_else(|| player(request, "target_pid"))
                    .unwrap_or(NOBODY),
                at: now(),
            },
            "CMD_CANCEL_CLAN_INVITE" => Command::WithdrawGroupOffer {
                conn,
                profile: player(request, "target_pid").unwrap_or(NOBODY),
            },
            "CMD_ACCEPT_CLAN_INVITE" => Command::AnswerGroupOffer {
                conn,
                leader: player(request, "target_pid").unwrap_or(NOBODY),
                accept: true,
            },
            command @ ("CMD_CONFIRM_CLAN_REQUEST" | "CMD_REJECT_CLAN_REQUEST") => {
                Command::AnswerGroupRequests {
                    conn,
                    requests: request_refs(request),
                    accept: command == "CMD_CONFIRM_CLAN_REQUEST",
                }
            }
            "CMD_EXPEL_CLAN_MEMBER" => Command::KickFromGroup {
                conn,
                profile: player(request, "target_pid").unwrap_or(NOBODY),
                reason: String::new(),
            },
            "CMD_LEAVE_CLAN" => Command::LeaveGroupLedBy {
                conn,
                leader: player(request, "owner_pid").unwrap_or(NOBODY),
            },
            "CMD_SET_CLAN_SETTINGS" => {
                let settings = request.record("clan_basic_settings").unwrap_or(request);
                let field = |key: &str| settings.text(key).or_else(|| request.text(key));
                Command::SetGroupSettings {
                    conn,
                    name: field("clan_name")
                        .filter(|n| !n.is_empty())
                        .map(str::to_string),
                    recruiting: field("enable_request").map(|v| u8::from(v == YES)),
                    comment: field("clan_comment").map(str::to_string),
                }
            }
            _ => return None,
        })
    }

    fn render_world(&self, message: &Message) -> Vec<KvMessage> {
        let mut out: Vec<KvMessage> = render(message).into_iter().collect();
        if self.text_names {
            out.iter_mut().for_each(crate::pairing::plain_names);
        }
        out
    }

    fn correlation(&self, parked: &Parked, message: &Message) -> Correlation {
        answers(message)
            .and_then(|c| parked.get(c))
            .unwrap_or(UNCORRELATED)
    }
}

/// Seconds since the Unix epoch, which is what the lists' `date` carries.
/// The World has no clock, so the time a request was made comes from here.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// A player id as the client writes it: the low 32 bits of the Steam id, so
/// unsigned, into the World's signed id.
fn profile(pid: i64) -> ProfileId {
    ProfileId(pid as u32 as i32)
}

/// The same id back out, unsigned. A negative msgpack integer reads as 0 in
/// this client's decoders (`docs/pes2021-matching-sequence.md`).
fn pid(profile: ProfileId) -> i64 {
    i64::from(profile.0 as u32)
}

/// The player a request field names: a bare number, or a user record (its
/// `pid`, or its own `user_id` record's).
fn player(request: &KvMessage, key: &str) -> Option<ProfileId> {
    if let Some(n) = request.num(key) {
        return Some(profile(n));
    }
    let record = request.record(key)?;
    record
        .num("pid")
        .or_else(|| record.record("user_id").and_then(|u| u.num("pid")))
        .map(profile)
}

/// Every player a list field names, as numbers or as user records.
fn players(request: &KvMessage, key: &str) -> Vec<ProfileId> {
    if let Some(values) = request.array(key) {
        return values
            .iter()
            .filter_map(|v| v.as_i64())
            .map(profile)
            .collect();
    }
    if let Some(records) = request.list(key) {
        return records
            .iter()
            .filter_map(|r| r.num("pid").or_else(|| r.record("user_id")?.num("pid")))
            .map(profile)
            .collect();
    }
    request.num(key).map(profile).into_iter().collect()
}

/// The requests a confirm or reject names: `request_list` entries, each a
/// `type` and the `appliciant_user_id` the lists sent.
fn request_refs(request: &KvMessage) -> Vec<GroupRequestRef> {
    let one;
    let entries: &[KvMessage] = match request.list("request_list") {
        Some(entries) => entries,
        None => {
            one = [request.record("request_list").unwrap_or(request).clone()];
            &one
        }
    };
    entries
        .iter()
        .filter_map(|entry| {
            let kind = match entry.text("type")? {
                "JOIN" => GroupRequestKind::Application,
                "INVITE" => GroupRequestKind::Invitation,
                _ => return None,
            };
            Some(GroupRequestRef {
                kind,
                profile: player(entry, "appliciant_user_id")?,
            })
        })
        .collect()
}

/// The command a message answers, which is also what its `rqid` is looked up
/// by.
fn answers(message: &Message) -> Option<&'static str> {
    Some(match message {
        Message::GroupCreated { .. } => "CMD_CREATE_CLAN",
        Message::GroupApplied => "CMD_ENTRY_CLAN",
        Message::GroupApplicationCancelled => "CMD_CANCEL_CLAN_ENTRY",
        Message::GroupApplicantDecided => "CMD_ACCEPT_CLAN_ENTRY",
        Message::GroupPlaceOffered => "CMD_INVITE_CLAN",
        Message::GroupOfferWithdrawn => "CMD_CANCEL_CLAN_INVITE",
        Message::GroupOfferAnswered => "CMD_ACCEPT_CLAN_INVITE",
        Message::GroupRequestsAnswered { accepted: true } => "CMD_CONFIRM_CLAN_REQUEST",
        Message::GroupRequestsAnswered { accepted: false } => "CMD_REJECT_CLAN_REQUEST",
        Message::GroupMemberKicked => "CMD_EXPEL_CLAN_MEMBER",
        Message::GroupLeft | Message::GroupDisbanded => "CMD_LEAVE_CLAN",
        Message::GroupSettingsChanged => "CMD_SET_CLAN_SETTINGS",
        Message::GroupRecords { view, .. } => match view {
            GroupView::Info => "CMD_GET_CLAN_INFO",
            GroupView::Listing => "CMD_GET_CLAN_LIST",
            GroupView::Summaries => "CMD_GET_CLAN_SIMPLE_INFO_LIST",
            GroupView::Settings => "CMD_GET_CLAN_SETTINGS",
            GroupView::Roster => "CMD_GET_CLAN_MEMBER_MODE",
        },
        Message::GroupRequests {
            direction: RequestDirection::Incoming,
            ..
        } => "CMD_GET_CLAN_PENDING_LIST",
        Message::GroupRequests {
            direction: RequestDirection::Outgoing,
            ..
        } => "CMD_GET_CLAN_REQUEST_LIST",
        Message::Rejected { operation, .. } => refused_command(*operation)?,
        // Everything else the World tells a clan member - a member list
        // pushed after somebody joined, an invitation arriving - has no
        // watch in this client to arrive on (there is no `CMD_WATCH_*` for
        // clans). The next list the client asks for carries the change.
        _ => return None,
    })
}

/// Which command a refused operation answers.
fn refused_command(operation: Operation) -> Option<&'static str> {
    Some(match operation {
        Operation::CreateGroup => "CMD_CREATE_CLAN",
        Operation::ApplyToGroup => "CMD_ENTRY_CLAN",
        Operation::CancelGroupApplication => "CMD_CANCEL_CLAN_ENTRY",
        Operation::DecideOnApplicant => "CMD_ACCEPT_CLAN_ENTRY",
        Operation::OfferGroupPlace => "CMD_INVITE_CLAN",
        Operation::WithdrawGroupOffer => "CMD_CANCEL_CLAN_INVITE",
        Operation::AnswerGroupOffer => "CMD_ACCEPT_CLAN_INVITE",
        Operation::AcceptGroupRequests => "CMD_CONFIRM_CLAN_REQUEST",
        Operation::DeclineGroupRequests => "CMD_REJECT_CLAN_REQUEST",
        Operation::KickFromGroup => "CMD_EXPEL_CLAN_MEMBER",
        Operation::LeaveGroup | Operation::DisbandGroup => "CMD_LEAVE_CLAN",
        Operation::SetGroupSettings => "CMD_SET_CLAN_SETTINGS",
        _ => return None,
    })
}

/// The client's name for why an operation was refused.
///
/// The names are OBSERVED in the client's result table (`0x143802350`); which
/// one each refusal maps to is CHOSEN. A group being full, or a player already
/// being in one, reads from the side of whoever is told: the leader hears about
/// their own clan and the other player, an applicant about the other clan and
/// themselves.
fn result_for(operation: Operation, reason: Reject) -> &'static str {
    let leader_asks = matches!(
        operation,
        Operation::OfferGroupPlace | Operation::DecideOnApplicant
    );
    match reason {
        Reject::NotAuthenticated | Reject::NoProfileSelected => "ERR_NOPLAYER",
        Reject::NoSuchGroup | Reject::NoSuchRequest => "ERR_NOT_EXISTS",
        Reject::AlreadyInGroup if leader_asks => "ERR_OPPONENT_JOIN_CLAN_FULL",
        Reject::AlreadyInGroup => "ERR_SELF_JOIN_CLAN_FULL",
        Reject::GroupFull if leader_asks => "ERR_SELF_CLAN_MEMBER_FULL",
        Reject::GroupFull => "ERR_OPPONENT_CLAN_MEMBER_FULL",
        Reject::NotInGroup => "ERR_NOTCLANMEMBER",
        Reject::NotLeader | Reject::NotPermitted | Reject::LeaderMustHandOver => {
            "ERR_NOTPERMISSION"
        }
        Reject::GroupNameTaken => "ERR_ALREADYEXISTS",
        Reject::NameTooLong => "ERR_PARAMCHECK_FAILED",
        Reject::RequestPending => "ERR_ALREADY_REQUESTED",
        Reject::BannedFromGroup => "ERR_FORBIDDEN",
        Reject::CannotTargetSelf => "ERR_SELECTOWN",
        Reject::PlayerNotHere => "ERR_PLAYER_NOTFOUND",
        _ => "ERR_REFUSED",
    }
}

fn reply(command: &str, result: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command);
    m.set_text(envelope::RESULT, result);
    m
}

fn render(message: &Message) -> Option<KvMessage> {
    let command = answers(message)?;
    let ok = envelope::ResultCode::NoErr.as_str();
    Some(match message {
        Message::Rejected { operation, reason } => reply(command, result_for(*operation, *reason)),
        Message::GroupRecords {
            view,
            groups,
            total,
            offset,
        } => records_reply(command, *view, groups, *total, *offset),
        Message::GroupRequests {
            direction,
            requests,
        } => {
            let mut m = reply(command, ok);
            let (list, count) = match direction {
                RequestDirection::Incoming => ("pending_info_list", "pending_info_list_num"),
                RequestDirection::Outgoing => ("request_info_list", "request_info_list_num"),
            };
            m.set_list(
                list,
                requests
                    .iter()
                    .map(|r| request_info(r, *direction))
                    .collect(),
            );
            m.set_num(count, requests.len() as i64);
            m
        }
        _ => reply(command, ok),
    })
}

fn records_reply(
    command: &str,
    view: GroupView,
    groups: &[GroupRecord],
    total: usize,
    offset: usize,
) -> KvMessage {
    let ok = envelope::ResultCode::NoErr.as_str();
    match view {
        // Asked of one owner. None found is `NOERR` with no `clan_info` at
        // all: entering a co-op room asks this of the room's owner and abandons
        // the room on any other result, `ERR_NOT_EXISTS` included (observed,
        // the join process `0x141370040`), and its reply handler only copies
        // the clan's name out of `clan_info` (`0x141134330`). An absent record
        // leaves the client's default; a defaulted one would show a clan with
        // no name. That the clan screens take the same answer without a clan
        // shown is inferred.
        GroupView::Info => {
            let mut m = reply(command, ok);
            if let Some(group) = groups.first() {
                m.set_record("clan_info", clan_full(group));
            }
            m
        }
        GroupView::Settings => match groups.first() {
            Some(group) => {
                let mut m = reply(command, ok);
                m.set_record("clan_basic_settings", basic_settings(group));
                m
            }
            None => reply(command, "ERR_NOTCLANMEMBER"),
        },
        GroupView::Roster => {
            let mut m = reply(command, ok);
            let members: Vec<_> = groups.first().map(member_rows).unwrap_or_default();
            m.set_num("clan_member_num", members.len() as i64);
            m.set_list("clan_members", members);
            m
        }
        GroupView::Listing => {
            let mut m = reply(command, ok);
            m.set_list("clan_list", groups.iter().map(clan_full).collect());
            m.set_num("clan_list_num", groups.len() as i64);
            m.set_num("all_list_num", total as i64);
            m.set_num("start_index", offset as i64);
            m
        }
        GroupView::Summaries => {
            let mut m = reply(command, ok);
            let entries = groups
                .iter()
                .map(|g| {
                    let mut e = KvMessage::new();
                    e.set_text("clan_name", &g.group.name);
                    e.set_record("owner_info", owner_info(g));
                    e
                })
                .collect();
            m.set_list("clan_simple_info_list", entries);
            m.set_num("clan_simple_info_list_num", groups.len() as i64);
            m
        }
    }
}

/// `user_id`: `pid` and the `pname` record, in the decoder's order.
fn user_id(profile: ProfileId, name: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("pid", pid(profile));
    m.set_record("pname", crate::pairing::player_name(name));
    m
}

/// One member record (`owner_info`, a `clan_members` entry), converted by the
/// client at `0x1410788d0`.
fn member(row: &GroupMember, online: bool) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_record("user_id", user_id(row.profile, row.name.as_str()));
    m.set_num("coop_level", 1);
    // PES 2018 and PES 2019 store a text `is_coop_beginner` here (READ, their
    // decoders). PES 2020 and PES 2021 have no such key and skip an unknown one
    // (OBSERVED: PES 2020's clan screens ran with it present).
    m.set_text("is_coop_beginner", NO);
    m.set_text("is_follow", NO);
    // OBSERVED (PES 2018 Clan Members screen): 0 prints as 1/1/1970 in Last
    // Access. The World keeps no logout time, so a connected member is
    // stamped now (CHOSEN) and an absent one stays 0.
    m.set_num("last_login", if online { now() } else { 0 });
    m.set_text("current_online_mode", if online { ONLINE_MODE } else { "" });
    m.set_text("is_join_online_mode", if online { YES } else { NO });
    m
}

fn owner_info(group: &GroupRecord) -> KvMessage {
    match &group.leader {
        Some(leader) => member(leader, group.online.contains(&leader.profile)),
        // A leader never seen on this shard has no profile to name; the
        // record is left at the decoder's defaults.
        None => KvMessage::new(),
    }
}

fn member_rows(group: &GroupRecord) -> Vec<KvMessage> {
    group
        .members
        .iter()
        .map(|m| member(m, group.online.contains(&m.profile)))
        .collect()
}

/// `basic_settings` / `clan_basic_settings`.
fn basic_settings(group: &GroupRecord) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("clan_name", &group.group.name);
    m.set_record("owner_info", owner_info(group));
    m.set_text(
        "enable_request",
        if group.group.recruiting != 0 { YES } else { NO },
    );
    m.set_text("clan_comment", &group.group.comment);
    m.set_text("is_banned", NO);
    m
}

/// The division as the client's table spells it: `D1` the top to `D12`, `NONE`
/// before a placement (the same spelling the rankings use).
fn division_name(division: u8) -> String {
    if (1..=pes_world::standings::MAX_DIVISIONS).contains(&division) {
        format!("D{division}")
    } else {
        NO_DIVISION.to_string()
    }
}

/// `clan_stats_online` / `clan_stats_myclub`. `online` is the clan's record,
/// its members' matches added together (CHOSEN, see the module doc); the
/// myClub record is zero because no myClub clan match is recorded. No season
/// is kept, so the season and total records are the same.
fn stats(group: Option<&GroupRecord>) -> KvMessage {
    let s = group.map(|g| g.stats).unwrap_or_default();
    let played = i64::from(s.played);
    let mut matches = KvMessage::new();
    for (key, value) in [
        ("match_count", played),
        ("win_count", i64::from(s.won)),
        ("draw_count", i64::from(s.drawn)),
        ("lose_count", i64::from(s.lost)),
        ("win_s", i64::from(s.win_streak)),
        ("win_s_max", i64::from(s.best_win_streak)),
        ("goal", i64::from(s.goals_for)),
        ("lost_goal", i64::from(s.goals_against)),
    ] {
        matches.set_num(key, value);
    }
    let mut m = KvMessage::new();
    m.set_text("current_division", &division_name(s.standing.division));
    m.set_num(
        "current_rating",
        if played > 0 { i64::from(s.rating) } else { 0 },
    );
    m.set_record("season_match_stats", matches.clone());
    m.set_record("total_match_stats", matches);
    m.set_num("season_win_count", 0);
    m.set_num("residual_div_first_count", 0);
    m
}

/// `clan_info` and a `clan_list` entry, which the decoders read identically.
fn clan_full(group: &GroupRecord) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_record("basic_settings", basic_settings(group));
    let members = member_rows(group);
    m.set_num("clan_member_num", members.len() as i64);
    m.set_list("clan_members", members);
    m.set_record("clan_stats_online", stats(Some(group)));
    m.set_record("clan_stats_myclub", stats(None));
    m
}

/// One `request_info_list` / `pending_info_list` entry, in the decoder's
/// order. `status` is `PENDING` for what waits on the asker and `REQUEST` for
/// what the asker sent (observed: given `REQUEST` for an application waiting
/// on it, a retail client's Requests Received offered "Cancel the request?",
/// its wording for one's own request). `is_new` marks what the asker has to
/// act on (CHOSEN).
fn request_info(row: &GroupRequestRow, direction: RequestDirection) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(
        "type",
        match row.kind {
            GroupRequestKind::Application => "JOIN",
            GroupRequestKind::Invitation => "INVITE",
        },
    );
    let (status, is_new) = match direction {
        RequestDirection::Incoming => ("PENDING", YES),
        RequestDirection::Outgoing => ("REQUEST", NO),
    };
    m.set_text("status", status);
    m.set_text("is_new", is_new);
    m.set_record(
        "appliciant_user_id",
        user_id(row.profile, row.name.as_str()),
    );
    m.set_text("is_coop_beginner", NO);
    m.set_text("is_follow", NO);
    m.set_num("date", row.at);
    m.set_text("applicant_clan_name", &row.group_name);
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, command)
            .set_num(envelope::RQID, 7);
        m
    }

    #[test]
    fn every_command_is_in_the_clients_schema() {
        let schema = crate::schema::parse(include_str!(
            "../../../corpus/pes2021/reference/command-schema.txt"
        ));
        for command in COMMANDS {
            assert!(
                schema.contains_key(*command),
                "{command} is not the client's"
            );
        }
    }

    #[test]
    fn a_player_is_read_as_a_number_or_a_user_record() {
        let mut r = request("CMD_ENTRY_CLAN");
        r.set_num("target_pid", 4_000_000_000);
        assert_eq!(
            player(&r, "target_pid"),
            Some(ProfileId(4_000_000_000u32 as i32))
        );
        assert_eq!(pid(ProfileId(4_000_000_000u32 as i32)), 4_000_000_000);

        let mut target = KvMessage::new();
        target
            .set_num("pid", 42)
            .set_record("pname", crate::pairing::player_name("x"));
        let mut r = request("CMD_INVITE_CLAN");
        r.set_record("target_id", target);
        assert_eq!(player(&r, "target_id"), Some(ProfileId(42)));
    }

    #[test]
    fn a_confirm_names_its_requests_by_type_and_player() {
        let entry = |kind: &str, pid: i64| {
            let mut e = KvMessage::new();
            e.set_text("type", kind)
                .set_record("appliciant_user_id", user_id(ProfileId(pid as i32), "p"));
            e
        };
        let mut r = request("CMD_CONFIRM_CLAN_REQUEST");
        r.set_list("request_list", vec![entry("JOIN", 5), entry("INVITE", 6)]);
        match Pes2021Clans::default().world_command(ConnId(1), &r) {
            Some(Command::AnswerGroupRequests {
                requests,
                accept: true,
                ..
            }) => assert_eq!(
                requests,
                vec![
                    GroupRequestRef {
                        kind: GroupRequestKind::Application,
                        profile: ProfileId(5)
                    },
                    GroupRequestRef {
                        kind: GroupRequestKind::Invitation,
                        profile: ProfileId(6)
                    },
                ]
            ),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn settings_are_read_from_their_record_or_flat() {
        let mut settings = KvMessage::new();
        settings
            .set_text("clan_name", "Tigers")
            .set_text("enable_request", "YES")
            .set_text("clan_comment", "hi");
        let mut nested = request("CMD_SET_CLAN_SETTINGS");
        nested.set_record("clan_basic_settings", settings.clone());
        let mut flat = request("CMD_SET_CLAN_SETTINGS");
        for (k, v) in settings.iter() {
            flat.set_text(k, v.as_str().unwrap());
        }
        for r in [nested, flat] {
            assert_eq!(
                Pes2021Clans::default().world_command(ConnId(1), &r),
                Some(Command::SetGroupSettings {
                    conn: ConnId(1),
                    name: Some("Tigers".into()),
                    recruiting: Some(1),
                    comment: Some("hi".into()),
                })
            );
        }
    }

    #[test]
    fn a_refusal_names_the_command_and_the_clients_error() {
        let refused = Message::Rejected {
            operation: Operation::ApplyToGroup,
            reason: Reject::GroupFull,
        };
        let out = Pes2021Clans::default().render_world(&refused);
        assert_eq!(out[0].command(), Some("CMD_ENTRY_CLAN"));
        assert_eq!(out[0].text("result"), Some("ERR_OPPONENT_CLAN_MEMBER_FULL"));
        let refused = Message::Rejected {
            operation: Operation::OfferGroupPlace,
            reason: Reject::GroupFull,
        };
        assert_eq!(
            Pes2021Clans::default().render_world(&refused)[0].text("result"),
            Some("ERR_SELF_CLAN_MEMBER_FULL")
        );
    }

    #[test]
    fn a_connected_member_has_a_last_login_and_an_absent_one_none() {
        use pes_world::groups::GroupRole;
        use pes_world::model::Name;
        let row = GroupMember {
            profile: ProfileId(5),
            name: Name::new("Aldo"),
            role: GroupRole::Member,
            division: 0,
            rating: 0,
            lobby: None,
            lobby_name: String::new(),
        };
        assert!(member(&row, true).num("last_login").unwrap() > 1_700_000_000);
        assert_eq!(member(&row, false).num("last_login"), Some(0));
    }

    #[test]
    fn a_push_with_no_watch_is_not_rendered() {
        assert!(Pes2021Clans::default()
            .render_world(&Message::GroupMemberList(Vec::new()))
            .is_empty());
        assert!(Pes2021Clans::default()
            .render_world(&Message::GroupInviteReceived { from: ProfileId(1) })
            .is_empty());
    }

    #[test]
    fn a_clan_with_matches_reports_its_record_and_division() {
        use pes_world::groups::{Group, GroupRole};
        use pes_world::ids::{GroupId, UserId};
        use pes_world::model::Name;
        let leader = GroupMember {
            profile: ProfileId(5),
            name: Name::new("Aldo"),
            role: GroupRole::Leader,
            division: 0,
            rating: 0,
            lobby: None,
            lobby_name: String::new(),
        };
        let mut group = GroupRecord {
            group: Group::restored(GroupId(1), "Reds".into(), UserId(1)),
            leader: Some(leader.clone()),
            members: vec![leader],
            online: Vec::new(),
            stats: Default::default(),
        };
        let empty = clan_full(&group);
        let online = empty.record("clan_stats_online").unwrap();
        assert_eq!(online.text("current_division"), Some("NONE"));
        group.stats.played = 4;
        group.stats.won = 3;
        group.stats.lost = 1;
        group.stats.goals_for = 9;
        group.stats.goals_against = 3;
        group.stats.best_win_streak = 3;
        group.stats.rating = 1200;
        group.stats.standing.division = 2;
        let full = clan_full(&group);
        let online = full.record("clan_stats_online").unwrap();
        assert_eq!(online.text("current_division"), Some("D2"));
        assert_eq!(online.num("current_rating"), Some(1200));
        let total = online.record("total_match_stats").unwrap();
        assert_eq!(total.num("match_count"), Some(4));
        assert_eq!(total.num("win_count"), Some(3));
        assert_eq!(total.num("lose_count"), Some(1));
        assert_eq!(total.num("goal"), Some(9));
        assert_eq!(total.num("lost_goal"), Some(3));
        let myclub = full.record("clan_stats_myclub").unwrap();
        assert_eq!(myclub.text("current_division"), Some("NONE"));
    }
}
