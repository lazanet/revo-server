//! PES 2017's myClub cards through the profile a real PES 2017 connection
//! runs: the starter squad a club is given on its first myClub read, the
//! card list and the main squad that read it, a vs COM match on the Records
//! strip, and PES 2021's squads left as they were. The catalogue is built
//! from a synthetic database; nothing from the game is in the tree.

use std::sync::Arc;

use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2017_myclub::{Catalogue, SQUAD_SIZE};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config, Pes2021Profile};
use pes_era_keyvalue::pes2021_myclub::{squad_key, SQUADS_KEY, TEAM_KEY};
use pes_era_keyvalue::player_settings::{self, PlayerSettings};
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::{KvMessage, Title};

const PID: i64 = 141458799;

fn steam_id(pid: i64) -> u64 {
    let salt = pes_era_keyvalue::account::title_pid(pes_proto::Title::Pes2017, "0").unwrap() as u64;
    0x0110_0001_0000_0000 | (pid as u64 ^ salt)
}

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command)
        .set_num(envelope::RQID, 1)
        .set_num("pid", PID);
    m
}

fn catalogue() -> Arc<Catalogue> {
    let db = pes_gamedata::pes2017::Database::parse(&pes_gamedata::pes2017::fixture::files(4, 22))
        .expect("parses");
    Arc::new(Catalogue::build(&db).expect("builds"))
}

/// A player whose club exists (its name kept from PES 2021, as one club per
/// player is) and who also holds a PES 2021 squad.
fn settings() -> PlayerSettings {
    let s = PlayerSettings::default();
    s.save(
        PID,
        TEAM_KEY,
        player_settings::fields(&[
            ("team_name", "ANDERLECHT".into()),
            ("base_team_id", "174".into()),
        ]),
    );
    s.save(
        PID,
        SQUADS_KEY,
        player_settings::fields(&[
            ("ids", "1".into()),
            ("main", "1".into()),
            ("cloud", "1".into()),
        ]),
    );
    s.save(
        PID,
        &squad_key(1),
        player_settings::fields(&[
            ("name", "2021".into()),
            ("members", "gameplayer_id=#1073787843".into()),
        ]),
    );
    s
}

fn logged_in(config: &Pes2021Config) -> Pes2021Profile {
    let service = profile(Title::Pes2017, config);
    config
        .accounts
        .remember_steam_id(&steam_id(PID).to_string());
    let mut login = request("CMD_LOGIN");
    login.set_text("username", &format!("{:x}", steam_id(PID)));
    service.handler().answer(&login);
    service
}

fn ask(service: &Pes2021Profile, command: &str) -> KvMessage {
    service
        .handler()
        .answer(&request(command))
        .unwrap_or_else(|| panic!("{command} answered"))
}

