//! PES 2013's quick match, as its client's quick-match job speaks it.
//!
//! OBSERVED (static, docs/pes2013-live-commands.md, lobby section): the menu's
//! `CMD_START_QUICKMATCH_NTL` never reaches the wire. It starts a local job
//! that talks to the server in `MSG_QUICK_*_NTL` messages, matched by `msg`
//! alone:
//!
//! 1. client `MSG_QUICK_REQ_MATCHING_START_NTL` (no pid; the connection is
//!    the player) -> server `MSG_QUICK_MATCHING_START_RES_NTL` with `tryCount`,
//!    `ping`, `pingAdd`, all required. The World queues the player.
//! 2. when paired, server `MSG_QUICK_MATCH_MEMBER_NOTICE_NTL` to every member,
//!    the same list for all: 21 required fields per member, including each
//!    one's NTL addresses. The client then pings its peers.
//! 3. client `MSG_QUICK_MATCH_MEMBER_REPLY_NTL` -> server
//!    `MSG_QUICK_MATCHING_RES_NTL`.
//! 4. client `MSG_QUICK_ACCEPT_MATCH_OFFER_NTL` -> server
//!    `MSG_QUICK_ACCEPT_MATCH_OFFER_RES_NTL` with `member=[{pid, matching_order}]`
//!    for exactly the notice's pids. The World puts the player in the paired
//!    room here, because the owner's next commands are room-scoped.
//!
//! The owner is `matching_order` 0 and `is_owner="YES"`: the player who
//! searched first. The clients place sides themselves from that list.
//!
//! INFERRED or CHOSEN, and so seams:
//! - MATCHING_RES is sent to each member when it replies, whatever it
//!   reported; a member reporting `ERR_PING_REFUSAL` for a peer is not
//!   re-paired.
//! - `tryCount`, `ping` and `pingAdd` are 0; nothing here measures them.
//! - `manner`, `nickname_id`, country and area, and the Master League fields
//!   are defaults; the World does not hold them.

use pes_proto::KvMessage;
use pes_world::command::QuickMatchMember;
use pes_world::ids::wire_pid;
use pes_world::model::QuickMatchCriteria;

use crate::envelope;

fn message(name: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, name);
    m.set_text(envelope::RESULT, "NOERR");
    m
}

/// The search's criteria. `game_time` is text such as `10MINUTES` (or `GT05`
/// from a competition, observed); its digits are the minutes.
pub fn criteria(request: &KvMessage) -> QuickMatchCriteria {
    let minutes = request
        .text("game_time")
        .map(|t| t.chars().filter(char::is_ascii_digit).collect::<String>())
        .and_then(|d| d.parse().ok())
        .or_else(|| request.num("game_time").map(|n| n as u8))
        .unwrap_or(10);
    // `type="COMPE"` is a competition's qualifying match (observed: the cup
    // menu's "To Next Match"). The World pairs it within the searcher's own
    // competition only.
    let mut mode = if request.text("type") == Some("COMPE") {
        pes_world::competition::QUALIFYING_SEARCH
    } else {
        0
    };
    // `has_guestplayer="YES"` is a search made with a local guest beside the
    // player, which the ranked menu calls a 2 vs 2 match (observed: both
    // clients sent it after "Add Guest User"). It pairs only with other guest
    // searches, and the notice reports it for every member.
    if request.text("has_guestplayer") == Some("YES") {
        mode |= pes_world::model::GUEST_SEARCH;
    }
    QuickMatchCriteria {
        minutes,
        similar_rating: request.text("is_rating") == Some("YES"),
        chat: true,
        mode,
        unranked: false,
    }
}

pub fn start_res() -> KvMessage {
    let mut m = message("MSG_QUICK_MATCHING_START_RES_NTL");
    m.set_num("tryCount", 0);
    m.set_num("ping", 0);
    m.set_num("pingAdd", 0);
    m
}

fn address(sa_data: &str) -> KvMessage {
    let mut a = KvMessage::new();
    a.set_num("address_family", 1);
    a.set_text("sa_data", sa_data);
    a
}

