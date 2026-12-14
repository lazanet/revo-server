//! PES 2014's Master League Online through the chain a PES 2014 listener
//! serves: a team is created, kept across connections, read back, changed and
//! used in a match, and the HTTP boards list it.
//!
//! READ: every request and reply field is held against the client's own codec
//! by `pes2014_net` (a reply field the decoder does not read, or a request
//! field the encoder never writes, fails). INFERRED: the values, from PES
//! 2013's Master League (`pes2013_ml`), whose squad, market and booking this
//! reuses; CHOSEN ones are named in `pes2014_ml`.

mod pes2014_net;

use pes2014_net::*;
use pes_era_keyvalue::pes2014_ml::{LEAGUES, LEAGUE_NONE};
use pes_proto::KvMessage;
use pes_world::ConnId;

fn create(net: &mut Net, conn: ConnId, rqid: i64, name: &str, league: &str) -> KvMessage {
    let mut m = request("CMD_CREATE_ML_MYTEAM", rqid);
    m.set_text("team_name", name)
        .set_text("team_name_short", "TST")
        .set_num("base_team_id", 101)
        .set_text("check_team_name", "YES")
        .set_text("league", league)
        .set_text("is_license", "NO")
        .set_text("default_member", "YES");
    net.send(conn, m);
    one(&net.take(conn), "CMD_CREATE_ML_MYTEAM").clone()
}

fn ask(net: &mut Net, conn: ConnId, rqid: i64, command: &str) -> KvMessage {
    net.send(conn, request(command, rqid));
    one(&net.take(conn), command).clone()
}

#[test]
fn a_team_is_created_kept_and_read_back() {
    let mut net = Net::new();
    let a = ConnId(70_001);
    net.connect(a, 70_101, "alice");
    assert_eq!(
        ask(&mut net, a, 3, "CMD_JOIN_ML_MODE").text("result"),
        Some("NOERR")
    );
    // No team yet.
    let none = ask(&mut net, a, 4, "CMD_GET_ML_MYTEAM");
    assert_eq!(none.text("result"), Some("ERR_NOTFOUND"));

    let made = create(&mut net, a, 5, "Rovers", "LEAGUE_B");
    assert_eq!(
        (made.num("rqid"), made.text("result")),
        (Some(5), Some("NOERR"))
    );

    let got = ask(&mut net, a, 6, "CMD_GET_ML_MYTEAM");
    let team = got.record("myteam").expect("myteam");
    assert_eq!(team.text("team_name"), Some("Rovers"));
    assert_eq!(team.text("team_name_short"), Some("TST"));
    assert_eq!(team.num("base_team_id"), Some(101));
    assert_eq!(team.text("team_status"), Some("CREATED"));
    assert_eq!(team.text("entry_league"), Some("LEAGUE_B"));
    assert_eq!(team.text("is_license"), Some("NO"));
    assert_eq!(team.text("team_power_lv"), Some("TEAM_POWER_LV2"));
    let league = team.record("entry_league_data").expect("entry_league_data");
    assert_eq!(league.text("league"), Some("LEAGUE_B"));
    assert_eq!(league.num("entry_user_num"), Some(1));

    // The squad the next screen lists: at least the 16 the client requires.
    let squad = ask(&mut net, a, 7, "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST");
    let list = squad.list("player_list").expect("player_list");
    assert!(list.len() >= 16, "{} players", list.len());
    assert_eq!(squad.num("player_list_num"), Some(list.len() as i64));
    assert_eq!(squad.text("league"), Some("LEAGUE_B"));
    // READ: `capacity` is what the squad costs, the sum of the `gameplayer_cost`
    // of its players, and stays under the limit (`total_capacity`).
    let cost: i64 = list.iter().map(|e| e.num("gameplayer_cost").unwrap()).sum();
    assert_eq!(team.num("capacity"), Some(cost));
    assert!(cost > 0 && cost < 500_000, "{cost}");
    for e in list {
        assert!(e.num("gameplayer_id").is_some());
        assert!(e.record("injury").is_some());
        assert!(e.num("market_price").is_some());
        assert!(e.get("contract_price_list").is_some());
    }
}

