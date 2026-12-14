//! PES 2014's world pushes, block watches and relay quality list through a
//! real World, along the path the runtime takes.
//!
//! READ: every message is held to the field list of the client's own decoder
//! by `pes2014_net`. INFERRED: which World message causes each push, from PES
//! 2013's table of follow-ups (`docs/pes2013-in-match.md`).

mod pes2014_net;

use pes2014_net::*;
use pes_era_keyvalue::pes2014_pushes::PUSHES;
use pes_proto::KvMessage;
use pes_world::command::{MatchEndReason, Message, NoticeChannel};
use pes_world::competition::CompetitionUpdate;
use pes_world::ids::ProfileId;
use pes_world::model::Side;
use pes_world::{Command, ConnId};

fn room_with_two(base: u64) -> (Net, ConnId, ConnId, ConnId, i64, i64) {
    let (mut net, [a, b, c], [pid_a, pid_b, _]) = three(base);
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
    for conn in [a, b, c] {
        net.take(conn);
    }
    (net, a, b, c, pid_a, pid_b)
}

fn play(net: &mut Net, a: ConnId, b: ConnId, pid_a: i64, pid_b: i64) {
    let entry = |pid: i64, side: &str| {
        let mut e = KvMessage::new();
        e.set_num("pid", pid)
            .set_text("side", side)
            .set_text("sideLeader", "NO");
        e
    };
    net.send(a, request("CMD_SET_GAMEMEMBER", 32));
    let mut env = request("CMD_SET_GAMEMEMBERENV", 40);
    env.set_num("list_num", 2)
        .set_list("envlist", vec![entry(pid_a, "HOME"), entry(pid_b, "AWAY")]);
    net.send(a, env);
    let mut team = request("CMD_SET_GAMETEAM", 41);
    team.set_num("home_team_id", 174)
        .set_num("away_team_id", 175);
    net.send(a, team);
    let mut phase = request("CMD_CHANGE_GAMEPHASE", 42);
    phase.set_text("phase", "1ST").set_num("gtimer", 0);
    net.send(a, phase);
    for conn in [a, b] {
        net.take(conn);
    }
}

#[test]
fn the_block_watch_counts_the_players_and_follows_arrivals_and_departures() {
    let (mut net, [a, _, _], [pid_a, _, _]) = three(60_000);
    let mut watch = request("CMD_REQWATCH_BLOCK", 6);
    watch.set_num("pid", pid_a).set_num("block_id", 1);
    net.send(a, watch);
    let got = net.take(a);
    let reply = one(&got, "CMD_REQWATCH_BLOCK");
    assert_eq!(reply.num("rqid"), Some(6));
    assert_eq!(reply.text("result"), Some("NOERR"));
    let block = reply.record("block").expect("block");
    assert_eq!(block.num("block_id"), Some(1));
    assert_eq!(block.num("block_user_count"), Some(3));
    assert!(
        named(&got, "CMD_GET_LOBBYLIST").is_empty(),
        "the lobby list was not asked for: {got:?}"
    );

    // A fourth player arrives in the lobby, then leaves it.
    let d = ConnId(60_004);
    net.connect(d, 60_104, "dave");
    let mut join = request("CMD_JOIN_LOBBY", 20);
    join.set_num("lobby_id", 1);
    net.send(d, join);
    let got = net.take(a);
    let update = one(&got, "CMD_REQWATCH_BLOCK");
    assert_eq!(
        update
            .record("block")
            .and_then(|b| b.num("block_user_count")),
        Some(4)
    );
    net.send(d, request("CMD_LEAVE_LOBBY", 21));
    let got = net.take(a);
    assert_eq!(
        one(&got, "CMD_REQWATCH_BLOCK")
            .record("block")
            .and_then(|b| b.num("block_user_count")),
        Some(3)
    );
}

#[test]
fn the_block_match_list_holds_the_matches_under_way() {
    let (mut net, a, b, c, pid_a, pid_b) = room_with_two(61_000);
    let mut ask = request("CMD_REQWATCHL_BLOCK_MATCH_LIST", 7);
    ask.set_num("pid", 1).set_num("room_id", 0);
    net.send(c, ask.clone());
    let got = net.take(c);
    let empty = one(&got, "CMD_REQWATCHL_BLOCK_MATCH_LIST");
    assert_eq!(empty.num("rqid"), Some(7));
    assert_eq!(empty.num("list_num"), Some(0));
    assert!(named(&got, "CMD_REQWATCHL_ROOMLIST").is_empty(), "{got:?}");

    play(&mut net, a, b, pid_a, pid_b);
    let mut goal = request("CMD_ADD_SCORE", 43);
    goal.set_text("goal_side", "HOME")
        .set_num("goal_player_pid", pid_a)
        .set_text("goal_player_side", "HOME")
        .set_num("gtimer", 600);
    net.send(a, goal);
    net.take(c);
    net.send(c, ask);
    let got = net.take(c);
    let list = one(&got, "CMD_REQWATCHL_BLOCK_MATCH_LIST");
    assert_eq!(list.num("list_num"), Some(1));
    assert_eq!(list.text("list_key_name"), Some("room_id"));
    let entry = &list.list("list_data").expect("list_data")[0];
    assert_eq!(entry.text("room_name"), Some("r"));
    assert_eq!(entry.text("game_phase"), Some("1ST"));
    let home = entry.record("home").expect("home");
    assert_eq!(home.num("pid"), Some(pid_a));
    assert_eq!(home.text("name"), Some("alice"));
    assert_eq!(home.num("team_id"), Some(174));
    assert_eq!(
        home.list("score").expect("score")[0].num("score_1st"),
        Some(1)
    );
    let away = entry.record("away").expect("away");
    assert_eq!(
        (away.num("pid"), away.num("team_id")),
        (Some(pid_b), Some(175))
    );
}