/// The notice's member records, owner first, as (member, is_guest_record).
///
/// READ (parser `0x10e75d0`, side assignment `0x10e3c30`, builder
/// `0x10e6b30`): the client starts its count of players to reach at
/// `member_num`, takes one off for every record whose `has_guestplayer` is
/// YES, and then reads only that many leading records as the match's consoles,
/// weighting a YES record as two players. So a console with a guest is a YES
/// record, and its guest is an extra record after every console, counted in
/// `member_num` and never read beyond the count. Two two-player consoles are
/// therefore four records: `[A YES, B YES, A's guest, B's guest]`.
///
/// CHOSEN: a guest record repeats its console's pid (the accept reply must
/// name only pids the notice named, `0x10e5b90`) and is otherwise that
/// console's record with `has_guestplayer` NO and the next `matching_order`.
pub(crate) fn records(members: &[QuickMatchMember]) -> Vec<(&QuickMatchMember, bool)> {
    let consoles = members.iter().map(|m| (m, false));
    let guests = members.iter().filter(|m| m.guests).map(|m| (m, true));
    consoles.chain(guests).collect()
}

/// The pids of the notice's records in matching order, which the accept
/// reply repeats exactly.
pub fn notice_pids(members: &[QuickMatchMember]) -> Vec<i64> {
    records(members)
        .iter()
        .map(|(m, _)| wire_pid(m.profile.id.0))
        .collect()
}

/// `MSG_QUICK_MATCH_MEMBER_NOTICE_NTL`: every member, owner first.
pub fn member_notice(members: &[QuickMatchMember]) -> KvMessage {
    let records = records(members);
    let mut m = message("MSG_QUICK_MATCH_MEMBER_NOTICE_NTL");
    m.set_num("member_num", records.len() as i64);
    m.set_num("derby_income", 0);
    m.set_text("is_old_member", "NO");
    let entries = records
        .iter()
        .enumerate()
        .map(|(order, (member, guest_record))| {
            let ntl = member.addresses.ntl.clone().unwrap_or_default();
            let mut e = KvMessage::new();
            e.set_num("matching_order", order as i64);
            e.set_text("is_owner", if order == 0 { "YES" } else { "NO" });
            e.set_num("pid", wire_pid(member.profile.id.0));
            e.set_text("pname", member.profile.name.as_str());
            e.set_num("nickname_id", 0);
            e.set_text("manner", "3");
            e.set_num("ntl_nat_type", ntl.nat_type);
            e.set_record("host_addr", address(&ntl.host));
            e.set_record("reflexive_addr", address(&ntl.reflexive));
            e.set_record("relayed_addr", address(&ntl.relayed));
            e.set_text(
                "has_guestplayer",
                if member.guests && !guest_record {
                    "YES"
                } else {
                    "NO"
                },
            );
            e.set_text("is_begin", "NO");
            e.set_num("from_country", 0);
            e.set_num("from_area", 0);
            e.set_text("is_restricted", "NO");
            // The World's rating (`pes_world::standings`), which the other
            // player's similar-rating search was matched on.
            e.set_num("rating", i64::from(member.profile.stats.current_rating()));
            e.set_num("ml_rating", 0);
            e.set_text("ml_team_name", "");
            e.set_num("ml_base_team_id", 0);
            e.set_text("ml_team_type", "");
            e.set_num("team_power", 0);
            e
        })
        .collect();
    m.set_list("member", entries);
    m
}

pub fn matching_res() -> KvMessage {
    message("MSG_QUICK_MATCHING_RES_NTL")
}

/// `MSG_QUICK_ACCEPT_MATCH_OFFER_RES_NTL` for the notice's pids, in order.
pub fn accept_res(pids: &[i64]) -> KvMessage {
    let mut m = message("MSG_QUICK_ACCEPT_MATCH_OFFER_RES_NTL");
    let entries = pids
        .iter()
        .enumerate()
        .map(|(order, pid)| {
            let mut e = KvMessage::new();
            e.set_num("pid", *pid);
            e.set_num("matching_order", order as i64);
            e
        })
        .collect();
    m.set_list("member", entries);
    m
}