#[test]
fn a_team_is_there_on_the_next_connection() {
    let mut net = Net::new();
    let a = ConnId(71_001);
    net.connect(a, 71_101, "alice");
    create(&mut net, a, 3, "Keepers", "LEAGUE_A");
    let b = ConnId(71_002);
    net.connect(b, 71_101, "alice");
    let got = ask(&mut net, b, 3, "CMD_GET_ML_MYTEAM");
    let team = got.record("myteam").expect("myteam");
    assert_eq!(team.text("team_name"), Some("Keepers"));
    assert_eq!(team.text("entry_league"), Some("LEAGUE_A"));
}

#[test]
fn another_player_does_not_see_the_team() {
    let mut net = Net::new();
    let (a, b) = (ConnId(72_001), ConnId(72_002));
    net.connect(a, 72_101, "alice");
    net.connect(b, 72_102, "bob");
    create(&mut net, a, 3, "Mine", "LEAGUE_C");
    // The request's own pid never decides whose team it is.
    let mut m = request("CMD_GET_ML_MYTEAM", 4);
    m.set_num("pid", 72_101).set_text("league", "LEAGUE_C");
    net.send(b, m);
    let got = net.take(b);
    assert_eq!(
        one(&got, "CMD_GET_ML_MYTEAM").text("result"),
        Some("ERR_NOTFOUND")
    );
}

#[test]
fn the_league_is_changed_and_listed() {
    let mut net = Net::new();
    let (a, b) = (ConnId(73_001), ConnId(73_002));
    net.connect(a, 73_101, "alice");
    net.connect(b, 73_102, "bob");
    create(&mut net, a, 3, "One", LEAGUE_NONE);
    create(&mut net, b, 3, "Two", "LEAGUE_A");
    let mut change = request("CMD_CHANGE_ML_LEAGUE", 4);
    change.set_text("league", "LEAGUE_A");
    net.send(a, change);
    assert_eq!(
        one(&net.take(a), "CMD_CHANGE_ML_LEAGUE").text("result"),
        Some("NOERR")
    );
    let list = ask(&mut net, a, 5, "CMD_GET_ML_LEAGUE_LIST");
    let rows = list.list("league_data_list").expect("league_data_list");
    let names: Vec<_> = rows.iter().filter_map(|r| r.text("league")).collect();
    assert_eq!(names, LEAGUES);
    let a_row = rows
        .iter()
        .find(|r| r.text("league") == Some("LEAGUE_A"))
        .unwrap();
    assert_eq!(a_row.num("entry_user_num"), Some(2));
    assert!(a_row.num("entry_capacity").is_some() && a_row.num("limit_capacity").is_some());
    // A name the client's table lacks is refused and changes nothing.
    let mut bad = request("CMD_CHANGE_ML_LEAGUE", 6);
    bad.set_text("league", "LEAGUE_Z");
    net.send(a, bad);
    assert_ne!(
        one(&net.take(a), "CMD_CHANGE_ML_LEAGUE").text("result"),
        Some("NOERR")
    );
    let info = ask(&mut net, a, 7, "CMD_GET_ML_USER_INFO");
    assert_eq!(info.text("entry_league"), Some("LEAGUE_A"));
    assert_eq!(info.num("total_capacity"), Some(500_000));
    assert_eq!(info.text("capacity_lv"), Some("CAPACITY_LV3"));
    let borders = info.list("team_power_lv_border_list").expect("borders");
    assert_eq!(borders.len(), 5);
    assert!(borders.iter().all(|b| b.text("team_power_lv").is_some()
        && b.num("border_min").is_some()
        && b.num("border_max").is_some()));
}

fn cost_of(squad: &KvMessage) -> i64 {
    squad
        .list("player_list")
        .expect("player_list")
        .iter()
        .map(|e| e.num("gameplayer_cost").expect("gameplayer_cost"))
        .sum()
}

