//! PES 2011's community records, which differ from PES 2013's.
//!
//! READ from `pes2011.exe` (2026-10-15). Each record list is read element by
//! element as `.<key>[i]` and its keys through one slot table, every key of
//! which is required: one missing or one enum value not in its table drops
//! the whole reply, and the client shows "An error has occurred." (OBSERVED
//! with PES 2013's record in `CMD_GET_JOINEDCOMMULIST`).
//!
//! - `CMD_GET_JOINEDCOMMULIST` (`0x525510`, elements `0x54ea30`): `commu_num`
//!   at most 5, and `clist`, each: `commu_id` (u32), `member_count`,
//!   `logon_member_count`, `total_match_count`, `total_legends_count`,
//!   `total_compe_count` (i32), `update_date` (u32), `start_time`,
//!   `end_time` (i32), `commu_name`, `commu_description`, `invite_only`,
//!   `password` (text), `week` (seven `NO`/`YES`, table 0x4c) and
//!   `owner_info`.
//! - `CMD_GET_COMMU_INFO` (`0x5511d0`): `commu_info`, a list of one record
//!   with `commu_name`, `commu_description`, `invite_only`, `password`,
//!   `start_time`, `end_time`, `week` and `owner_info`.
//! - `CMD_REQWATCHL_COMMU_MEMBERLIST` (`0x54a060`), which PES 2011 sends
//!   where PES 2013 sends `CMD_GET_COMMU_MEMBERLIST`: `member_list_num` at
//!   most 32, and `member_list`, each: `mode` (table 0x36), `lobby_name`,
//!   `block_name`, `commu_name` (text), `commu_id`, `room_id` (u32),
//!   `beginnermark` (`NO`/`YES`), `position_want` (table 0x3e),
//!   `selfreport_level` (table 0x3d), `compe_id` (u32, read only in mode
//!   `COMMUNITY_COMPE`), `desired_position` (eight `NO`/`YES`) and `info`, a
//!   player record as `owner_info`.
//! - `CMD_SEARCH_COMMU` (keyword mode): `commu_num` at most 100,
//!   `total_found_num`, and `mlist`, each a joined-list record (READ, the
//!   element parser `0x54ea30`; the ranking search, `0x54ff00`, is not served).
//! - `owner_info` (`0x549510`): a list of one record, `pid` (u32), `name`,
//!   `manner` (i32), `division` (table 0x16, `D5`..`D1`, `NONE`), `rating`
//!   (i32), `status` (table 0x05, `LOGIN LOGOUT COMMU_DELETED`), `lang`
//!   (table 0x1c), `index` (i32), `npid` (text).
//!
//! CHOSEN: the World keeps no active days, hours, password or invitation
//! setting for a community, so every day is active, the hours are 0 to 0,
//! there is no password and anyone may join; `total_match_count` is the
//! matches played in the community's own lobby (the World's count for the
//! group), the other totals and `manner` are 0;
//! `division` is `NONE` (how PES 2011 numbers divisions is not read);
//! `lang` is `ANY`; `update_date` is now. In the member list a member is
//! in mode `NONE`, outside any lobby or room, a beginner wanting no position
//! in particular (`CF` as the one `position_want` must name).

use pes_proto::KvMessage;
use pes_world::command::{GroupView, Message};
use pes_world::model::{GroupMember, GroupRecord};

/// The most communities the joined list may carry (READ).
const JOINED_MAX: usize = 5;
/// The most communities a PES 2012 search page may carry (READ, `0x54e7f2`).
const SEARCH_MAX_2012: usize = 20;
/// The most communities a search page may carry (READ).
const SEARCH_MAX: usize = 100;
/// The most members the member list may carry (READ).
const MEMBERS_MAX: usize = 32;
/// PES 2011's member list request.
pub const MEMBER_LIST: &str = "CMD_REQWATCHL_COMMU_MEMBERLIST";

