//! PES 2014's Competition Online entries through the chain a PES 2014 listener
//! serves: the competition list, joining, the entry state and leaving.
//!
//! READ: the field lists are the client's codecs
//! (`corpus/pes2014/reference/command-schema.txt`). INFERRED: with no
//! competition scheduled the answers are the empty state PES 2017's handler
//! gives the same commands, which carry the same request fields.

mod pes2014_net;

use pes2014_net::*;
use pes_world::ConnId;

#[test]
fn the_competition_list_is_empty_and_well_formed_without_a_schedule() {
    let mut net = Net::new();
    let a = ConnId(50_001);
    net.connect(a, 50_101, "alice");
    let mut mode = request("CMD_JOIN_COMPLG_MODE", 3);
    mode.set_text("jdlc_type", "");
    net.send(a, mode);
    assert_eq!(
        one(&net.take(a), "CMD_JOIN_COMPLG_MODE").text("result"),
        Some("NOERR")
    );
    let mut list = request("CMD_GET_COMPLG_LIST", 4);
    list.set_text("compe_list_kind", "NORMAL")
        .set_text("compe_kind", "")
        .set_text("compe_mode", "");
    net.send(a, list);
    let got = net.take(a);
    let reply = one(&got, "CMD_GET_COMPLG_LIST");
    assert_eq!(
        (reply.num("rqid"), reply.text("result")),
        (Some(4), Some("NOERR"))
    );
    assert_eq!(reply.num("compe_num"), Some(0));
}

#[test]
fn entering_and_leaving_are_answered() {
    let mut net = Net::new();
    let a = ConnId(51_001);
    net.connect(a, 51_101, "alice");
    net.send(a, request("CMD_REQWATCH_COMPLG_PLAYERNUM", 3));
    let got = net.take(a);
    assert!(one(&got, "CMD_REQWATCH_COMPLG_PLAYERNUM")
        .num("player_num")
        .is_some());
    let mut join = request("CMD_JOIN_COMPLG", 4);
    join.set_num("compe_id", 1).set_text("is_entry", "YES");
    net.send(a, join);
    let got = net.take(a);
    assert_eq!(one(&got, "CMD_JOIN_COMPLG").num("rqid"), Some(4));
    net.send(a, request("CMD_LEAVE_COMPLG", 5));
    assert_eq!(one(&net.take(a), "CMD_LEAVE_COMPLG").num("rqid"), Some(5));
    net.send(a, request("CMD_LEAVE_COMPLG_MODE", 6));
    assert_eq!(
        one(&net.take(a), "CMD_LEAVE_COMPLG_MODE").text("result"),
        Some("NOERR")
    );
}