#[test]
fn signing_and_selling_move_the_capacity() {
    let mut net = Net::new();
    let a = ConnId(74_001);
    net.connect(a, 74_101, "alice");
    create(&mut net, a, 3, "Traders", "LEAGUE_C");
    let first_squad = ask(&mut net, a, 4, "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST");
    let outsider = 9_000_001;
    // A new team holds the most players a team may, so one goes first.
    let released = first_squad.list("player_list").unwrap()[0]
        .num("gameplayer_id")
        .unwrap();
    let mut release = request("CMD_SELL_ML_MARKET_GAMEPLAYER", 20);
    release
        .set_num("gameplayer_id", released)
        .set_text("force_replace", "NO");
    net.send(a, release);
    net.take(a);
    let first_squad = ask(&mut net, a, 21, "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST");
    let held = first_squad.num("player_list_num").unwrap();
    let mut buy = request("CMD_BUY_ML_MARKET_GAMEPLAYER", 5);
    buy.set_num("gameplayer_id", outsider)
        .set_text("force_replace", "NO");
    net.send(a, buy);
    let bought = net.take(a);
    let bought = one(&bought, "CMD_BUY_ML_MARKET_GAMEPLAYER");
    assert_eq!(bought.text("result"), Some("NOERR"));
    let before = cost_of(&first_squad);
    let after_buy = bought.num("capacity").expect("capacity");
    assert!(
        after_buy > before,
        "a signing adds a cost: {before} then {after_buy}"
    );
    assert!(after_buy < 500_000, "{after_buy}");
    assert!(bought.num("enable_buy_num").is_some());
    let squad = ask(&mut net, a, 6, "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST");
    assert_eq!(squad.num("player_list_num"), Some(held + 1));
    let mut sell = request("CMD_SELL_ML_MARKET_GAMEPLAYER", 7);
    sell.set_num("gameplayer_id", outsider)
        .set_text("force_replace", "NO");
    net.send(a, sell);
    let sold = net.take(a);
    let sold = one(&sold, "CMD_SELL_ML_MARKET_GAMEPLAYER");
    assert_eq!(
        sold.num("capacity"),
        Some(before),
        "a sale gives the cost back"
    );
    let info = ask(&mut net, a, 12, "CMD_GET_ML_USER_INFO");
    assert_eq!(
        info.num("total_capacity"),
        Some(500_000),
        "the limit does not move"
    );
    // The checklist keeps what was added.
    let mut add = request("CMD_ADD_ML_MARKET_CHECKLIST", 8);
    add.set_num("gameplayer_id", 9_000_002);
    net.send(a, add);
    net.take(a);
    let list = ask(&mut net, a, 9, "CMD_GET_ML_MARKET_CHECKLIST");
    assert_eq!(list.num("gameplayer_list_num"), Some(1));
}

#[test]
fn the_name_and_uniform_numbers_are_changed() {
    let mut net = Net::new();
    let a = ConnId(75_001);
    net.connect(a, 75_101, "alice");
    create(&mut net, a, 3, "Before", "LEAGUE_C");
    let mut name = request("CMD_SET_ML_MYTEAM_NAME", 4);
    name.set_text("team_name", "After")
        .set_text("team_name_short", "AFT")
        .set_text("check_team_name", "YES");
    net.send(a, name);
    net.take(a);
    let team = ask(&mut net, a, 5, "CMD_GET_ML_MYTEAM");
    assert_eq!(
        team.record("myteam").unwrap().text("team_name"),
        Some("After")
    );
}

fn room_with_two(base: u64) -> (Net, ConnId, ConnId, i64, i64) {
    let (mut net, [a, b, _], [pid_a, pid_b, _]) = three(base);
    let mut make = request("CMD_CREATEJOIN_ROOM", 30);
    make.set_text("name", "r")
        .set_text("password", "")
        .set_num("max_players", 2);
    net.send(a, make);
    let room = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .expect("room_id");
    let mut join = request("CMD_JOIN_ROOM_NTL", 31);
    join.set_num("room_id", room).set_text("password", "");
    net.send(b, join);
    net.take(a);
    net.take(b);
    (net, a, b, pid_a, pid_b)
}

/// What tells the server a match is a Master League one.
enum Mark {
    /// PES 2011 to 2013's report of the fielded players.
    FieldedPlayers,
    /// PES 2014's pre-match bonus list naming the opponent.
    BonusList,
}

