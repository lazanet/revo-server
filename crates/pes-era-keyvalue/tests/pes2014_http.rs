//! PES 2014's HTTP documents: the URL kinds the client fetches and the JSON the
//! player board, the Master League board and the market's player ranking send.
//!
//! READ: each document is held against the field list of the command whose
//! decoder reads it (`corpus/pes2014/reference/command-schema.txt`), so a key
//! that decoder never looks up fails here. CHOSEN values are named in
//! `pes2014_http`.

mod pes2014_net;

use pes2014_net::*;
use pes_world::ConnId;

fn create(net: &mut Net, conn: ConnId, rqid: i64, name: &str, league: &str) {
    let mut m = request("CMD_CREATE_ML_MYTEAM", rqid);
    m.set_text("team_name", name)
        .set_text("team_name_short", "TST")
        .set_num("base_team_id", 101)
        .set_text("check_team_name", "YES")
        .set_text("league", league)
        .set_text("is_license", "NO")
        .set_text("default_member", "YES");
    net.send(conn, m);
    net.take(conn);
}

/// Every key of a JSON document, at any depth.
fn json_keys(v: &serde_json::Value, out: &mut std::collections::BTreeSet<String>) {
    match v {
        serde_json::Value::Object(o) => {
            for (k, v) in o {
                out.insert(k.clone());
                json_keys(v, out);
            }
        }
        serde_json::Value::Array(a) => a.iter().for_each(|v| json_keys(v, out)),
        _ => {}
    }
}

/// A document held against the field list of the command whose decoder reads
/// it (READ), so a field that decoder never looks up fails here.
fn assert_read_by(command: &str, body: &str) -> serde_json::Value {
    let value: serde_json::Value = serde_json::from_str(body).expect("JSON");
    let reads: std::collections::BTreeSet<String> =
        pes_era_keyvalue::schema::for_title(pes_proto::Title::Pes2014)
            .and_then(|s| s.get(command))
            .unwrap_or_else(|| panic!("{command} has no 2014 decoder"))
            .reads
            .iter()
            .map(|(n, _)| n.clone())
            .collect();
    let mut keys = Default::default();
    json_keys(&value, &mut keys);
    let extra: Vec<_> = keys
        .iter()
        .filter(|k| !reads.contains(*k) && !matches!(k.as_str(), "msgid" | "rqid" | "result"))
        .collect();
    assert!(extra.is_empty(), "{command}: {extra:?} in {body}");
    value
}

#[test]
fn the_url_list_names_every_kind_the_http_commands_fetch() {
    let urls = pes_era_keyvalue::gateinfo::pes2014_urls("http://h:1/");
    let find = |kind: &str| {
        let found: Vec<_> = urls.iter().filter(|u| u.kind == kind).collect();
        assert_eq!(found.len(), 1, "{kind} appears {} times", found.len());
        found[0].url.clone()
    };
    for (kind, path) in [
        ("RANK", "/pes2014/rank"),
        ("RANK_BYID", "/pes2014/rank_byid"),
        ("ML_RANKING", "/pes2014/ml/ranking"),
        ("ML_RANKING_BYID", "/pes2014/ml/ranking_byid"),
        ("ML_RANKING_PLAYER", "/pes2014/ml/ranking_player"),
        ("ML_MARKET_PLAYER_PARAM_SIZE", "/pes2014/ml/playerparamsize"),
        ("ML_MARKET_PLAYER_PARAM", "/pes2014/ml/playerparam"),
        ("AVATAR", "/pes2014/avatar"),
        ("FLOW", "/pes2014/flow"),
    ] {
        assert_eq!(find(kind), format!("http://h:1{path}"));
    }
}