/// The PES 2011 reply for `message`, where its record differs from PES
/// 2013's; `None` where PES 2013's reply serves.
pub fn render(message: &Message) -> Option<KvMessage> {
    let Message::GroupRecords {
        view,
        groups,
        total,
        ..
    } = message
    else {
        return None;
    };
    let mut m = KvMessage::new();
    match view {
        GroupView::Summaries => {
            m.set_text("msg", "CMD_GET_JOINEDCOMMULIST");
            m.set_text("result", "NOERR");
            let clist: Vec<KvMessage> = groups.iter().take(JOINED_MAX).map(summary).collect();
            m.set_num("commu_num", clist.len() as i64);
            m.set_list("clist", clist);
        }
        GroupView::Info => {
            m.set_text("msg", "CMD_GET_COMMU_INFO");
            match groups.first() {
                Some(group) => {
                    m.set_text("result", "NOERR");
                    let mut info = KvMessage::new();
                    settings(&mut info, group);
                    m.set_list("commu_info", vec![info]);
                }
                None => {
                    m.set_text("result", "ERR_COMMUNOTEXIST");
                }
            }
        }
        GroupView::Listing => {
            m.set_text("msg", "CMD_SEARCH_COMMU");
            m.set_text("result", "NOERR");
            let found: Vec<KvMessage> = groups.iter().take(SEARCH_MAX).map(summary).collect();
            m.set_num("commu_num", found.len() as i64);
            m.set_num("total_found_num", *total as i64);
            m.set_list("mlist", found);
        }
        GroupView::Roster => {
            m.set_text("msg", MEMBER_LIST);
            match groups.first() {
                Some(group) => {
                    m.set_text("result", "NOERR");
                    let members: Vec<KvMessage> = group
                        .members
                        .iter()
                        .take(MEMBERS_MAX)
                        .enumerate()
                        .map(|(i, p)| member(p, group, i))
                        .collect();
                    m.set_num("member_list_num", members.len() as i64);
                    m.set_list("member_list", members);
                    // The request names its list for the client's generic
                    // list watch (`listnum_name`, `list_name`, `listid_name`
                    // `info.pid`, OBSERVED), which needs `list_type` too; see
                    // `crate::catalog`. Without it the watch fails and the
                    // client leaves the community before reading the list
                    // (OBSERVED under a debugger: the error flag set, the
                    // parser `0x525710` never reached).
                    m.set_text("list_type", "ADD");
                }
                None => {
                    m.set_text("result", "ERR_COMMUNOTEXIST");
                }
            }
        }
        _ => return None,
    }
    Some(m)
}

/// `index` is the member's slot in the client's 32-entry member table (READ,
/// `0x543e20` indexes it by `info.index`); two members on one slot leave only
/// the last, and a player whose own entry was overwritten fails the
/// "member of this community" check and is logged out (OBSERVED: with two
/// members both at 0, the first could not enter).
fn member(p: &GroupMember, group: &GroupRecord, index: usize) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("mode", "NONE");
    m.set_text("lobby_name", "");
    m.set_text("block_name", "");
    m.set_text("commu_name", &group.group.name);
    m.set_num("commu_id", i64::from(group.group.id.0));
    m.set_num("room_id", 0);
    m.set_text("beginnermark", "NO");
    m.set_text("position_want", "CF");
    m.set_text("selfreport_level", "BEGINNER");
    m.set_num("compe_id", 0);
    m.set_text_array("desired_position", &["NO"; 8]);
    let mut info = player(Some(p), group);
    info.set_num("index", index as i64);
    m.set_list("info", vec![info]);
    m
}