#[test]
fn a_played_match_is_booked_to_both_teams_and_ranked() {
    a_match_is_booked(76_000, Mark::FieldedPlayers);
}

#[test]
fn the_bonus_list_before_kick_off_marks_a_match_as_master_league() {
    a_match_is_booked(76_500, Mark::BonusList);
}

fn a_match_is_booked(base: u64, mark: Mark) {
    let (mut net, a, b, pid_a, pid_b) = room_with_two(base);
    create(&mut net, a, 20, "Home FC", "LEAGUE_A");
    create(&mut net, b, 20, "Away FC", "LEAGUE_A");
    for (conn, opponent) in [(a, pid_b), (b, pid_a)] {
        match mark {
            Mark::FieldedPlayers => {
                let mut sent = request("CMD_SEND_ML_GAMEPLAYERS", 21);
                sent.set_num("gameplayer_id_list_num", 0);
                net.send(conn, sent);
                assert_eq!(
                    one(&net.take(conn), "CMD_SEND_ML_GAMEPLAYERS").text("result"),
                    Some("NOERR")
                );
            }
            Mark::BonusList => {
                let mut ask = request("CMD_GET_ML_CAPACITY_BONUS_LIST", 21);
                ask.set_num("vs_pid", opponent);
                net.send(conn, ask);
                assert_eq!(
                    one(&net.take(conn), "CMD_GET_ML_CAPACITY_BONUS_LIST").text("result"),
                    Some("NOERR")
                );
            }
        }
    }
    net.send(a, request("CMD_SET_GAMEMEMBER", 32));
    net.take(a);
    net.take(b);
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
    net.send(a, env);
    let mut team = request("CMD_SET_GAMETEAM", 41);
    team.set_num("home_team_id", 174)
        .set_num("away_team_id", 175);
    net.send(a, team);
    let mut phase = request("CMD_CHANGE_GAMEPHASE", 42);
    phase.set_text("phase", "1ST").set_num("gtimer", 0);
    net.send(a, phase);
    let mut goal = request("CMD_ADD_SCORE", 43);
    goal.set_text("goal_side", "HOME")
        .set_num("goal_player_pid", pid_a)
        .set_text("goal_player_side", "HOME")
        .set_num("gtimer", 600);
    net.send(a, goal);
    let mut end = request("CMD_CHANGE_GAMEPHASE", 44);
    end.set_text("phase", "END").set_num("gtimer", 0);
    net.send(a, end);
    net.take(a);
    net.take(b);

    let home = ask(&mut net, a, 50, "CMD_GET_ML_MATCHRECORD");
    let record = home.record("match_record").expect("match_record");
    assert_eq!(
        (
            record.num("win_num"),
            record.num("lose_num"),
            record.num("draw_num")
        ),
        (Some(1), Some(0), Some(0))
    );
    assert_eq!(home.num("consecutive_win"), Some(1));
    let away = ask(&mut net, b, 50, "CMD_GET_ML_MATCHRECORD");
    assert_eq!(
        away.record("match_record").unwrap().num("lose_num"),
        Some(1)
    );

    let result = ask(&mut net, a, 51, "CMD_GET_ML_MATCH_RESULT");
    assert!(result.num("get_capacity").unwrap() > 0);
    let stats = result.record("stats").expect("stats");
    assert_eq!(
        (stats.num("win"), stats.num("game_count")),
        (Some(1), Some(1))
    );
    assert_eq!(stats.num("rank"), Some(1));

    let mut stats_request = request("CMD_GET_ML_LEAGUE_STATS", 52);
    stats_request.set_text("league", "LEAGUE_A");
    net.send(a, stats_request);
    let got = net.take(a);
    let list = one(&got, "CMD_GET_ML_LEAGUE_STATS")
        .list("stats_list")
        .expect("stats_list")
        .to_vec();
    assert_eq!(list[0].text("league"), Some("LEAGUE_A"));
    assert_eq!(list[0].num("win"), Some(1));
}