#[test]
fn a_club_gets_a_starter_squad_its_lists_and_main_squad_read() {
    let settings = settings();
    let config = Pes2021Config {
        settings: settings.clone(),
        myclub_cards: Some(pes_era_keyvalue::pes2017_myclub::CardSource::ready(
            catalogue(),
        )),
        ..Default::default()
    };
    let service = logged_in(&config);

    let cards = ask(&service, "CMD_GET_MYCLUB_GAMEPLAYERLIST");
    assert_eq!(cards.text("result"), Some("NOERR"));
    let list = cards.list("gameplayer_list").expect("cards");
    assert_eq!(list.len(), SQUAD_SIZE);
    assert_eq!(cards.num("gameplayer_list_num"), Some(SQUAD_SIZE as i64));
    assert!(
        list[0].get("gameplayer_unique_id").is_none(),
        "cut to PES 2017's fields"
    );

    let squads = ask(&service, "CMD_GET_MYCLUB_SQUADLIST");
    assert_eq!(squads.num("main_squad_id"), Some(1));
    assert_eq!(squads.num("cloud_squad_id"), Some(1));
    let squad = &squads.list("squad_list").expect("one squad")[0];
    assert_eq!(squad.text("name"), Some("ANDERLECHT"));
    assert_eq!(squad.list("member_list").map(|m| m.len()), Some(SQUAD_SIZE));

    let main = ask(&service, "CMD_GET_MYCLUB_MAIN_SQUAD");
    let members = main
        .record("squad")
        .and_then(|s| s.list("member_list"))
        .expect("members");
    let held = main.list("gameplayer_list").expect("the squad's cards");
    assert_eq!(held.len(), SQUAD_SIZE);
    assert_eq!(
        held[0].num("gameplayer_id"),
        members[0].num("gameplayer_id")
    );
    assert_eq!(main.num("coach_list_num"), Some(1));

    // Asked again, the same cards: the grant is once.
    let again = ask(&service, "CMD_GET_MYCLUB_GAMEPLAYERLIST");
    assert_eq!(again.list("gameplayer_list"), Some(list));

    // Scout slots to spare, or the client refuses vs COM on its own.
    let info = ask(&service, "CMD_GET_MYCLUB_USER_INFO");
    assert!(info.num("scout_agent_max").is_some_and(|n| n > 0));
    // 174 is PES 2021's; the club is based on one PES 2017's database holds.
    let base = info.num("base_team_id").expect("a base club");
    assert_ne!(base, 174);
    assert!(config
        .myclub_cards
        .as_ref()
        .expect("cards")
        .get()
        .expect("loaded")
        .clubs
        .contains_key(&base));

    // PES 2021's squad is untouched.
    assert_eq!(
        settings.field(PID, &squad_key(1), "name").as_deref(),
        Some("2021")
    );
}

#[test]
fn a_vs_com_result_reaches_the_strip_and_the_results_list() {
    let config = Pes2021Config {
        settings: settings(),
        myclub_cards: Some(pes_era_keyvalue::pes2017_myclub::CardSource::ready(
            catalogue(),
        )),
        ..Default::default()
    };
    let service = logged_in(&config);
    ask(&service, "CMD_GET_MYCLUB_VSCOM_OPPONENT");

    // A match that never loaded names no teams and leaves no result.
    let mut aborted = request("CMD_SET_MYCLUB_VSCOM_GAMERESULT");
    aborted
        .set_text("gameend_reason", "LOAD_TIMEOUT")
        .set_text("winner_side", "WINNER_NONE")
        .set_num_array("team", &[0, 0]);
    service.handler().answer(&aborted).expect("answered");
    assert!(ask(&service, "CMD_GET_MYCLUB_MAINMENU_INFO")
        .list("game_result_wdl")
        .is_none());
    let opponent = ask(&service, "CMD_GET_MYCLUB_VSCOM_OPPONENT");
    let com = opponent.num("base_team_id").expect("a club");

    let mut report = request("CMD_SET_MYCLUB_VSCOM_GAMERESULT");
    report
        .set_text("winner_side", "WINNER_AWAY")
        .set_num_array("team", &[com, 174]);
    let goals = |n: i64| {
        let mut s = KvMessage::new();
        s.set_num("score_1st", n);
        s
    };
    report.set_list("score", vec![goals(0), goals(3)]);
    let reply = service.handler().answer(&report).expect("answered");
    assert_eq!(reply.text("result"), Some("NOERR"));

    let menu = ask(&service, "CMD_GET_MYCLUB_MAINMENU_INFO");
    let strip = menu.list("game_result_wdl").expect("the strip");
    assert_eq!(strip.len(), 1);
    assert_eq!(strip[0].text("game_result"), Some("WIN"));
    assert_eq!(strip[0].num("team_id"), Some(com));

    let mut results = request("CMD_GET_GAMERESULTS");
    results.set_text("game_res_type", "MYCLUB");
    let list = service.handler().answer(&results).expect("answered");
    assert_eq!(list.num("rlist_num"), Some(1));
}

#[test]
fn without_a_catalogue_no_card_is_served() {
    let config = Pes2021Config {
        settings: settings(),
        ..Default::default()
    };
    let service = logged_in(&config);
    let cards = service
        .handler()
        .answer(&request("CMD_GET_MYCLUB_GAMEPLAYERLIST"));
    assert!(cards.is_none_or(|c| c.list("gameplayer_list").is_none_or(|l| l.is_empty())));
}