#[test]
fn the_player_board_pages_and_lists_what_the_decoder_reads() {
    use pes_world::records::{PlayerStats, RankEntry};
    use pes_world::ProfileId;
    let players: Vec<RankEntry> = (1..=3)
        .map(|i| RankEntry {
            rank: i,
            profile: ProfileId(500 + i as i32),
            name: format!("p{i}"),
            stats: PlayerStats {
                won: 4 - i,
                played: 4 - i,
                ..Default::default()
            },
        })
        .collect();
    let store = pes_era_keyvalue::player_settings::PlayerSettings::default();
    let ask = |path: &str, form: &[(&str, &str)]| {
        let form: Vec<(String, String)> = form
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        pes_era_keyvalue::pes2014_http::document(&store, &players, path, &form, 1_700_000_000)
            .expect("served")
    };
    let board = assert_read_by(
        "CMD_GET_RANKING",
        &ask("/pes2014/rank", &[("rqid", "3"), ("start_index", "1")]),
    );
    assert_eq!(board["total_rank_num"], 3);
    assert_eq!(board["date"], 1_700_000_000);
    let rows = board["rank_list"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "from index 1");
    assert_eq!(rows[0]["pid"], 502);
    assert_eq!(rows[0]["name"], "p2");
    assert_eq!(rows[0]["match_record"]["win_count"], 2);
    let around = assert_read_by(
        "CMD_GET_RANKING_BYID_CLIENT",
        &ask("/pes2014/rank_byid", &[("pid", "503")]),
    );
    assert_eq!(around["rank_list"].as_array().unwrap().len(), 3);
    let empty = assert_read_by(
        "CMD_GET_ML_RANKING_PLAYER",
        &ask("/pes2014/ml/ranking_player", &[("league", "LEAGUE_A")]),
    );
    assert_eq!(empty["rank_list_num"], 0);
    let size = assert_read_by(
        "CMD_GET_ML_PLAYERPARAMSIZE",
        &ask("/pes2014/ml/playerparamsize", &[]),
    );
    assert_eq!(size["file_size"], 0);
    assert!(
        pes_era_keyvalue::pes2014_http::document(&store, &players, "/pes2013/rank", &[], 0)
            .is_none()
    );
}

#[test]
fn the_markets_player_ranking_counts_the_clubs_holding_each_player() {
    let mut net = Net::new();
    let (a, b) = (ConnId(78_001), ConnId(78_002));
    net.connect(a, 78_101, "alice");
    net.connect(b, 78_102, "bob");
    create(&mut net, a, 3, "A", "LEAGUE_C");
    create(&mut net, b, 3, "B", "LEAGUE_C");
    let mut buy = request("CMD_BUY_ML_MARKET_GAMEPLAYER", 4);
    buy.set_num("gameplayer_id", 9_100_001)
        .set_text("force_replace", "NO");
    net.send(a, buy);
    net.take(a);
    let body = pes_era_keyvalue::pes2014_http::document(
        &net.settings(),
        &[],
        "/pes2014/ml/ranking_player",
        &[],
        5,
    )
    .unwrap();
    let board = assert_read_by("CMD_GET_ML_RANKING_PLAYER", &body);
    let rows = board["rank_list"].as_array().unwrap();
    // The default squad is held by both clubs and ranks above the one signing.
    assert_eq!(rows[0]["owner_num"], 2);
    assert_eq!(rows[0]["rank"], 1);
    let last = rows.iter().find(|r| r["gameplayer_id"] == 9_100_001);
    // The ranking lists the first rows only; the signing is not among them.
    assert!(last.is_none());
}

#[test]
fn the_ml_board_lists_the_teams_a_match_was_booked_to() {
    let (mut net, [a, b, _], [pid_a, pid_b, _]) = three(80_000);
    create(&mut net, a, 20, "Home FC", "LEAGUE_A");
    create(&mut net, b, 20, "Away FC", "LEAGUE_A");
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
    for conn in [a, b] {
        let mut sent = request("CMD_SEND_ML_GAMEPLAYERS", 21);
        sent.set_num("gameplayer_id_list_num", 0);
        net.send(conn, sent);
        net.take(conn);
    }
    net.send(a, request("CMD_SET_GAMEMEMBER", 32));
    net.take(a);
    net.take(b);
    let entry = |pid: i64, side: &str| {
        let mut e = pes_proto::KvMessage::new();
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
    // The HTTP board lists both teams, the winner first.
    let body = pes_era_keyvalue::pes2014_http::document(
        &net.settings(),
        &[],
        pes_era_keyvalue::pes2014_http::ML_RANKING_PATH,
        &[("rqid".to_string(), "9".to_string())],
        1_700_000_000,
    )
    .expect("served");
    let board = assert_read_by("CMD_GET_ML_RANKING", &body);
    assert_eq!(board["msgid"], "CMD_GET_ML_RANKING");
    assert_eq!(board["rqid"], 9);
    assert_eq!(board["result"], "NOERR");
    assert_eq!(board["total_rank_num"], 2);
    let rows = board["rank_list"].as_array().expect("rank_list");
    assert_eq!(rows[0]["team_name"], "Home FC");
    assert_eq!(rows[0]["rank"], 1);
    assert_eq!(rows[0]["match_rec"]["win_num"], 1);
    assert!(rows[0]["ml_skill_level"].is_string());
    assert_eq!(rows[1]["team_name"], "Away FC");
}