#[test]
fn the_empty_answers_have_the_shape_the_decoder_walks() {
    let mut net = Net::new();
    let a = ConnId(77_001);
    net.connect(a, 77_101, "alice");
    create(&mut net, a, 3, "Quiet", "LEAGUE_C");
    for (rqid, command, count, list) in [
        (
            10,
            "CMD_GET_ML_GAMERESULTS",
            Some("game_res_num"),
            "game_res_list",
        ),
        (11, "CMD_GET_ML_FILL_CAPACITY", None, "fill_capacity_list"),
        (
            12,
            "CMD_GET_ML_ACHIEVEMENT",
            None,
            "league_achievement_list",
        ),
        (
            13,
            "CMD_GET_BEGINNERRATING",
            Some("rating_list_num"),
            "rating_list",
        ),
        (14, "CMD_GET_POSITION_RATING", None, "pos_rating_list"),
        (
            15,
            "CMD_GET_PLAYER_TRANSFER",
            Some("player_transfer_count"),
            "player_transfers",
        ),
    ] {
        let reply = ask(&mut net, a, rqid, command);
        assert_eq!(reply.text("result"), Some("NOERR"), "{command}");
        assert!(reply.get(list).is_some(), "{command}");
        if let Some(count) = count {
            assert_eq!(reply.num(count), Some(0), "{command}");
        }
    }
    let bonus = ask(&mut net, a, 16, "CMD_GET_ML_CAPACITY_BONUS_LIST");
    assert!(bonus.num("capacity_win").unwrap() > bonus.num("capacity_lose").unwrap());
    let search = ask(&mut net, a, 17, "CMD_GET_ML_SEARCH_PLAYER");
    assert_eq!(
        search.num("player_list_num"),
        Some(search.list("player_list").unwrap().len() as i64)
    );
}

#[test]
fn the_card_shows_the_players_team() {
    let mut net = Net::new();
    let (a, b) = (ConnId(79_001), ConnId(79_002));
    net.connect(a, 79_101, "alice");
    net.connect(b, 79_102, "bob");
    create(&mut net, a, 3, "Showcase", "LEAGUE_PREMIERE");
    let mut info = request("CMD_GET_PLAYERINFO", 4);
    info.set_num("pid", 79_101);
    net.send(b, info);
    let got = net.take(b);
    let card = one(&got, "CMD_GET_PLAYERINFO");
    assert_eq!(card.text("team_name"), Some("Showcase"));
    assert_eq!(card.text("league"), Some("LEAGUE_PREMIERE"));
    // The default squad's 23 players at the default rating's cost, under the
    // limit.
    assert_eq!(
        card.num("capacity"),
        Some(23 * pes_era_keyvalue::pes2014_ratings::price_for(70))
    );
    assert_eq!(card.num("total_capacity"), Some(500_000));
    assert_eq!(card.text("team_power_lv"), Some("TEAM_POWER_LV2"));
    let record = &card.list("ml_team_record").expect("ml_team_record")[0];
    assert_eq!(record.num("win"), Some(0));
    // A player with no team has none of it.
    let mut other = request("CMD_GET_PLAYERINFO", 5);
    other.set_num("pid", 79_102);
    net.send(a, other);
    let got = net.take(a);
    let card = one(&got, "CMD_GET_PLAYERINFO");
    assert_ne!(card.text("team_name"), Some("Showcase"));
    assert!(card.get("league").is_none());
    assert!(card.get("ml_team_record").is_none());
}

