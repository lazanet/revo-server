//! PES 2014's Master League squads and market come from the rosters read out
//! of its own install when the server was given them. The ids here are
//! synthetic; this file is its own process because the rosters are set once.

mod pes2014_net;

use pes2014_net::*;
use pes_era_keyvalue::pes2013_ml::{pes2014_rosters_are_own, set_pes2014_rosters};
use pes_world::ConnId;

#[test]
fn a_new_club_and_the_market_use_the_installs_own_players() {
    assert!(!pes2014_rosters_are_own());
    let mut rows: Vec<(i64, i64, i64)> = (0..28).map(|i| (140, 900_001 + i, 1 + i)).collect();
    rows.extend([(500, 900_100, 9), (500, 900_101, 10)]);
    set_pes2014_rosters(rows);
    assert!(pes2014_rosters_are_own());

    let mut net = Net::new();
    let a = ConnId(72_001);
    net.connect(a, 72_101, "alice");
    let mut m = request("CMD_CREATE_ML_MYTEAM", 3);
    m.set_text("team_name", "Own")
        .set_text("team_name_short", "OWN")
        .set_num("base_team_id", 101)
        .set_text("check_team_name", "YES")
        .set_text("league", "LEAGUE_B")
        .set_text("is_license", "NO")
        .set_text("default_member", "YES");
    net.send(a, m);
    one(&net.take(a), "CMD_CREATE_ML_MYTEAM");

    net.send(a, request("CMD_GET_ML_MYTEAM_GAMEPLAYERLIST", 4));
    let reply = one(&net.take(a), "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST").clone();
    let squad: Vec<(i64, i64)> = reply
        .list("player_list")
        .expect("player_list")
        .iter()
        .map(|e| {
            (
                e.num("gameplayer_id").unwrap(),
                e.num("uniform_number").unwrap(),
            )
        })
        .collect();
    // The default squad's shirts 1 to 23: the most a team may hold.
    assert_eq!(squad.len(), 23);
    assert_eq!(squad[0], (900_001, 1));
    assert_eq!(squad[22], (900_023, 23));

    net.send(a, request("CMD_GET_ML_SEARCH_PLAYER", 5));
    let found = one(&net.take(a), "CMD_GET_ML_SEARCH_PLAYER").clone();
    let ids: Vec<i64> = found
        .list("player_list")
        .expect("player_list")
        .iter()
        .map(|e| e.num("gameplayer_id").unwrap())
        .collect();
    assert!(!ids.is_empty() && ids.iter().all(|id| (900_001..900_200).contains(id)));

    // The Sign Player scene's parameter file (READ, `ml_player_params`): a zlib
    // stream of `id,P,P,P,P,P` lines for the install's players, announced by
    // the size reply.
    use pes_proto::Title;
    use std::io::Read;
    let file = pes_era_keyvalue::ml_player_params::file(Title::Pes2014).expect("file");
    let mut text = Vec::new();
    flate2::read::ZlibDecoder::new(&file.body[..])
        .read_to_end(&mut text)
        .expect("a zlib stream");
    assert_eq!(text.len(), file.uncompressed);
    let rows = pes_era_keyvalue::ml_player_params::parse_2014(&text);
    let ids: Vec<i64> = rows.iter().map(|r| r.0).collect();
    assert_eq!(ids.len(), 30);
    assert_eq!((ids[0], ids[29]), (900_001, 900_101));
    assert!(rows
        .iter()
        .all(|(_, p)| p.iter().all(|&v| v == p[0] && v > 0)));
    assert_eq!(
        pes_era_keyvalue::ml_player_params::http_file("/pes2014/ml/playerparam"),
        Some(file.body.clone())
    );
    let store = pes_era_keyvalue::player_settings::PlayerSettings::default();
    let doc = pes_era_keyvalue::pes2014_http::document(
        &store,
        &[],
        "/pes2014/ml/playerparamsize",
        &[],
        0,
    )
    .expect("served");
    let v: serde_json::Value = serde_json::from_str(&doc).unwrap();
    assert_eq!(v["file_size"], file.file_size());
    assert_eq!(v["uncompressed_file_size"], file.uncompressed);
}
