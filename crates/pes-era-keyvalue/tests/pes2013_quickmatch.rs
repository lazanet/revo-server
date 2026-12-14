//! The quick-match messages PES 2013's job parses carry every field it
//! requires (docs/pes2013-live-commands.md, lobby section).

use pes_era_keyvalue::pes2013_quickmatch::{accept_res, criteria, member_notice, start_res};
use pes_proto::kv::KvMessage;
use pes_world::command::QuickMatchMember;
use pes_world::ids::{ProfileId, UserId};
use pes_world::model::{Name, Profile};

#[test]
fn the_start_reply_carries_the_three_required_numbers() {
    let m = start_res();
    for f in ["tryCount", "ping", "pingAdd"] {
        assert!(m.num(f).is_some(), "{f}");
    }
}

#[test]
fn every_member_record_has_all_21_fields_and_one_owner() {
    let member = |n: i32| QuickMatchMember {
        profile: Profile::new(ProfileId(n), UserId(n as u32), Name::new(format!("p{n}"))),
        addresses: Default::default(),
        guests: false,
    };
    let m = member_notice(&[member(2), member(1)]);
    assert_eq!(m.num("member_num"), Some(2));
    let entries = m.list("member").unwrap();
    for e in entries {
        assert_eq!(e.len(), 21, "{e:?}");
    }
    assert_eq!(entries[0].text("is_owner"), Some("YES"));
    assert_eq!(entries[1].text("is_owner"), Some("NO"));
    assert_eq!(entries[0].num("matching_order"), Some(0));
    let accept = accept_res(&[2, 1]);
    assert_eq!(accept.list("member").unwrap().len(), 2);
}

#[test]
fn game_time_is_read_as_minutes() {
    let req = KvMessage::parse_payload(
        r#"result="NOERR",type="1VS1",player_num=2,game_time="15MINUTES",is_rating="NO",msg="MSG_QUICK_REQ_MATCHING_START_NTL""#,
    );
    assert_eq!(criteria(&req).minutes, 15);
}

/// Observed on two retail clients: a ranked search after "Add Guest User"
/// carries `has_guestplayer="YES"`; the notice has to say so, or each client
/// abandons the 2 vs 2 it asked for.
#[test]
fn a_guest_search_is_its_own_mode_and_the_notice_reports_the_guest() {
    let mut request = pes_proto::KvMessage::new();
    request
        .set_text("msg", "MSG_QUICK_REQ_MATCHING_START_NTL")
        .set_text("game_time", "GT10")
        .set_text("has_guestplayer", "YES");
    let criteria = pes_era_keyvalue::pes2013_quickmatch::criteria(&request);
    assert_ne!(criteria.mode & pes_world::model::GUEST_SEARCH, 0);
    request.set_text("has_guestplayer", "NO");
    assert_eq!(
        pes_era_keyvalue::pes2013_quickmatch::criteria(&request).mode,
        0
    );

    let member = |n: i32| QuickMatchMember {
        profile: Profile::new(ProfileId(n), UserId(n as u32), Name::new(format!("p{n}"))),
        addresses: Default::default(),
        guests: true,
    };
    let m = member_notice(&[member(2), member(1)]);
    // Read from the client: consoles first, each YES, then one NO record per
    // guest, so the client counts 4 - 2 = 2 consoles of two players each.
    assert_eq!(m.num("member_num"), Some(4));
    let entries = m.list("member").unwrap();
    let flags: Vec<_> = entries
        .iter()
        .map(|e| e.text("has_guestplayer").unwrap())
        .collect();
    assert_eq!(flags, ["YES", "YES", "NO", "NO"]);
    let pids: Vec<_> = entries.iter().map(|e| e.num("pid").unwrap()).collect();
    assert_eq!(pids, [2, 1, 2, 1]);
    let orders: Vec<_> = entries
        .iter()
        .map(|e| e.num("matching_order").unwrap())
        .collect();
    assert_eq!(orders, [0, 1, 2, 3]);
    assert_eq!(
        pes_era_keyvalue::pes2013_quickmatch::notice_pids(&[member(2), member(1)]),
        vec![2, 1, 2, 1]
    );
}