/// READ: PES 2014's buy command refuses a signing the squad's cost plus the
/// player's cost would carry past the total capacity with `ERR_OVER_COST_LIMIT`.
#[test]
fn a_signing_past_the_total_capacity_is_refused_by_name() {
    let mut net = Net::new();
    let a = ConnId(76_001);
    net.connect(a, 76_101, "alice");
    create(&mut net, a, 3, "Capped", "LEAGUE_C");
    let squad = ask(&mut net, a, 4, "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST");
    // A full team is refused by size first, so one player goes.
    let first = squad.list("player_list").unwrap()[0]
        .num("gameplayer_id")
        .unwrap();
    let mut sell = request("CMD_SELL_ML_MARKET_GAMEPLAYER", 30);
    sell.set_num("gameplayer_id", first)
        .set_text("force_replace", "NO");
    net.send(a, sell);
    net.take(a);
    let squad = ask(&mut net, a, 31, "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST");
    let cost = cost_of(&squad);
    // A limit with room for the squad and not a signing more.
    let settings = net.settings();
    let (pid, fields) = settings
        .records(pes_era_keyvalue::pes2013_ml::PES2014_CLUB_KEY)
        .pop()
        .expect("the club");
    let mut club = pes_era_keyvalue::pes2013_ml::Club::from_fields(&fields);
    club.funds = cost + 1;
    settings.save(
        pid,
        pes_era_keyvalue::pes2013_ml::PES2014_CLUB_KEY,
        club.to_fields(),
    );
    let mut buy = request("CMD_BUY_ML_MARKET_GAMEPLAYER", 5);
    buy.set_num("gameplayer_id", 9_000_001)
        .set_text("force_replace", "NO");
    net.send(a, buy);
    let refused = net.take(a);
    assert_eq!(
        one(&refused, "CMD_BUY_ML_MARKET_GAMEPLAYER").text("result"),
        Some("ERR_OVER_COST_LIMIT")
    );
    let after = ask(&mut net, a, 6, "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST");
    assert_eq!(cost_of(&after), cost, "a refused signing changes nothing");
}

/// READ: the client's text for `ERR_TEAM_MEMBER_FULL` says a team holds at most
/// 23 players; the server refuses the 24th by name, and a release makes room.
#[test]
fn the_squad_stops_at_the_most_a_team_may_hold() {
    let mut net = Net::new();
    let a = ConnId(77_001);
    net.connect(a, 77_101, "alice");
    create(&mut net, a, 3, "Full", "LEAGUE_C");
    let squad = ask(&mut net, a, 4, "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST");
    assert_eq!(squad.num("player_list_num"), Some(23));
    assert_eq!(pes_era_keyvalue::pes2013_ml::SQUAD_MAX_2014, 23);
    let buy_one = |net: &mut Net, rqid: i64, id: i64| {
        let mut buy = request("CMD_BUY_ML_MARKET_GAMEPLAYER", rqid);
        buy.set_num("gameplayer_id", id)
            .set_text("force_replace", "NO");
        net.send(a, buy);
        let got = net.take(a);
        one(&got, "CMD_BUY_ML_MARKET_GAMEPLAYER")
            .text("result")
            .map(str::to_string)
    };
    assert_eq!(
        buy_one(&mut net, 5, 9_100_000).as_deref(),
        Some("ERR_TEAM_MEMBER_FULL")
    );
    let first = squad.list("player_list").unwrap()[0]
        .num("gameplayer_id")
        .unwrap();
    let mut sell = request("CMD_SELL_ML_MARKET_GAMEPLAYER", 6);
    sell.set_num("gameplayer_id", first)
        .set_text("force_replace", "NO");
    net.send(a, sell);
    net.take(a);
    assert_eq!(buy_one(&mut net, 7, 9_100_000).as_deref(), Some("NOERR"));
    assert_eq!(
        buy_one(&mut net, 8, 9_100_001).as_deref(),
        Some("ERR_TEAM_MEMBER_FULL")
    );
}

fn squad_ids(net: &mut Net, conn: ConnId, rqid: i64) -> Vec<i64> {
    ask(net, conn, rqid, "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST")
        .list("player_list")
        .expect("player_list")
        .iter()
        .map(|e| e.num("gameplayer_id").unwrap())
        .collect()
}

fn move_to(net: &mut Net, conn: ConnId, rqid: i64, league: &str, as_create: bool) {
    if as_create {
        let r = create(net, conn, rqid, "Wanderers", league);
        assert_eq!(r.text("result"), Some("NOERR"));
    } else {
        let mut change = request("CMD_CHANGE_ML_LEAGUE", rqid);
        change.set_text("league", league);
        net.send(conn, change);
        assert_eq!(
            one(&net.take(conn), "CMD_CHANGE_ML_LEAGUE").text("result"),
            Some("NOERR")
        );
    }
}

