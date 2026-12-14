//! PES 2014's Quick Match ("quick", the Match menu's entry): the options screen,
//! the search, the pairing and the cancel, through a real World and the
//! matching queue.
//!
//! READ: the field lists of `CMD_START_MATCHING`, `CMD_WATCH_MATCHING`,
//! `CMD_GET_QUICKMATCHOPTION` and the others come from the client's codecs.
//! INFERRED: the pairing's values are PES 2017's (the two decoders share the
//! member record's names).

mod pes2014_net;

use pes2014_net::*;
use pes_world::ConnId;

fn search(net: &mut Net, conn: ConnId, pid: i64, rqid: i64) {
    let mut start = request("CMD_START_MATCHING", rqid);
    start
        .set_num("pid", pid)
        .set_text("matching_type", "QUICK")
        .set_num("game_time", 5);
    net.send(conn, start);
}

#[test]
fn two_searching_players_are_both_told_the_pairing() {
    let mut net = Net::new();
    let (a, b) = (ConnId(40_001), ConnId(40_002));
    net.connect(a, 40_101, "alice");
    net.connect(b, 40_102, "bob");
    search(&mut net, a, 40_101, 3);
    let got = net.take(a);
    let started = one(&got, "CMD_START_MATCHING");
    assert_eq!(
        (started.num("rqid"), started.text("result")),
        (Some(3), Some("NOERR"))
    );
    // The search is registered with a SEARCHING push (the client sends its
    // cancel only once it has one) and nothing else: nobody to pair with yet.
    let pushes = named(&got, "CMD_WATCH_MATCHING");
    assert!(
        pushes
            .iter()
            .all(|m| m.text("matching_state") == Some("SEARCHING")),
        "nobody to pair with yet"
    );
    // READ: the search tolerances are a record of three numbers.
    let tolerances = started.record("try_info").expect("try_info");
    assert_eq!(tolerances.num("try_count"), Some(3));
    assert!(tolerances.num("ping").is_some_and(|n| n > 0));
    assert!(tolerances.num("ping_add").is_some_and(|n| n > 0));
    search(&mut net, b, 40_102, 4);
    for conn in [a, b] {
        let got = net.take(conn);
        let paired = named(&got, "CMD_WATCH_MATCHING")
            .into_iter()
            .find(|m| m.text("matching_state") == Some("FOUND"))
            .expect("the pairing push");
        assert_eq!(paired.num("player_num"), Some(2));
        let members = paired.list("member").expect("member");
        let pids: Vec<i64> = members.iter().filter_map(|m| m.num("pid")).collect();
        assert_eq!(pids, vec![40_101, 40_102]);
        // This client reads a member's name as text.
        assert_eq!(members[0].text("pname"), Some("alice"));
        assert_eq!(members[0].text("is_owner"), Some("YES"));
        assert_eq!(members[1].text("is_owner"), Some("NO"));
        // 2017's per-member extras are not this decoder's.
        assert!(members[0].get("hometown_info").is_none());
    }
}

#[test]
fn the_connection_check_is_answered_with_the_finish_push() {
    let mut net = Net::new();
    let (a, b) = (ConnId(43_001), ConnId(43_002));
    net.connect(a, 43_101, "alice");
    net.connect(b, 43_102, "bob");
    search(&mut net, a, 43_101, 3);
    search(&mut net, b, 43_102, 4);
    net.take(a);
    net.take(b);
    for (conn, pid, vs) in [(a, 43_101, 43_102), (b, 43_102, 43_101)] {
        let mut check = request("CMD_SEND_MATCHING_CHECK_RES", 6);
        check
            .set_num("pid", pid)
            .set_text("is_passed", "YES")
            .set_num("vs_pid", vs);
        net.send(conn, check);
        let got = net.take(conn);
        assert_eq!(
            one(&got, "CMD_SEND_MATCHING_CHECK_RES").text("result"),
            Some("NOERR")
        );
        let finish = one(&got, "CMD_WATCH_MATCHING");
        assert_eq!(finish.text("matching_state"), Some("FINISH"));
        let members = finish.list("member").expect("member");
        let pids: Vec<i64> = members.iter().filter_map(|m| m.num("pid")).collect();
        assert_eq!(pids, vec![43_101, 43_102]);
    }
}

#[test]
fn a_search_can_be_cancelled() {
    let mut net = Net::new();
    let (a, b) = (ConnId(41_001), ConnId(41_002));
    net.connect(a, 41_101, "alice");
    net.connect(b, 41_102, "bob");
    search(&mut net, a, 41_101, 3);
    let mut cancel = request("CMD_CANCEL_MATCHING", 4);
    cancel.set_num("pid", 41_101);
    net.send(a, cancel);
    let got = net.take(a);
    assert_eq!(
        one(&got, "CMD_CANCEL_MATCHING").text("result"),
        Some("NOERR")
    );
    search(&mut net, b, 41_102, 5);
    let got = net.take(b);
    assert!(
        named(&got, "CMD_WATCH_MATCHING")
            .iter()
            .all(|m| m.text("matching_state") == Some("SEARCHING")),
        "bob was paired with a player who had left: {got:?}"
    );
}

#[test]
fn the_options_are_kept_and_read_back_as_the_client_sent_them() {
    let mut net = Net::new();
    let a = ConnId(42_001);
    net.connect(a, 42_101, "alice");
    let mut ask = request("CMD_GET_QUICKMATCHOPTION", 3);
    ask.set_num("pid", 42_101);
    net.send(a, ask.clone());
    let got = net.take(a);
    let none = one(&got, "CMD_GET_QUICKMATCHOPTION");
    assert_eq!(none.text("result"), Some("NOERR"));
    assert!(
        none.get("rating_level").is_none(),
        "nothing saved, nothing invented"
    );
    let mut save = request("CMD_SET_QUICKMATCHOPTION", 4);
    save.set_num("pid", 42_101)
        .set_text("is_pass_level", "1")
        .set_text("rating_level", "2")
        .set_text("team_class", "3")
        .set_text("is_league", "0")
        .set_text("is_team_power_lv", "1");
    net.send(a, save);
    net.take(a);
    net.send(a, ask);
    let got = net.take(a);
    let kept = one(&got, "CMD_GET_QUICKMATCHOPTION");
    assert_eq!(kept.text("rating_level"), Some("2"));
    assert_eq!(kept.text("team_class"), Some("3"));
}

#[test]
fn a_player_may_refuse_and_be_refused() {
    let (mut net, [a, _, _], [_, pid_b, _]) = three(43_000);
    let mut reject = request("CMD_SET_MATCHREJECTPID", 3);
    reject.set_num("pid", pid_b).set_text("is_reject", "YES");
    net.send(a, reject);
    assert_eq!(
        one(&net.take(a), "CMD_SET_MATCHREJECTPID").text("result"),
        Some("NOERR")
    );
    net.send(a, request("CMD_GET_MATCHREJECTLIST", 4));
    let got = net.take(a);
    let list = one(&got, "CMD_GET_MATCHREJECTLIST");
    assert_eq!(list.num("reject_list_num"), Some(1));
}
