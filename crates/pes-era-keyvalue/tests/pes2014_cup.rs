//! PES 2014's Competition > Online cup through the chain a PES 2014 listener
//! serves and a real World: two players enter a cup, name their teams, search
//! with `matching_type="COMPE"` ("To Next Match"), play to full time, and the
//! cup's own views carry the match.

mod pes2014_net;

use pes2014_net::*;
use pes_proto::KvMessage;
use pes_world::ConnId;

const COMPE: i64 = 140;

fn team(net: &mut Net, conn: ConnId) {
    let member = |id: i64| {
        let mut e = KvMessage::new();
        e.set_num("gameplayer_id", id).set_num("uniform_number", 1);
        e
    };
    let mut set = request("CMD_SET_COMPLG_TEAM", 20);
    set.set_num("team_id", 101).set_text("team_name", "");
    set.set_num("member_num", 2);
    set.set_list("member", vec![member(1001), member(1002)]);
    net.send(conn, set);
    net.take(conn);
}

#[test]
fn a_cup_search_is_credited_and_carried_by_my_results_and_standings() {
    pes_era_keyvalue::pes2013_compe::configure(vec![pes_era_keyvalue::pes2013_compe::Offer {
        compe: COMPE as u32,
        name: "Test Cup",
        capacity: 2,
        window: Some((0, i64::MAX / 2)),
    }]);
    let mut net = Net::new();
    let (a, b) = (ConnId(61_001), ConnId(61_002));
    let (pa, pb) = (61_101, 61_102);
    net.connect(a, pa, "alice");
    net.connect(b, pb, "bob");
    for conn in [a, b] {
        let mut join = request("CMD_JOIN_COMPLG", 10);
        join.set_num("compe_id", COMPE).set_text("is_entry", "YES");
        net.send(conn, join);
        let got = net.take(conn);
        assert_eq!(one(&got, "CMD_JOIN_COMPLG").text("result"), Some("NOERR"));
        team(&mut net, conn);
    }

    net.send(a, request("CMD_GET_COMPLG_MYRESULTS", 30));
    let got = net.take(a);
    assert_eq!(
        one(&got, "CMD_GET_COMPLG_MYRESULTS").num("match_result_num"),
        Some(0)
    );

    // "To Next Match": both search with the cup's type; the World pairs them.
    for (conn, pid, rqid) in [(a, pa, 40), (b, pb, 41)] {
        let mut search = request("CMD_START_MATCHING", rqid);
        search
            .set_num("pid", pid)
            .set_text("matching_type", "COMPE")
            .set_text("game_time", "GT05");
        net.send(conn, search);
    }
    for (conn, pid, vs) in [(a, pa, pb), (b, pb, pa)] {
        let mut check = request("CMD_SEND_MATCHING_CHECK_RES", 50);
        check
            .set_num("pid", pid)
            .set_text("is_passed", "YES")
            .set_num("vs_pid", vs);
        net.send(conn, check);
    }
    net.take(a);
    net.take(b);

    // The reports a played match sends (OBSERVED order): sides, first half,
    // one goal for home, full time.
    let entry = |pid: i64, side: &str| {
        let mut e = KvMessage::new();
        e.set_text("sideLeader", "YES")
            .set_text("side", side)
            .set_num("pid", pid);
        e
    };
    let mut env = request("CMD_SET_GAMEMEMBERENV", 60);
    env.set_list("envlist", vec![entry(pa, "HOME"), entry(pb, "AWAY")]);
    env.set_num("list_num", 2);
    net.send(a, env);
    for (command, rqid, key, value) in [
        ("CMD_CHANGE_GAMEPHASE", 61, "phase", "1ST"),
        ("CMD_ADD_SCORE", 62, "goal_side", "HOME"),
        ("CMD_CHANGE_GAMEPHASE", 63, "phase", "END"),
    ] {
        let mut m = request(command, rqid);
        m.set_text(key, value);
        net.send(a, m);
    }
    net.take(a);
    net.take(b);

    // My Results carries the match, npid and score as documents.
    net.send(a, request("CMD_GET_COMPLG_MYRESULTS", 70));
    let got = net.take(a);
    let mine = one(&got, "CMD_GET_COMPLG_MYRESULTS");
    assert_eq!(mine.num("match_result_num"), Some(1), "{mine:?}");
    let game = &mine.list("match_result_list").expect("a list")[0];
    for side in ["home", "away"] {
        let s = game.record(side).expect("a side document");
        assert!(s.record("npid").is_some(), "{side} npid: {s:?}");
        assert!(s.record("score").is_some(), "{side} score: {s:?}");
    }
    assert_eq!(
        game.record("home").and_then(|h| h.num("pid")),
        Some(pa),
        "{game:?}"
    );

    // The standings list both players, the winner with the win.
    let mut ask = request("CMD_GET_COMPLG_PRE_RESULTS", 80);
    ask.set_num("compe_id", COMPE)
        .set_num("start_rank", 1)
        .set_num("get_count", 10)
        .set_num("get_pid", 0)
        .set_num("get_cl_pid", 0);
    net.send(b, ask);
    let got = net.take(b);
    let table = one(&got, "CMD_GET_COMPLG_PRE_RESULTS");
    let rows = table.list("rank_list").expect("a table");
    assert_eq!(rows.len(), 2, "{table:?}");
    let winner = rows
        .iter()
        .find(|r| r.num("pid") == Some(pa))
        .expect("alice is listed");
    assert_eq!(winner.num("win_count"), Some(1), "{winner:?}");
}