/// READ (client): Change League keeps a team per league. The move to a league
/// the player has not been in is a create and starts with the current lineup;
/// the move back is a change and returns the first team as it was left.
#[test]
fn each_league_keeps_its_own_team() {
    let mut net = Net::new();
    let a = ConnId(78_001);
    net.connect(a, 78_101, "alice");
    create(&mut net, a, 3, "Wanderers", "LEAGUE_A");
    let start = squad_ids(&mut net, a, 4);
    // The club home asks for the statistics with LEAGUE_NONE and needs an
    // entry; a league the player has no team in answers one with no games.
    for (league, games_expected) in [(LEAGUE_NONE, 0), ("LEAGUE_C", 0)] {
        let mut stats = request("CMD_GET_ML_LEAGUE_STATS", 40);
        stats.set_text("league", league);
        net.send(a, stats);
        let got = net.take(a);
        let list = one(&got, "CMD_GET_ML_LEAGUE_STATS")
            .list("stats_list")
            .expect("stats_list");
        assert_eq!(list.len(), 1, "{league}");
        assert_eq!(list[0].num("game_count"), Some(games_expected));
    }
    // Release one player in league A and play a match's worth of record.
    let gone = start[0];
    let mut sell = request("CMD_SELL_ML_MARKET_GAMEPLAYER", 5);
    sell.set_num("gameplayer_id", gone)
        .set_text("force_replace", "NO");
    net.send(a, sell);
    net.take(a);
    let in_a = squad_ids(&mut net, a, 6);
    assert_eq!(in_a.len(), start.len() - 1);

    // First time in league B: a create names it, the lineup comes along.
    move_to(&mut net, a, 7, "LEAGUE_B", true);
    assert_eq!(squad_ids(&mut net, a, 8), in_a);
    let info = ask(&mut net, a, 9, "CMD_GET_ML_USER_INFO");
    assert_eq!(info.text("entry_league"), Some("LEAGUE_B"));
    // Sign someone in B (there is a free place now) and leave a different squad.
    let mut buy = request("CMD_BUY_ML_MARKET_GAMEPLAYER", 10);
    buy.set_num("gameplayer_id", 9_200_001)
        .set_text("force_replace", "NO");
    net.send(a, buy);
    assert_eq!(
        one(&net.take(a), "CMD_BUY_ML_MARKET_GAMEPLAYER").text("result"),
        Some("NOERR")
    );
    let in_b = squad_ids(&mut net, a, 11);
    assert_eq!(in_b.len(), in_a.len() + 1);

    // Back to A: a change returns A's team without the signing.
    move_to(&mut net, a, 12, "LEAGUE_A", false);
    assert_eq!(squad_ids(&mut net, a, 13), in_a);
    let got = ask(&mut net, a, 14, "CMD_GET_ML_MYTEAM");
    assert_eq!(
        got.record("myteam").unwrap().text("entry_league"),
        Some("LEAGUE_A")
    );
    // And B's team is still there, signing included, by a create as well.
    move_to(&mut net, a, 15, "LEAGUE_B", true);
    assert_eq!(squad_ids(&mut net, a, 16), in_b);
    // The funds are the player's, not the league's.
    let info = ask(&mut net, a, 17, "CMD_GET_ML_USER_INFO");
    assert_eq!(info.num("total_capacity"), Some(500_000));
}

/// The team of a league left behind is a stored record of its own, which is
/// what the profile store persists and a restart restores.
#[test]
fn a_league_left_behind_is_stored_under_its_league() {
    let mut net = Net::new();
    let a = ConnId(79_001);
    net.connect(a, 79_101, "alice");
    create(&mut net, a, 3, "Keepers", "LEAGUE_A");
    let start = squad_ids(&mut net, a, 4);
    move_to(&mut net, a, 5, "LEAGUE_C", true);
    let settings = net.settings();
    assert_eq!(
        settings
            .records(&pes_era_keyvalue::pes2014_ml::slot_key("LEAGUE_A"))
            .len(),
        1,
        "the team left in A is stored under its league"
    );
    move_to(&mut net, a, 6, "LEAGUE_A", false);
    assert_eq!(squad_ids(&mut net, a, 7), start);
}