/// PES 2012's joined list and community info, which are PES 2011's with
/// more keys (READ from a dump of the running client, slot tables, every key
/// required): the joined list's record (from `0x5c9ed1`) adds
/// `total_league_count`, `now_league_count`, `versus_match_count` and
/// `versus_win_average`, and the player record (`0x5c4270`) has
/// `is_restricted` where PES 2011 has `manner` (an extra key is not read, so
/// `manner` stays). Its member list answers `CMD_GET_COMMU_MEMBERLIST`
/// (PES 2013's name; parser `0x554582`): `member_list_num` (at most 100),
/// `member_total_num` and `member_list`, each element PES 2011's (parser
/// `0x5c4f40`, eight `desired_position`) with the PES 2012 player record as
/// `info`. With PES 2013's member record the client left the community
/// right after the list (OBSERVED). Its search reply (after the send at
/// `0x54e705`) is `commu_list_num` (at most 20), `total_found_num` and
/// `commu_list`, each element read by `0x5c9a80` (the joined list's record)
/// or `0x5cb170` (the ranking search's); which one a keyword search takes is
/// INFERRED to be the first, as on PES 2011. CHOSEN: the added counts are 0,
/// nobody is restricted.
pub fn render_2012(message: &Message) -> Option<KvMessage> {
    if let Message::GroupCard { group, .. } = message {
        return Some(card_2012(group.as_deref()));
    }
    let Message::GroupRecords { view, .. } = message else {
        return None;
    };
    if let GroupView::Listing = view {
        let Message::GroupRecords { groups, total, .. } = message else {
            return None;
        };
        let found: Vec<KvMessage> = groups
            .iter()
            .take(SEARCH_MAX_2012)
            .map(|g| record_2012(summary(g)))
            .collect();
        let mut m = KvMessage::new();
        m.set_text("msg", "CMD_SEARCH_COMMU");
        m.set_text("result", "NOERR");
        m.set_num("commu_list_num", found.len() as i64);
        m.set_num("total_found_num", *total as i64);
        m.set_list("commu_list", found);
        return Some(m);
    }
    if !matches!(
        view,
        GroupView::Summaries | GroupView::Info | GroupView::Roster
    ) {
        return None;
    }
    let mut m = render(message)?;
    if matches!(view, GroupView::Roster) {
        m.set_text("msg", "CMD_GET_COMMU_MEMBERLIST");
        let members = m
            .list("member_list")
            .map(<[KvMessage]>::to_vec)
            .unwrap_or_default();
        m.set_num("member_total_num", members.len() as i64);
        let members = members
            .into_iter()
            .map(|mut e| {
                if let Some(info) = e.list("info").map(<[KvMessage]>::to_vec) {
                    let info = info
                        .into_iter()
                        .map(|mut i| {
                            i.set_text("is_restricted", "NO");
                            i
                        })
                        .collect();
                    e.set_list("info", info);
                }
                e
            })
            .collect();
        m.set_list("member_list", members);
        return Some(m);
    }
    // PES 2012's info record is the joined-list record: its reader (the
    // community record parser 0x5c9a80, called for `commu_info` at 0x551b0b)
    // requires `commu_id`, `member_count`, `logon_member_count`, the match and
    // league counts and `update_date` beside the settings. Sent the settings
    // alone, all ten were missing and the client raised "An error has
    // occurred." (OBSERVED under a debugger, 2026-10-20, on entering a
    // community league).
    if let (GroupView::Info, Message::GroupRecords { groups, .. }) = (view, message) {
        if let Some(group) = groups.first() {
            m.set_list("commu_info", vec![record_2012(summary(group))]);
        }
        return Some(m);
    }
    if let Some(records) = m.list("clist").map(<[KvMessage]>::to_vec) {
        let records = records.into_iter().map(record_2012).collect();
        m.set_list("clist", records);
    }
    Some(m)
}

/// The reply to PES 2012's `CMD_GET_COMMU_CARD`. READ (2026-10-20, from the
/// client): the handler `0x61c420` checks `result`, then `0x61c2e0` parses
/// `commu_info` with the community record parser `0x5c9a80`, the same call
/// and record as the info reply, and reads no other key (`pid`, `pname` and
/// `xuid` of PES 2013's card are not read). CHOSEN: with no community to
/// recommend the reply is `ERR_DATANOTFOUND`, the command's own error, which
/// the client skips silently; `NOERR` without a record shows an empty card.
fn card_2012(group: Option<&GroupRecord>) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("msg", "CMD_GET_COMMU_CARD");
    match group {
        Some(group) => {
            m.set_text("result", "NOERR");
            m.set_list("commu_info", vec![record_2012(summary(group))]);
        }
        None => {
            m.set_text("result", "ERR_DATANOTFOUND");
        }
    }
    m
}

/// A joined-list record in PES 2012's shape.
fn record_2012(mut r: KvMessage) -> KvMessage {
    for k in [
        "total_league_count",
        "now_league_count",
        "versus_match_count",
        "versus_win_average",
    ] {
        r.set_num(k, 0);
    }
    with_restricted_owner(r)
}

/// `owner_info` with PES 2012's `is_restricted`.
fn with_restricted_owner(mut r: KvMessage) -> KvMessage {
    if let Some(owners) = r.list("owner_info").map(<[KvMessage]>::to_vec) {
        let owners = owners
            .into_iter()
            .map(|mut o| {
                o.set_text("is_restricted", "NO");
                o
            })
            .collect();
        r.set_list("owner_info", owners);
    }
    r
}

fn summary(group: &GroupRecord) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("commu_id", i64::from(group.group.id.0));
    m.set_num("member_count", group.members.len() as i64);
    m.set_num("logon_member_count", group.online.len() as i64);
    m.set_num("total_match_count", i64::from(group.group.matches));
    for key in ["total_legends_count", "total_compe_count"] {
        m.set_num(key, 0);
    }
    m.set_num("update_date", crate::pes2013_match::now());
    settings(&mut m, group);
    m
}

