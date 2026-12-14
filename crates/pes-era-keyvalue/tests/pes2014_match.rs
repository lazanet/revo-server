//! PES 2014's room match: the owner starts it, both players enter, the host
//! reports the play, and the server owes both players the result and the match
//! list afterwards.
//!
//! READ: every request and reply field list is the client's own codec
//! (`corpus/pes2014/reference/command-schema.txt`), enforced by `pes2014_net`.
//! INFERRED: the result push is PES 2013's (the two decoders read the same
//! player-line fields), and what a report means is PES 2013's reading of the
//! same command (`docs/pes2013-in-match.md`).

mod pes2014_net;

use pes2014_net::*;
use pes_proto::KvMessage;
use pes_world::ConnId;

fn room_with_two(base: u64) -> (Net, ConnId, ConnId, i64, i64, i64) {
    let (mut net, [a, b, _], [pid_a, pid_b, _]) = three(base);
    let mut create = request("CMD_CREATEJOIN_ROOM", 30);
    create
        .set_text("name", "r")
        .set_text("password", "")
        .set_num("max_players", 2);
    net.send(a, create);
    let room = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .expect("room_id");
    let mut join = request("CMD_JOIN_ROOM_NTL", 31);
    join.set_num("room_id", room).set_text("password", "");
    net.send(b, join);
    net.take(a);
    net.take(b);
    (net, a, b, room, pid_a, pid_b)
}

fn envlist(pid_a: i64, pid_b: i64) -> KvMessage {
    let entry = |pid: i64, side: &str| {
        let mut e = KvMessage::new();
        e.set_num("pid", pid)
            .set_text("side", side)
            .set_text("sideLeader", "NO");
        e
    };
    let mut env = request("CMD_SET_GAMEMEMBERENV", 40);
    env.set_num("list_num", 2)
        .set_list("envlist", vec![entry(pid_a, "HOME"), entry(pid_b, "AWAY")]);
    env
}

#[test]
fn the_owner_starting_moves_every_member_to_setup() {
    let (mut net, a, b, _, _, _) = room_with_two(30_000);
    net.send(a, request("CMD_SET_GAMEMEMBER", 32));
    for conn in [a, b] {
        let got = net.take(conn);
        let state = one(&got, "CMD_WATCH_ROOMSTATE");
        assert_eq!(
            (state.text("event"), state.text("state")),
            (Some("StateChanged"), Some("SETENV")),
            "{conn:?}"
        );
    }
    // Only the owner starts a room.
    net.send(b, request("CMD_SET_GAMEMEMBER", 33));
    assert!(named(&net.take(a), "CMD_WATCH_ROOMSTATE").is_empty());
}

#[test]
fn entering_the_match_is_answered_and_told_to_the_room() {
    let (mut net, a, b, _, _, pid_b) = room_with_two(31_000);
    let mut entry = request("CMD_ENTRY_GAME", 50);
    entry.set_text("entry", "TRUE").set_text("side", "AWAY");
    net.send(b, entry);
    let got = net.take(b);
    let entered = one(&got, "CMD_ENTRY_GAME");
    assert_eq!(entered.num("rqid"), Some(50));
    assert_eq!(entered.text("entryflag"), Some("TRUE"));
    assert_eq!(entered.num("gameNum"), Some(0));
    let got = net.take(a);
    let watch = one(&got, "CMD_WATCH_ENTRY_GAME");
    assert_eq!(watch.num("entry_count"), Some(1));
    assert_eq!(watch.list("entrygame").unwrap()[0].num("pid"), Some(pid_b));
    let mut ask = request("CMD_GET_ENTRY_GAME", 51);
    ask.set_num("pid", pid_b);
    net.send(a, ask);
    let got = net.take(a);
    assert_eq!(one(&got, "CMD_GET_ENTRY_GAME").num("entry_count"), Some(1));
}