#[test]
fn the_relay_quality_list_is_empty_with_its_thresholds() {
    let (mut net, [a, _, _], [pid_a, _, _]) = three(62_000);
    let mut ask = request("CMD_GET_GAMERELAY_QUALITYCHECKLIST", 8);
    ask.set_num("pid", pid_a);
    net.send(a, ask);
    let got = net.take(a);
    let reply = one(&got, "CMD_GET_GAMERELAY_QUALITYCHECKLIST");
    assert_eq!(reply.num("rqid"), Some(8));
    assert_eq!(reply.num("quality_check_data_num"), Some(0));
    assert!(reply.get("quality_check_data_list").is_some());
    assert!(reply.num("quality_threshold_1").is_some());
    assert!(reply.num("quality_threshold_2").is_some());
}

#[test]
fn a_side_left_without_players_is_told_before_the_result() {
    let (mut net, a, b, _, pid_a, pid_b) = room_with_two(63_000);
    play(&mut net, a, b, pid_a, pid_b);
    let mut end = request("CMD_SET_INJURYGAMEEND", 50);
    end.set_text("side", "AWAY").set_num("gtimer", 100);
    net.send(a, end);
    for conn in [a, b] {
        let got = net.take(conn);
        let at = |name: &str| got.iter().position(|m| m.command() == Some(name));
        let notice = at("CMD_WATCH_INJURYGAMEEND").expect("the notice");
        assert!(notice < at("CMD_WATCH_GAMEADDPOINT").expect("the result"));
        assert_eq!(got[notice].text("win_side"), Some("AWAY"));
    }
}

#[test]
fn an_abnormal_end_is_told_before_the_result() {
    let (mut net, a, b, _, pid_a, pid_b) = room_with_two(64_000);
    play(&mut net, a, b, pid_a, pid_b);
    let mut end = request("CMD_SEND_ABNORMALEND", 51);
    end.set_text("reason", "UNKNOWN");
    net.send(b, end);
    let got = net.take(a);
    assert_eq!(
        one(&got, "CMD_WATCH_ABNORMALEND").text("reason"),
        Some("UNKNOWN")
    );
    one(&got, "CMD_WATCH_GAMEADDPOINT");
}

#[test]
fn the_player_left_in_a_match_is_told_it_is_forfeited_before_the_result() {
    let (mut net, a, b, _, pid_a, pid_b) = room_with_two(65_000);
    play(&mut net, a, b, pid_a, pid_b);
    net.apply(Command::Disconnected { conn: b });
    let got = net.take(a);
    let at = |name: &str| got.iter().position(|m| m.command() == Some(name));
    assert!(
        at("CMD_WATCH_FORFEITEDGAMEEND").expect("the notice")
            < at("CMD_WATCH_GAMEADDPOINT").expect("the result")
    );
}

#[test]
fn the_world_messages_that_have_no_request_are_rendered() {
    let (mut net, a, b, _, pid_a, pid_b) = room_with_two(66_000);
    net.push(
        a,
        &Message::NoticeReceived {
            from: ProfileId(pid_b as i32),
            data: "1,2".into(),
            channel: NoticeChannel::System,
        },
    );
    net.push(
        a,
        &Message::NoticeReceived {
            from: ProfileId(pid_b as i32),
            data: "1,2".into(),
            channel: NoticeChannel::Room,
        },
    );
    net.push(a, &Message::MatchCheckVerdict { ok: true });
    net.push(a, &Message::OpponentGaveUp);
    let own_goal = Message::MatchResult {
        room: pes_world::ids::RoomId(1),
        winner: None,
        reason: MatchEndReason::OwnGoal,
        score: pes_world::model::Score::default(),
        home: Some(ProfileId(pid_a as i32)),
        away: Some(ProfileId(pid_b as i32)),
        lines: Vec::new(),
        session: None,
    };
    net.push(a, &own_goal);
    let got = net.take(a);
    for name in [
        "CMD_WATCH_SYSTEM_NOTICE",
        "CMD_WATCH_NOTICE",
        "CMD_WATCH_GAMERELAY_CHECK_RES",
        "CMD_WATCH_GIVEUP",
        "CMD_WATCH_OWNGOALGAMEEND",
        "CMD_WATCH_GAMEADDPOINT",
    ] {
        assert_eq!(named(&got, name).len(), 1, "{name} in {got:?}");
    }
    let _ = b;
}