/// The keys the joined list and the info reply share.
fn settings(m: &mut KvMessage, group: &GroupRecord) {
    m.set_text("commu_name", &group.group.name);
    m.set_text("commu_description", &group.group.comment);
    m.set_text("invite_only", "NO");
    m.set_text("password", "");
    m.set_num("start_time", 0);
    m.set_num("end_time", 0);
    m.set_text_array("week", &["YES"; 7]);
    let owner = group.leader.as_ref().or(group.members.first());
    m.set_list("owner_info", vec![player(owner, group)]);
}

fn player(member: Option<&GroupMember>, group: &GroupRecord) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("pid", member.map_or(0, |p| i64::from(p.profile.0 as u32)));
    m.set_text("name", member.map_or("", |p| p.name.as_str()));
    m.set_num("manner", 0);
    m.set_text("division", "NONE");
    m.set_num("rating", member.map_or(0, |p| i64::from(p.rating)));
    let online = member.is_some_and(|p| group.online.contains(&p.profile));
    m.set_text("status", if online { "LOGIN" } else { "LOGOUT" });
    m.set_text("lang", "ANY");
    m.set_num("index", 0);
    m.set_text("npid", "");
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_world::groups::{Group, GroupRole};
    use pes_world::ids::{GroupId, ProfileId, UserId};
    use pes_world::model::Name;

    fn group() -> GroupRecord {
        let leader = GroupMember {
            profile: ProfileId(17),
            name: Name::new("Aldo"),
            role: GroupRole::Leader,
            division: 0,
            rating: 500,
            lobby: None,
            lobby_name: String::new(),
        };
        GroupRecord {
            group: Group::restored(GroupId(5), "Elevens".into(), UserId(1)),
            leader: Some(leader.clone()),
            members: vec![leader],
            online: vec![ProfileId(17)],
            stats: Default::default(),
        }
    }

    #[test]
    fn the_match_count_is_the_groups_own() {
        let mut g = group();
        g.group.matches = 4;
        let m = render(&Message::GroupRecords {
            view: GroupView::Summaries,
            groups: vec![g],
            total: 1,
            offset: 0,
        })
        .unwrap();
        let c = &m.list("clist").unwrap()[0];
        assert_eq!(c.num("total_match_count"), Some(4));
        assert_eq!(c.num("total_legends_count"), Some(0));
    }

    #[test]
    fn the_joined_list_carries_every_key_of_pes2011_s_table() {
        let m = render(&Message::GroupRecords {
            view: GroupView::Summaries,
            groups: vec![group()],
            total: 1,
            offset: 0,
        })
        .unwrap();
        assert_eq!(m.num("commu_num"), Some(1));
        let c = &m.list("clist").unwrap()[0];
        for key in [
            "commu_id",
            "member_count",
            "logon_member_count",
            "total_match_count",
            "total_legends_count",
            "total_compe_count",
            "update_date",
            "start_time",
            "end_time",
        ] {
            assert!(c.num(key).is_some(), "{key}");
        }
        for key in ["commu_name", "commu_description", "invite_only", "password"] {
            assert!(c.text(key).is_some(), "{key}");
        }
        assert_eq!(c.array("week").map(<[_]>::len), Some(7));
        let owner = &c.list("owner_info").unwrap()[0];
        assert_eq!(owner.text("status"), Some("LOGIN"));
        assert_eq!(owner.text("division"), Some("NONE"));
        assert_eq!(owner.num("pid"), Some(17));
    }

    /// PES 2012 reads the info record with the joined list's parser, every
    /// key required.
    #[test]
    fn pes2012_s_info_record_carries_every_key_of_its_parser() {
        let m = render_2012(&Message::GroupRecords {
            view: GroupView::Info,
            groups: vec![group()],
            total: 1,
            offset: 0,
        })
        .unwrap();
        assert_eq!(m.text("msg"), Some("CMD_GET_COMMU_INFO"));
        let c = &m.list("commu_info").unwrap()[0];
        for key in [
            "commu_id",
            "member_count",
            "logon_member_count",
            "total_match_count",
            "total_legends_count",
            "total_league_count",
            "now_league_count",
            "versus_match_count",
            "versus_win_average",
            "update_date",
            "start_time",
            "end_time",
        ] {
            assert!(c.num(key).is_some(), "{key}");
        }
        for key in ["commu_name", "commu_description", "invite_only", "password"] {
            assert!(c.text(key).is_some(), "{key}");
        }
        assert_eq!(
            c.list("owner_info").unwrap()[0].text("is_restricted"),
            Some("NO")
        );
    }

    /// The card is the info record under the card's own command name, and
    /// nothing to recommend is the command's own error.
    #[test]
    fn pes2012_s_card_is_the_info_record_or_its_own_error() {
        let card = render_2012(&Message::GroupCard {
            profile: Some(ProfileId(17)),
            name: Name::new("Aldo"),
            group: Some(Box::new(group())),
        })
        .unwrap();
        assert_eq!(card.text("msg"), Some("CMD_GET_COMMU_CARD"));
        assert_eq!(card.text("result"), Some("NOERR"));
        let c = &card.list("commu_info").unwrap()[0];
        assert_eq!(c.num("commu_id"), Some(5));
        assert_eq!(c.text("commu_name"), Some("Elevens"));
        assert!(c.num("total_legends_count").is_some());
        assert!(c.list("owner_info").is_some());
        let none = render_2012(&Message::GroupCard {
            profile: None,
            name: Name::new(""),
            group: None,
        })
        .unwrap();
        assert_eq!(none.text("result"), Some("ERR_DATANOTFOUND"));
        assert!(none.list("commu_info").is_none());
    }

    #[test]
    fn the_member_list_is_pes2011_s_and_named_for_its_request() {
        let m = render(&Message::GroupRecords {
            view: GroupView::Roster,
            groups: vec![group()],
            total: 1,
            offset: 0,
        })
        .unwrap();
        assert_eq!(m.command(), Some(MEMBER_LIST));
        assert_eq!(m.num("member_list_num"), Some(1));
        assert_eq!(m.text("list_type"), Some("ADD"));
        let e = &m.list("member_list").unwrap()[0];
        assert_eq!(e.array("desired_position").map(<[_]>::len), Some(8));
        assert_eq!(e.list("info").unwrap()[0].text("name"), Some("Aldo"));
    }

    #[test]
    fn each_member_has_its_own_slot_index() {
        let mut g = group();
        let mut second = g.members[0].clone();
        second.profile = ProfileId(18);
        g.members.push(second);
        let m = render(&Message::GroupRecords {
            view: GroupView::Roster,
            groups: vec![g],
            total: 1,
            offset: 0,
        })
        .unwrap();
        let index =
            |i: usize| m.list("member_list").unwrap()[i].list("info").unwrap()[0].num("index");
        assert_eq!((index(0), index(1)), (Some(0), Some(1)));
    }

    #[test]
    fn pes2012_s_joined_list_and_member_list_carry_its_keys() {
        let summaries = Message::GroupRecords {
            view: GroupView::Summaries,
            groups: vec![group()],
            total: 1,
            offset: 0,
        };
        let m = render_2012(&summaries).unwrap();
        let c = &m.list("clist").unwrap()[0];
        assert_eq!(c.num("versus_win_average"), Some(0));
        assert_eq!(
            c.list("owner_info").unwrap()[0].text("is_restricted"),
            Some("NO")
        );
        let roster = Message::GroupRecords {
            view: GroupView::Roster,
            groups: vec![group()],
            total: 1,
            offset: 0,
        };
        let r = render_2012(&roster).unwrap();
        assert_eq!(r.command(), Some("CMD_GET_COMMU_MEMBERLIST"));
        assert_eq!(r.num("member_total_num"), Some(1));
        let info = &r.list("member_list").unwrap()[0].list("info").unwrap()[0];
        assert_eq!(info.text("is_restricted"), Some("NO"));
    }

    #[test]
    fn a_pes2012_search_lists_its_records_under_commu_list() {
        let m = render_2012(&Message::GroupRecords {
            view: GroupView::Listing,
            groups: vec![group()],
            total: 3,
            offset: 0,
        })
        .unwrap();
        assert_eq!(m.num("commu_list_num"), Some(1));
        assert_eq!(m.num("total_found_num"), Some(3));
        let c = &m.list("commu_list").unwrap()[0];
        assert_eq!(c.num("versus_match_count"), Some(0));
    }

    #[test]
    fn a_search_lists_joined_list_records_under_mlist() {
        let m = render(&Message::GroupRecords {
            view: GroupView::Listing,
            groups: vec![group()],
            total: 7,
            offset: 0,
        })
        .unwrap();
        assert_eq!(m.command(), Some("CMD_SEARCH_COMMU"));
        assert_eq!(m.num("total_found_num"), Some(7));
        assert_eq!(m.list("mlist").unwrap()[0].num("commu_id"), Some(5));
    }

    #[test]
    fn the_info_reply_is_a_list_of_one() {
        let m = render(&Message::GroupRecords {
            view: GroupView::Info,
            groups: vec![group()],
            total: 1,
            offset: 0,
        })
        .unwrap();
        assert_eq!(m.list("commu_info").map(<[_]>::len), Some(1));
    }
}