#[test]
fn a_played_match_is_reported_and_both_players_get_the_result() {
    let (mut net, a, b, _, pid_a, pid_b) = room_with_two(32_000);
    net.send(a, request("CMD_SET_GAMEMEMBER", 32));
    net.take(a);
    net.take(b);
    net.send(a, envlist(pid_a, pid_b));
    let mut team = request("CMD_SET_GAMETEAM", 41);
    team.set_num("home_team_id", 174)
        .set_num("away_team_id", 175);
    net.send(a, team);
    let phase = |net: &mut Net, p: &str, rqid: i64| {
        let mut m = request("CMD_CHANGE_GAMEPHASE", rqid);
        m.set_text("phase", p).set_num("gtimer", 0);
        net.send(a, m);
    };
    phase(&mut net, "1ST", 42);
    let mut goal = request("CMD_ADD_SCORE", 43);
    goal.set_text("goal_side", "HOME")
        .set_num("goal_player_pid", pid_a)
        .set_text("goal_player_side", "HOME")
        .set_num("gtimer", 600);
    net.send(a, goal);
    phase(&mut net, "END", 44);
    for (conn, who) in [(a, "home"), (b, "away")] {
        let got = net.take(conn);
        // Each report is acknowledged on its own request.
        let result = one(&got, "CMD_WATCH_GAMEADDPOINT");
        assert_eq!(result.text("result"), Some("NOERR"), "{who}");
        assert_eq!(result.text("winner_side"), Some("WINNER_HOME"), "{who}");
        assert_eq!(result.text("gameend_reason"), Some("NORMAL_END"), "{who}");
        assert_eq!(result.num("player_count"), Some(2), "{who}");
        let lines = result.list("player_list").expect("player_list");
        let pids: Vec<i64> = lines.iter().filter_map(|l| l.num("pid")).collect();
        assert_eq!(pids, vec![pid_a, pid_b], "{who}");
        // A friendly room's match is not rated, so the lines carry the pid and
        // nothing else: the results screen looks the player up there, and a
        // missing line is a crash in the 2013 client (the same parser).
        assert!(lines.iter().all(|l| l.get("rating").is_none()));
    }
}

#[test]
fn a_player_giving_up_ends_the_match_for_the_other() {
    let (mut net, a, b, _, pid_a, pid_b) = room_with_two(33_000);
    net.send(a, request("CMD_SET_GAMEMEMBER", 32));
    net.take(a);
    net.take(b);
    net.send(a, envlist(pid_a, pid_b));
    let mut give_up = request("CMD_SEND_GIVEUP", 45);
    give_up.set_num("pid", pid_b);
    net.send(b, give_up);
    let got = net.take(a);
    assert_eq!(named(&got, "CMD_WATCH_GIVEUP").len(), 1, "{got:?}");
    let result = one(&got, "CMD_WATCH_GAMEADDPOINT");
    assert_eq!(result.text("gameend_reason"), Some("GIVEUP"));
    assert_eq!(result.text("winner_side"), Some("WINNER_HOME"));
}

#[test]
fn the_match_list_and_results_are_asked_for_by_pid() {
    let (mut net, a, _, _, pid_a, _) = room_with_two(34_000);
    let mut ask = request("CMD_GET_GAMERESULTS", 60);
    ask.set_num("pid", pid_a).set_text("game_res_type", "ALL");
    net.send(a, ask);
    let got = net.take(a);
    let list = one(&got, "CMD_GET_GAMERESULTS");
    assert_eq!(list.num("rlist_num"), Some(0));
    assert_eq!(list.num("rqid"), Some(60));
}

#[test]
fn match_ids_and_peer_addresses_are_answered() {
    let (mut net, a, b, _, pid_a, _) = room_with_two(35_000);
    net.send(a, request("CMD_GET_MATCHID", 70));
    let got = net.take(a);
    assert!(one(&got, "CMD_GET_MATCHID").text("match_id").is_some());
    let mut mine = request("CMD_SEND_IPANDPORT_NTL", 71);
    mine.set_num("ntl_nat_type", 1);
    net.send(a, mine);
    assert_eq!(
        one(&net.take(a), "CMD_SEND_IPANDPORT_NTL").text("result"),
        Some("NOERR")
    );
    let mut ask = request("CMD_GET_IPANDPORT_NTL", 72);
    ask.set_num("pid", pid_a);
    net.send(b, ask);
    let got = net.take(b);
    assert_eq!(one(&got, "CMD_GET_IPANDPORT_NTL").num("rqid"), Some(72));
}