#[test]
fn a_competition_pushes_its_rounds_in_the_2014_field_lists() {
    let (mut net, a, _, _, pid_a, _) = room_with_two(67_000);
    let compe = 1;
    net.push(
        a,
        &Message::Competition(CompetitionUpdate::RoundStarting { compe, round: 1 }),
    );
    let got = net.take(a);
    let start = one(&got, "CMD_WATCH_COMPLG_MATCH_START");
    assert_eq!(start.text("is_match_start"), Some("YES"));
    assert_eq!(start.num("time_limit"), Some(0));
    let wait = one(&got, "CMD_WATCH_COMPLG_MATCH_START_TIME");
    assert_eq!(wait.text("is_waiting_time"), Some("NO"));

    net.push(
        a,
        &Message::Competition(CompetitionUpdate::MatchEnded {
            compe,
            winner: ProfileId(pid_a as i32),
            draw: false,
            pk: true,
        }),
    );
    let got = net.take(a);
    let ended = one(&got, "CMD_WATCH_COMPLG_END_MATCH");
    assert_eq!(ended.num("win_pid"), Some(pid_a));
    assert_eq!(
        (ended.text("is_pk"), ended.text("is_draw")),
        (Some("YES"), Some("NO"))
    );

    net.push(
        a,
        &Message::Competition(CompetitionUpdate::QualifyingEnded {
            compe,
            qualified: true,
        }),
    );
    let got = net.take(a);
    assert_eq!(
        one(&got, "CMD_WATCH_COMPLG_END_PRE").text("is_pre_end"),
        Some("YES")
    );
    let end = one(&got, "CMD_WATCH_COMPLG_END");
    assert_eq!(end.text("end_kind"), Some("FINAL_ADVANCEMENT"));
    assert_eq!(end.text("is_disqualified"), Some("NO"));

    net.push(
        a,
        &Message::Competition(CompetitionUpdate::Ended { compe, won: true }),
    );
    let got = net.take(a);
    assert_eq!(
        one(&got, "CMD_WATCH_COMPLG_END").text("end_kind"),
        Some("END_PLAYOFF")
    );
}

/// Every push the table names happens in a run through the real path, so the
/// gap report cannot name one that is never sent.
#[test]
fn every_listed_push_is_sent() {
    let (mut net, a, b, _, pid_a, pid_b) = room_with_two(68_000);
    let mut chat = request("CMD_SEND_TEXTCHAT", 33);
    chat.set_text("statement", "hi").set_text("channel", "ROOM");
    net.send(a, chat);
    let mut env = request("CMD_SET_GAMEENV", 34);
    let mut ge = KvMessage::new();
    ge.set_text("gametime", "5MINUTES");
    env.set_record("game_env", ge);
    net.send(a, env);
    let mut entry = request("CMD_ENTRY_GAME", 35);
    entry.set_text("entry", "TRUE").set_text("side", "AWAY");
    net.send(b, entry);
    play(&mut net, a, b, pid_a, pid_b);
    let mut give_up = request("CMD_SEND_GIVEUP", 45);
    give_up.set_num("pid", pid_b);
    net.send(b, give_up);
    net.push(a, &Message::MatchCheckVerdict { ok: true });
    net.push(
        a,
        &Message::NoticeReceived {
            from: ProfileId(pid_b as i32),
            data: "1".into(),
            channel: NoticeChannel::Room,
        },
    );
    net.push(
        a,
        &Message::NoticeReceived {
            from: ProfileId(pid_b as i32),
            data: "1".into(),
            channel: NoticeChannel::System,
        },
    );
    let result = |reason| Message::MatchResult {
        room: pes_world::ids::RoomId(1),
        winner: None,
        reason,
        score: pes_world::model::Score::default(),
        home: Some(ProfileId(pid_a as i32)),
        away: Some(ProfileId(pid_b as i32)),
        lines: Vec::new(),
        session: None,
    };
    for reason in [
        MatchEndReason::OwnGoal,
        MatchEndReason::Abnormal,
        MatchEndReason::Forfeited,
        MatchEndReason::Injury { winner: Side::Home },
    ] {
        net.push(a, &result(reason));
    }
    for update in [
        CompetitionUpdate::RoundStarting { compe: 1, round: 1 },
        CompetitionUpdate::MatchEnded {
            compe: 1,
            winner: ProfileId(pid_a as i32),
            draw: false,
            pk: false,
        },
        CompetitionUpdate::QualifyingEnded {
            compe: 1,
            qualified: true,
        },
    ] {
        net.push(a, &Message::Competition(update));
    }
    let seen: std::collections::BTreeSet<&str> =
        net.seen.iter().filter_map(|m| m.command()).collect();
    let missing: Vec<&str> = PUSHES
        .iter()
        .map(|(c, _)| *c)
        .filter(|c| !seen.contains(c))
        .collect();
    assert!(missing.is_empty(), "never sent: {missing:?}");
}
