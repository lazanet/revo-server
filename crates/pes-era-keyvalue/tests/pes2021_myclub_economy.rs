//! PES 2021's myClub economy through the chain a real connection runs: a new
//! club with its starter squad, its cards and managers, and the vs COM loop,
//! each kept through a real World and SQLite and read back after a restart.
//! The catalogue is built from a synthetic database; nothing from the game is
//! in the tree.

use std::sync::Arc;

use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2021::{profile, Pes2021Config, Pes2021Profile};
use pes_era_keyvalue::pes2021_myclub_book::{Book, Economy, SharedEconomy, Source};
use pes_era_keyvalue::pes2021_myclub_catalogue::{test_database, Catalogue, MYCLUB_COACH_6};
use pes_era_keyvalue::pes2021_myclub_config::MyclubConfig;
use pes_era_keyvalue::player_settings::{PlayerSettings, MAX_RECORDS_PER_PLAYER};
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::{KvMessage, KvValue, Title};
use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::Event;
use pes_world::{Command, ConnId, World};

const PID: i64 = 141458799;

/// The synthetic database's myClub managers, by the `coach_id` the client
/// files them under (`MyclubCoach.bin` ids 6, 7 and 8 with bit 19 set).
const ESPIMAS: i64 = MYCLUB_COACH_6;
const VALENY: i64 = MYCLUB_COACH_6 + 1;
const KELSEN: i64 = MYCLUB_COACH_6 + 2;

fn steam_id(pid: i64) -> u64 {
    0x0110_0001_0000_0000 | pid as u64
}

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command)
        .set_num(envelope::RQID, 1)
        .set_num("pid", PID);
    m
}

fn economy(config: MyclubConfig) -> SharedEconomy {
    let catalogue = Catalogue::build(config, &test_database(4, 22), None).expect("a catalogue");
    SharedEconomy(Arc::new(Economy::with_seed(catalogue, 2021)))
}

fn config(settings: PlayerSettings, econ: &SharedEconomy) -> Pes2021Config {
    Pes2021Config {
        settings,
        myclub: Some(econ.clone()),
        ..Default::default()
    }
}

fn enabled() -> MyclubConfig {
    MyclubConfig {
        enabled: true,
        ..Default::default()
    }
}

fn login(config: &Pes2021Config, conn: ConnId) -> (World, Pes2021Profile) {
    let mut world = World::new([]);
    world.apply(Command::Connected {
        conn,
        title: Title::Pes2021,
    });
    let service = profile(Title::Pes2021, config);
    config
        .accounts
        .remember_steam_id(&steam_id(PID).to_string());
    config.accounts.create("Striker");
    let mut login = request("CMD_LOGIN");
    login.set_text("username", &format!("{:x}", steam_id(PID)));
    let mut select = request("CMD_SET_CURRENTPLAYER");
    select.set_num("player_id", 1);
    for step in [login, select] {
        service.handler().answer(&step);
        let command = service
            .handler()
            .world_side_effect(conn, &step)
            .expect("reaches the World");
        world.apply(command);
    }
    (world, service)
}

fn logged_in(config: &Pes2021Config) -> Pes2021Profile {
    let service = profile(Title::Pes2021, config);
    let mut login = request("CMD_LOGIN");
    login.set_text("username", &format!("{:x}", steam_id(PID)));
    service.handler().answer(&login);
    service
}

/// Answer as the runtime does, check the reply's shape, then hand its side
/// effect to the World and return the reply and what the World recorded.
fn send(
    service: &Pes2021Profile,
    world: &mut World,
    conn: ConnId,
    m: &KvMessage,
) -> (KvMessage, Vec<Event>) {
    let reply = service.handler().answer(m).expect("answered");
    wire_safe(&reply);
    let events = match service.handler().world_side_effect(conn, m) {
        Some(command) => world.apply(command).events,
        None => Vec::new(),
    };
    (reply, events)
}

/// The two rules every MessagePack reply keeps (`pes_proto::kv2021`): no
/// empty array, and no count above the list beside it. Checked on the bytes
/// the client would get.
fn wire_safe(reply: &KvMessage) {
    let decoded =
        pes_proto::kv2021::decode(&pes_proto::kv2021::encode_body(reply)).expect("decodes");
    fn walk(m: &KvMessage) {
        for (key, value) in m.iter() {
            match value {
                KvValue::Array(a) => assert!(!a.is_empty(), "{key} is an empty array"),
                KvValue::List(l) => {
                    let stem = key.strip_suffix("_list").unwrap_or(key);
                    for count in [format!("{key}_num"), format!("{stem}_num")] {
                        if let Some(n) = m.num(&count) {
                            assert_eq!(n as usize, l.len(), "{count}");
                        }
                    }
                    l.iter().for_each(walk);
                }
                KvValue::Record(r) => walk(r),
                _ => {}
            }
        }
        for (key, value) in m.iter() {
            // A count names its list: `X_list_num` beside `X_list`, and
            // `member_num` beside `member_list`.
            let counted = key.ends_with("_list_num") || key == "member_num";
            if let (Some(list), KvValue::Number(n), true) =
                (key.strip_suffix("_num"), value, counted)
            {
                // `total_X_num` counts every page of `X`, so it is at least
                // the page beside it.
                if let Some(paged) = list.strip_prefix("total_") {
                    let shown = m.list(paged).map_or(0, |l| l.len()) as i64;
                    assert!(
                        *n >= shown,
                        "{key} {n} is below the {shown} rows of {paged}"
                    );
                    continue;
                }
                if m.get(list).is_none() && m.get(&format!("{list}_list")).is_none() {
                    assert_eq!(*n, 0, "{key} counts a list that is not there");
                }
            }
        }
    }
    walk(&decoded);
}

fn ok(reply: &KvMessage) {
    assert_eq!(reply.text(envelope::RESULT), Some("NOERR"), "{reply:?}");
}

fn saved_keys(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::ProfileDataSaved { key, .. } => Some(key.clone()),
            _ => None,
        })
        .collect()
}

fn through_sqlite(name: &str, events: &[Event]) -> PlayerSettings {
    let path = std::env::temp_dir().join(format!("pes-myclub-{name}-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    {
        let mut db = SqliteStorage::open(&path).expect("a database");
        db.apply(events.len() as u64, events).expect("stored");
    }
    let reopened = SqliteStorage::open(&path).expect("the database again");
    let restored = PlayerSettings::default();
    restored.restore(
        reopened
            .all_profile_data()
            .expect("read back")
            .into_iter()
            .map(|r| (r.profile, r.key, r.fields)),
    );
    drop(reopened);
    let _ = std::fs::remove_file(&path);
    restored
}

fn create(coach: i64) -> KvMessage {
    let mut m = request("CMD_CREATE_MYCLUB_TEAM");
    m.set_text("team_name", "Harbour FC")
        .set_text("team_name_short", "HFC")
        .set_num("base_team_id", 101)
        .set_num("coach_id", coach);
    m
}

#[test]
fn a_new_club_gets_its_wallet_starter_squad_and_manager_and_keeps_them_across_a_restart() {
    let conn = ConnId(0x2021_0e00_0001);
    let econ = economy(enabled());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();

    let (info, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_USER_INFO"),
    );
    assert_eq!(info.text("progress_status"), Some("PROGRESS_CREATE_TEAM"));
    assert!(events.is_empty());
    let (coaches, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_DEFAULT_COACHLIST"),
    );
    let offered: Vec<i64> = coaches
        .list("default_coach_list")
        .unwrap()
        .iter()
        .filter_map(|c| c.num("coach_id"))
        .collect();
    assert_eq!(offered, [ESPIMAS, VALENY, KELSEN]);
    let first = &coaches.list("default_coach_list").unwrap()[0];
    assert_eq!(
        (first.num("management"), first.num("adaptability_rate")),
        (Some(50), Some(60_000))
    );
    assert!(
        first.get("formation_data").is_none(),
        "the client takes the manager's own formations"
    );
    let (rentals, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_DEFAULT_RENTAL_GAMEPLAYERLIST"),
    );
    ok(&rentals);
    assert_eq!(
        rentals.num("rental_gameplayer_list_num"),
        Some(4),
        "one per club, four clubs"
    );
    let offer = &rentals.list("rental_gameplayer_list").unwrap()[1];
    let loan = offer.record("gameplayer").expect("a card").clone();
    assert_eq!(loan.num("gameplayer_id"), Some(102_018));
    assert_eq!(
        loan.num("gameplayer_unique_id"),
        loan.num("gameplayer_id"),
        "no instance yet"
    );
    assert_eq!(
        (
            loan.text("is_rental"),
            loan.num("contract_term"),
            loan.num("sell_gp")
        ),
        (Some("YES"), Some(5 * 90), Some(0))
    );
    assert_eq!(
        (offer.num("gp"), offer.num("pes_point")),
        (Some(0), Some(0))
    );
    assert!(offer.num("close_date") > offer.num("open_date"));
    let (squad, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MAIN_SQUAD"),
    );
    assert!(
        squad.get("squad").is_none() && squad.get("gameplayer_list").is_none(),
        "no club, no squad"
    );

    let mut with_loan = create(VALENY);
    with_loan.set_num("rental_gameplayer_id", 102_018);
    let (reply, events) = send(&service, &mut world, conn, &with_loan);
    ok(&reply);
    let keys = saved_keys(&events);
    for key in [
        "pes2021.myclub.team",
        "pes2021.myclub.wallet",
        "pes2021.myclub.cards.0",
        "pes2021.myclub.coaches",
        "pes2021.myclub.squad.1",
        "pes2021.myclub.squads",
        "pes2021.myclub.history",
    ] {
        assert!(keys.iter().any(|k| k == key), "{key} not saved: {keys:?}");
    }
    assert_eq!(
        events.len(),
        keys.len(),
        "one outcome holds every record of the action"
    );
    kept.extend(events);

    let (info, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_USER_INFO"),
    );
    assert_eq!(info.num("gp"), Some(100_000));
    assert_eq!(info.num("pes_point"), Some(0));
    assert_eq!(info.text("progress_status"), Some("PROGRESS_MEMBER_CHANGE"));
    assert_eq!(info.text("team_name"), Some("Harbour FC"));

    let (list, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    assert_eq!(
        list.num("gameplayer_list_num"),
        Some(19),
        "18 in the squad and the loan"
    );
    assert_eq!(list.num("gameplayer_list_max"), Some(300));
    let cards = list.list("gameplayer_list").unwrap();
    let held_loan = &cards[18];
    assert_eq!(
        (
            held_loan.num("gameplayer_unique_id"),
            held_loan.num("gameplayer_id")
        ),
        (Some(19), Some(102_018))
    );
    assert_eq!(
        (held_loan.text("is_rental"), held_loan.num("contract_term")),
        (Some("YES"), Some(5 * 90))
    );
    let club = cards[0].num("team_id").expect("a club");
    for (n, card) in cards[..18].iter().enumerate() {
        assert_eq!(card.num("gameplayer_unique_id"), Some(n as i64 + 1));
        assert_eq!(
            card.num("gameplayer_id"),
            Some(club * 1000 + n as i64),
            "a club's squad in its order"
        );
        assert_eq!(card.num("contract_term"), Some(10 * 90));
        assert_eq!(card.text("default_rarity"), Some("PLAYER_RARITY_BRONZE"));
        let level = card.record("level_info").expect("level_info");
        assert_eq!(level.num("level"), Some(1));
        assert_eq!(level.num("level_limit"), Some(35));
        assert!(
            level.get("parameters").is_none(),
            "parameters stay out until U1 is read"
        );
    }

    let (main, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MAIN_SQUAD"),
    );
    let squad = main.record("squad").expect("a squad");
    assert_eq!(squad.num("member_num"), Some(18));
    assert!(
        squad
            .list("member_list")
            .unwrap()
            .iter()
            .all(|m| m.num("gameplayer_unique_id") != Some(19)),
        "the loan is a reserve, outside the squad"
    );
    assert_eq!(
        squad.list("member_list").unwrap()[0].num("player_level"),
        Some(1)
    );
    assert_eq!(main.num("gameplayer_list_num"), Some(18));
    assert_eq!(
        main.list("coach_list").unwrap()[0].num("coach_id"),
        Some(VALENY)
    );
    assert_eq!(main.text("team_name"), Some("Harbour FC"));

    let (first, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_IS_FIRST_MEMBERLIST"),
    );
    assert_eq!(first.text("is_first"), Some("YES"));
    kept.extend(events);
    let (again, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_IS_FIRST_MEMBERLIST"),
    );
    assert_eq!(again.text("is_first"), Some("NO"));
    let (agent, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_IS_FIRST_AGENT_MULTIPLE"),
    );
    assert_eq!(agent.text("is_first"), Some("YES"), "each flag is its own");

    let mut progress = request("CMD_SEND_MYCLUB_PROGRESS_STATUS");
    progress.set_text("status", "PROGRESS_MEMBER_CHANGE");
    let (next, events) = send(&service, &mut world, conn, &progress);
    assert_eq!(
        next.text("next_status"),
        Some("PROGRESS_CONTRACT_SPECIAL_AGENT")
    );
    kept.extend(events);

    let (coaches, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_COACHLIST"),
    );
    assert_eq!(coaches.num("coach_list_num"), Some(1));

    let read = |service: &Pes2021Profile| {
        [
            "CMD_GET_MYCLUB_USER_INFO",
            "CMD_GET_MYCLUB_GAMEPLAYERLIST",
            "CMD_GET_MYCLUB_MAIN_SQUAD",
            "CMD_GET_MYCLUB_COACHLIST",
        ]
        .map(|c| service.handler().answer(&request(c)).expect("answered"))
    };
    let before = read(&service);
    let restarted = logged_in(&config(through_sqlite("newclub", &kept), &econ));
    assert_eq!(read(&restarted), before, "the same after a restart");
    assert_eq!(
        read(&restarted)[0].text("progress_status"),
        Some("PROGRESS_CONTRACT_SPECIAL_AGENT")
    );
}

#[test]
fn a_vs_com_match_pays_once_adds_experience_and_takes_a_match_off_each_contract() {
    let conn = ConnId(0x2021_0e00_0002);
    let mut c = enabled();
    c.rewards.com_promote_after = 2;
    let econ = economy(c);
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    kept.extend(send(&service, &mut world, conn, &create(ESPIMAS)).1);

    let play = |world: &mut World, kept: &mut Vec<Event>, win: bool| {
        let (opponent, events) = send(
            &service,
            world,
            conn,
            &request("CMD_GET_MYCLUB_VSCOM_OPPONENT"),
        );
        kept.extend(events);
        let side = own_side(&opponent);
        assert!(opponent.text("cpu_level").is_some());
        let team = opponent.record("team_data").expect("team_data");
        assert_eq!(team.num("member_num"), Some(18));
        let members = team.list("member_list").unwrap();
        assert_eq!(
            members[0].num("gameplayer_id"),
            opponent.num("base_team_id").map(|t| t * 1000)
        );
        let mut result = request("CMD_SET_MYCLUB_VSCOM_GAMERESULT");
        let winner = if win {
            side.clone()
        } else if side == "HOME" {
            "AWAY".into()
        } else {
            "HOME".into()
        };
        result
            .set_text("winner_side", &format!("WINNER_{winner}"))
            .set_text("gameend_reason", "NORMAL");
        let played = |uid: i64| {
            let mut m = KvMessage::new();
            let mut id = KvMessage::new();
            id.set_num("gameplayer_unique_id", uid)
                .set_num("gameplayer_id", 0);
            m.set_record("gameplayer_id_info", id)
                .set_num("play_time", 90)
                .set_num("rating", 65);
            m
        };
        result.set_list(
            "gameplayer_played_info_list",
            (1..=11).map(played).collect(),
        );
        let mut scorer = KvMessage::new();
        scorer.set_num("gameplayer_unique_id", 9);
        result.set_list("goal_player_list", vec![scorer.clone(), scorer]);
        let (reply, events) = send(&service, world, conn, &result);
        ok(&reply);
        assert_eq!(reply.text("gameend_reason"), Some("NORMAL"));
        kept.extend(events);
    };

    play(&mut world, &mut kept, true);
    let (bonus, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAME_BONUS"),
    );
    kept.extend(events);
    assert_eq!(bonus.num("gain_gp"), Some(2500));
    assert_eq!(bonus.num("gp"), Some(102_500));
    assert_eq!(bonus.text("game_res"), Some("WIN"));
    assert_eq!(bonus.text("is_first_win"), Some("YES"));
    assert_eq!(bonus.text("old_cpu_level"), Some("NORMAL"));
    let (twice, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAME_BONUS"),
    );
    assert_eq!(twice.num("gain_gp"), Some(0), "a bonus is collected once");

    let (exp, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYER_EXPERIENCE"),
    );
    assert_eq!(exp.num("exp_list_num"), Some(11));
    let first = &exp.list("exp_list").unwrap()[0];
    assert_eq!(first.num("exp_match"), Some(150));
    assert_eq!(
        first
            .record("exp_info_prematch")
            .and_then(|l| l.num("level")),
        Some(1)
    );
    let post = first.record("exp_info_postmatch").expect("post");
    assert_eq!(
        (post.num("level"), post.num("exp_current_level")),
        (Some(2), Some(50))
    );

    let (list, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    let cards = list.list("gameplayer_list").unwrap();
    assert_eq!(
        cards[0].num("contract_term"),
        Some(9 * 90),
        "a starter played"
    );
    assert_eq!(cards[0].num("games"), Some(1));
    assert_eq!(
        cards[11].num("contract_term"),
        Some(10 * 90),
        "a substitute did not"
    );
    assert_eq!(cards[8].num("goal"), Some(2));

    play(&mut world, &mut kept, true);
    let (bonus, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAME_BONUS"),
    );
    kept.extend(events);
    assert_eq!(
        bonus.text("new_cpu_level"),
        Some("HARD"),
        "two wins in a row move the ladder up"
    );
    assert_eq!(bonus.text("is_first_win"), Some("NO"));
    play(&mut world, &mut kept, false);
    let (bonus, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAME_BONUS"),
    );
    kept.extend(events);
    assert_eq!(
        (bonus.num("gain_gp"), bonus.text("game_res")),
        (Some(1000), Some("LOSE"))
    );

    let (info, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_COM_MATCH_INFO"),
    );
    let stats = info.record("match_stats").expect("match_stats");
    assert_eq!(
        (
            stats.num("match_num"),
            stats.num("win_num"),
            stats.num("lose_num")
        ),
        (Some(3), Some(2), Some(1))
    );
    assert_eq!(stats.num("contWinMax_num"), Some(2));
    let (menu, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MAINMENU_INFO"),
    );
    assert_eq!(menu.text("cpu_level"), Some("HARD"));
    assert_eq!(menu.num("com_match_num"), Some(3));
    let wdl = |menu: &KvMessage| -> Vec<(i64, String)> {
        menu.list("game_result_wdl")
            .expect("game_result_wdl")
            .iter()
            .map(|r| {
                (
                    r.num("team_id").expect("team_id"),
                    r.text("game_result").expect("game_result").to_string(),
                )
            })
            .collect()
    };
    let results = wdl(&menu);
    assert_eq!(
        results.iter().map(|(_, r)| r.as_str()).collect::<Vec<_>>(),
        ["LOSE", "WIN", "WIN"],
        "newest first"
    );
    assert!(
        results
            .iter()
            .all(|(team, _)| *team > 0 && *team <= 0x3ffff),
        "a COM club's id: 0 shows no mark"
    );

    // The "Last 20 Results" tile's list.
    let mut ask_results = request("CMD_GET_GAMERESULTS");
    ask_results
        .set_text("game_res_type", "MYCLUB")
        .set_num("pesleague_compe_id", 0);
    let (list, _) = send(&service, &mut world, conn, &ask_results);
    ok(&list);
    wire_safe(&list);
    assert_eq!(list.num("rlist_num"), Some(3));
    let rows = list.list("rlist").unwrap();
    let last = &rows[0];
    assert_eq!(last.text("match_category"), Some("MYCLUB_VSCOM"));
    assert_eq!(last.text("gameend_reason"), Some("NORMAL"));
    let players = last.list("player").unwrap();
    let me = players
        .iter()
        .find(|p| p.num("pid") == Some(PID))
        .expect("the requester is in the row");
    let com = players
        .iter()
        .find(|p| p.num("pid") != Some(PID))
        .expect("the COM");
    assert_eq!(
        (me.text("is_com"), com.text("is_com")),
        (Some("NO"), Some("YES"))
    );
    assert_eq!(
        com.text("cpu_level"),
        Some("HARD"),
        "the level that match was played at"
    );
    let my_index = if me.text("side") == Some("HOME") {
        0
    } else {
        1
    };
    let score = last.list("score").unwrap();
    let goals = |i: usize| score[i].num("score_1st").unwrap();
    assert!(
        goals(my_index) < goals(1 - my_index),
        "the loss, from the requester's side"
    );
    let teams = last.array("team").unwrap();
    assert_eq!(teams.len(), 2);
    assert_eq!(
        teams[1 - my_index].as_i64(),
        Some(results[0].0),
        "the strip's crest is the row's opponent"
    );
    let mut everyone = ask_results.clone();
    everyone.set_text("game_res_type", "ALL");
    let (all, _) = send(&service, &mut world, conn, &everyone);
    assert!(
        all.list("rlist").is_none_or(|r| r
            .iter()
            .all(|e| e.text("match_category") != Some("MYCLUB_VSCOM"))),
        "other kinds stay the World's"
    );

    let restarted = logged_in(&config(through_sqlite("vscom", &kept), &econ));
    let again = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_GAMEPLAYERLIST"))
        .unwrap();
    assert_eq!(
        again,
        list_after(&service),
        "cards the same after a restart"
    );
    let menu = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_MAINMENU_INFO"))
        .unwrap();
    assert_eq!(wdl(&menu), results, "the results survive a restart");
}

fn list_after(service: &Pes2021Profile) -> KvMessage {
    service
        .handler()
        .answer(&request("CMD_GET_MYCLUB_GAMEPLAYERLIST"))
        .unwrap()
}

#[test]
fn a_squad_naming_a_card_the_player_does_not_hold_is_refused_and_nothing_changes() {
    let conn = ConnId(0x2021_0e00_0003);
    let econ = economy(enabled());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(ESPIMAS));
    let member = |uid: i64| {
        let mut m = KvMessage::new();
        m.set_num("gameplayer_unique_id", uid)
            .set_num("gameplayer_id", 1);
        m
    };
    let mut save = request("CMD_SET_MYCLUB_SQUAD_GAMEPLAYER");
    save.set_num("squad_id", 1)
        .set_list("member_list", vec![member(1), member(4040)]);
    let (reply, events) = send(&service, &mut world, conn, &save);
    assert_eq!(reply.text(envelope::RESULT), Some("ERR_PLAYERNOTEXIST"));
    assert!(events.is_empty());
    save.set_list("member_list", vec![member(2), member(1)]);
    let (reply, events) = send(&service, &mut world, conn, &save);
    ok(&reply);
    assert_eq!(saved_keys(&events), ["pes2021.myclub.squad.1"]);
    let (main, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MAIN_SQUAD"),
    );
    assert_eq!(main.num("gameplayer_list_num"), Some(2));
}

#[test]
fn an_action_that_would_not_fit_the_store_changes_nothing() {
    let conn = ConnId(0x2021_0e00_0004);
    let econ = economy(enabled());
    let settings = PlayerSettings::default();
    for n in 0..MAX_RECORDS_PER_PLAYER - 3 {
        assert!(settings.save(PID, &format!("pes2021.filler.{n}"), Vec::new()));
    }
    let cfg = config(settings.clone(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let (reply, events) = send(&service, &mut world, conn, &create(ESPIMAS));
    assert_eq!(reply.text(envelope::RESULT), Some("ERR_TOOMANYRECORDS"));
    assert!(events.is_empty());
    assert!(
        settings.get(PID, "pes2021.myclub.team").is_none(),
        "not even the team was kept"
    );
    assert!(settings.get(PID, "pes2021.myclub.wallet").is_none());
}

#[test]
fn a_reset_clears_the_economy_and_a_new_club_is_granted_again() {
    let conn = ConnId(0x2021_0e00_0005);
    let econ = economy(enabled());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(ESPIMAS));
    let (list, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    let loan = &list.list("gameplayer_list").unwrap()[18];
    assert_eq!(
        loan.text("is_rental"),
        Some("YES"),
        "no loan chosen still leaves one in the reserves"
    );
    let (reply, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_RESET_MYCLUB_TEAM"),
    );
    ok(&reply);
    assert!(
        saved_keys(&events)
            .iter()
            .any(|k| k == "pes2021.myclub.cards.0"),
        "the inventory is written out empty"
    );
    let (list, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    assert_eq!(list.num("gameplayer_list_num"), Some(0));
    let wire = pes_proto::kv2021::decode(&pes_proto::kv2021::encode_body(&list)).unwrap();
    assert!(
        wire.get("gameplayer_list").is_none(),
        "an empty list is left out"
    );
    send(&service, &mut world, conn, &create(KELSEN));
    let (list, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    let first = list.list("gameplayer_list").unwrap()[0].num("gameplayer_unique_id");
    assert_eq!(
        first,
        Some(20),
        "ids are never reused: the first club held 18 and a loan"
    );
}

#[test]
fn a_full_inventory_encodes_and_reads_back_whole() {
    let econ = economy(enabled());
    let settings = PlayerSettings::default();
    let mut book = Book::load(&settings, PID);
    book.wallet.progress = "PROGRESS_CONTINUE_MYCLUB".into();
    let ids: Vec<i64> = econ.catalogue.players.keys().copied().collect();
    for n in 0..300 {
        book.add_card(ids[n % ids.len()], 10, Source::Starter, 0);
    }
    assert!(settings.save_all(PID, &book.changes()));
    let cfg = config(settings, &econ);
    let service = logged_in(&cfg);
    let reply = service
        .handler()
        .answer(&request("CMD_GET_MYCLUB_GAMEPLAYERLIST"))
        .unwrap();
    wire_safe(&reply);
    let cipher = pes_proto::LoginCipher::pes2013().unwrap();
    let frames =
        envelope::encode_frames_for(envelope::BodyFormat::of(Title::Pes2021), &cipher, &reply);
    assert!(!frames.is_empty());
    let body = pes_proto::kv2021::encode_body(&reply);
    let back = pes_proto::kv2021::decode(&body).expect("decodes");
    assert_eq!(back.list("gameplayer_list").map(<[_]>::len), Some(300));
    assert_eq!(back.num("gameplayer_list_num"), Some(300));
}

#[test]
fn without_the_economy_nothing_new_is_claimed() {
    let cfg = Pes2021Config::default();
    let service = profile(Title::Pes2021, &cfg);
    for command in [
        "CMD_GET_MYCLUB_GAMEPLAYERLIST",
        "CMD_GET_MYCLUB_VSCOM_OPPONENT",
        "CMD_GET_MYCLUB_GAME_BONUS",
    ] {
        let reply = service
            .handler()
            .answer(&request(command))
            .expect("acknowledged by the schema");
        assert!(
            reply.get("gameplayer_list_max").is_none() && reply.get("team_data").is_none(),
            "{command}"
        );
    }
    // PES 2017's cards are not read; it keeps today's behaviour even when a
    // deployment enables the economy.
    let econ = economy(enabled());
    let p17 = profile(Title::Pes2017, &config(PlayerSettings::default(), &econ));
    let reply = p17
        .handler()
        .answer(&request("CMD_GET_MYCLUB_USER_INFO"))
        .expect("answered");
    assert!(reply.get("progress_status").is_none());
}

/// PES 2017 ends a myClub season on a division reply with no matches left,
/// promotes on one with no threshold, and then enters myClub again for ever
/// (OBSERVED on a bare reply).
#[test]
fn a_pes2017_myclub_division_has_its_whole_season_left() {
    for cfg in [
        Pes2021Config::default(),
        config(PlayerSettings::default(), &economy(enabled())),
    ] {
        let p17 = profile(Title::Pes2017, &cfg);
        let mut ask = request("CMD_GET_MYCLUB_DIVISION_INFO");
        ask.set_text("is_season_end", "NO");
        let reply = p17.handler().answer(&ask).expect("answered");
        ok(&reply);
        wire_safe(&reply);
        let entries = reply
            .list("division_info")
            .expect("a list, not a record (READ)");
        assert_eq!(entries.len(), 2);
        let info = &entries[0];
        assert_eq!(info.text("division"), Some("D12"));
        assert!(info.num("other_match_num").unwrap() > 0);
        assert!(info.num("promotion_point").unwrap() > 0);
        assert_eq!(
            info.record("match_record").and_then(|r| r.num("win_count")),
            Some(0)
        );
    }
    let p21 = profile(Title::Pes2021, &Pes2021Config::default());
    assert!(
        p21.handler()
            .answer(&request("CMD_GET_MYCLUB_DIVISION_INFO"))
            .is_none_or(|r| r.get("division_info").is_none()),
        "not a PES 2021 command"
    );
}

fn with_agents() -> MyclubConfig {
    use pes_era_keyvalue::pes2021_myclub_config::{AgentConfig, PoolConfig, Rates};
    let mut c = enabled();
    c.pools.push(PoolConfig {
        name: "all".into(),
        ..Default::default()
    });
    let agent = |id: i64, gp: i64, coins: i64, draws: i64, limit: i64| AgentConfig {
        id,
        name: format!("Agent {id}"),
        kind: "SA_SINGLE".into(),
        pool: "all".into(),
        gp,
        coins,
        draws,
        rates: Rates {
            bronze: 1,
            ..Default::default()
        },
        limit,
        ..Default::default()
    };
    c.agents = vec![
        agent(1, 10_000, 100, 2, 0),
        agent(2, 5_000, 0, 1, 1),
        agent(3, 0, 50, 1, 0),
    ];
    c
}

fn ask(command: &str, set: impl FnOnce(&mut KvMessage)) -> KvMessage {
    let mut m = request(command);
    set(&mut m);
    m
}

fn result_of(reply: &KvMessage) -> Option<&str> {
    reply.text(envelope::RESULT)
}

/// The new-club tutorial swaps the loan with the squad's goalkeeper: it
/// walks the squad's cards and selects one whose registered position
/// (parameter 0) is GK (READ, `0x140e18790`). The client then saves the
/// squad with the loan where that keeper was and the keeper out (OBSERVED).
/// The offers are goalkeepers, so the goalkeeper's slot keeps one.
#[test]
fn the_tutorial_swap_puts_the_loan_in_goal_because_every_loan_offered_is_a_goalkeeper() {
    use pes_era_keyvalue::pes2021_myclub_catalogue::is_goalkeeper;
    let conn = ConnId(0x2021_0e00_0030);
    let econ = economy(enabled());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let keeper = |gid: i64| is_goalkeeper(&econ.catalogue.players[&gid]);

    let (rentals, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_DEFAULT_RENTAL_GAMEPLAYERLIST"),
    );
    let offered: Vec<i64> = rentals
        .list("rental_gameplayer_list")
        .unwrap()
        .iter()
        .filter_map(|o| o.record("gameplayer").and_then(|g| g.num("gameplayer_id")))
        .collect();
    assert!(
        !offered.is_empty() && offered.iter().all(|g| keeper(*g)),
        "every loan is a goalkeeper: {offered:?}"
    );

    let mut with_loan = create(VALENY);
    with_loan.set_num("rental_gameplayer_id", offered[1]);
    ok(&send(&service, &mut world, conn, &with_loan).0);
    let (main, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MAIN_SQUAD"),
    );
    let members = main
        .record("squad")
        .and_then(|s| s.list("member_list"))
        .expect("members")
        .to_vec();
    let gid = |m: &KvMessage| m.num("gameplayer_id").unwrap();
    assert!(
        keeper(gid(&members[0])),
        "slot 0, the goalkeeper's, holds one"
    );

    // What the client sends after the swap: the member it selected replaced
    // by the loan, uid 19, in the same slot.
    let slot = members
        .iter()
        .position(|m| keeper(gid(m)))
        .expect("the tutorial finds a goalkeeper");
    let mut swapped: Vec<KvMessage> = members.clone();
    let mut loan = KvMessage::new();
    loan.set_num("gameplayer_unique_id", 19)
        .set_num("gameplayer_id", offered[1]);
    swapped[slot] = loan;
    let mut save = request("CMD_SET_MYCLUB_SQUAD_GAMEPLAYER");
    save.set_num("squad_id", 1).set_list("member_list", swapped);
    ok(&send(&service, &mut world, conn, &save).0);
    let (main, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MAIN_SQUAD"),
    );
    let after = main
        .record("squad")
        .and_then(|s| s.list("member_list"))
        .expect("members")
        .to_vec();
    assert_eq!(after[slot].num("gameplayer_unique_id"), Some(19));
    assert!(
        keeper(gid(&after[0])),
        "the goalkeeper's slot still holds a goalkeeper"
    );
}

/// A starter squad drawn from a pool puts a goalkeeper in slot 0 and any
/// other keeper drawn at the end of the bench.
#[test]
fn a_starter_squad_drawn_from_a_pool_starts_with_a_goalkeeper() {
    use pes_era_keyvalue::pes2021_myclub_catalogue::is_goalkeeper;
    use pes_era_keyvalue::pes2021_myclub_config::PoolConfig;
    let mut c = enabled();
    c.pools.push(PoolConfig {
        name: "all".into(),
        ..Default::default()
    });
    c.starter.pool = "all".into();
    let econ = economy(c);
    let keeper = |gid: i64| is_goalkeeper(&econ.catalogue.players[&gid]);
    for _ in 0..20 {
        let squad = pes_era_keyvalue::pes2021_myclub_economy::starter_ids(&econ);
        assert_eq!(squad.len(), 18);
        assert!(keeper(squad[0]), "{squad:?}");
        let first_other = squad[1..].iter().position(|g| keeper(*g)).unwrap_or(17);
        assert!(
            squad[1 + first_other..].iter().all(|g| keeper(*g)),
            "extra keepers sit at the end: {squad:?}"
        );
    }
}

#[test]
fn a_priced_agent_gets_a_tile_and_its_draw_rates_are_checked_once_seen() {
    let conn = ConnId(0x2021_0e00_0016);
    let econ = economy(with_agents());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    kept.extend(send(&service, &mut world, conn, &create(ESPIMAS)).1);
    // Past the new-club tutorial, whose agent step offers its own agent alone.
    let mut done = request("CMD_SEND_MYCLUB_PROGRESS_STATUS");
    done.set_text("status", "PROGRESS_INFO_MYCLUB");
    kept.extend(send(&service, &mut world, conn, &done).1);

    let flags = |market: &KvMessage, n: usize| {
        let agent = market.list("market_agent_list").unwrap()[n]
            .record("agent")
            .unwrap()
            .clone();
        (
            agent.text("is_buy_gp_pes_point").map(str::to_string),
            agent.text("is_draw_checked").map(str::to_string),
        )
    };
    let (market, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MARKET_AGENTLIST"),
    );
    assert_eq!(
        flags(&market, 0),
        (Some("YES".into()), Some("NO".into())),
        "priced, rates not yet seen"
    );
    assert_eq!(
        flags(&market, 2).0.as_deref(),
        Some("YES"),
        "coins alone is a price"
    );

    let rates = ask("CMD_GET_MYCLUB_AGENT_DRAW_RATE", |m| {
        m.set_num("agent_id", 1);
    });
    let (rate, events) = send(&service, &mut world, conn, &rates);
    ok(&rate);
    kept.extend(events);
    let main = rate.record("main").expect("the main table");
    let table: Vec<i64> = main
        .array("rate_table")
        .unwrap()
        .iter()
        .filter_map(|v| v.as_i64())
        .collect();
    assert_eq!(
        table,
        vec![0, 100_000, 0, 0, 0],
        "bronze only, white to black, 100% as 100000"
    );
    let players: Vec<i64> = main
        .array("rate_player_num")
        .unwrap()
        .iter()
        .filter_map(|v| v.as_i64())
        .collect();
    assert_eq!(players.len(), 5);
    assert_eq!(players.iter().sum::<i64>(), players[1]);

    let (market, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MARKET_AGENTLIST"),
    );
    assert_eq!(flags(&market, 0).1.as_deref(), Some("YES"));
    assert_eq!(flags(&market, 1).1.as_deref(), Some("NO"), "per agent");
    let restarted = logged_in(&config(through_sqlite("checked", &kept), &econ));
    let back = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_MARKET_AGENTLIST"))
        .unwrap();
    assert_eq!(
        flags(&back, 0).1.as_deref(),
        Some("YES"),
        "kept across a restart"
    );

    let unknown = ask("CMD_GET_MYCLUB_AGENT_DRAW_RATE", |m| {
        m.set_num("agent_id", 99);
    });
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &unknown).0),
        Some("ERR_REFUSED")
    );
}

#[test]
fn agents_sign_players_for_gp_or_coins_within_their_limits() {
    let conn = ConnId(0x2021_0e00_0006);
    let econ = economy(with_agents());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    kept.extend(send(&service, &mut world, conn, &create(ESPIMAS)).1);
    // Past the new-club tutorial, whose agent step offers its own agent alone.
    let mut done = request("CMD_SEND_MYCLUB_PROGRESS_STATUS");
    done.set_text("status", "PROGRESS_INFO_MYCLUB");
    kept.extend(send(&service, &mut world, conn, &done).1);

    let (market, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MARKET_AGENTLIST"),
    );
    assert_eq!(market.num("market_agent_list_num"), Some(3));
    let first = &market.list("market_agent_list").unwrap()[0];
    assert_eq!(
        first.record("agent").and_then(|a| a.text("type")),
        Some("SA_SINGLE")
    );
    assert_eq!(
        (first.num("gp"), first.num("pes_point")),
        (Some(10_000), Some(100))
    );

    let pool_of_one = ask("CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST", |m| {
        m.set_num("agent_id", 1);
    });
    let (pool, _) = send(&service, &mut world, conn, &pool_of_one);
    assert_eq!(pool.num("gameplayer_list_num"), Some(88), "4 clubs of 22");

    let draw = ask("CMD_USE_MYCLUB_AGENT", |m| {
        m.set_num("agent_id", 1).set_text("use_pes_point", "NO");
    });
    let (drawn, events) = send(&service, &mut world, conn, &draw);
    ok(&drawn);
    kept.extend(events);
    assert_eq!(drawn.num("gameplayer_list_num"), Some(2));
    assert_eq!(
        drawn.list("gameplayer_list").unwrap()[0].num("gameplayer_unique_id"),
        Some(20)
    );
    assert_eq!(
        (drawn.num("gp"), drawn.num("pes_point")),
        (Some(90_000), Some(0))
    );

    let once = ask("CMD_USE_MYCLUB_AGENT", |m| {
        m.set_num("agent_id", 2);
    });
    let (first_use, events) = send(&service, &mut world, conn, &once);
    ok(&first_use);
    kept.extend(events);
    let (again, events) = send(&service, &mut world, conn, &once);
    assert_eq!(result_of(&again), Some("ERR_REFUSED"), "a limit of one");
    assert!(events.is_empty());

    let coins_only = |coins: &str| {
        let mut m = request("CMD_USE_MYCLUB_AGENT");
        m.set_num("agent_id", 3).set_text("use_pes_point", coins);
        m
    };
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &coins_only("NO")).0),
        Some("ERR_REFUSED")
    );
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &coins_only("YES")).0),
        Some("ERR_INSUFFICIENT_PES_POINT"),
        "the client's own dialog when the balance is short"
    );

    let (list, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    assert_eq!(list.num("gameplayer_list_num"), Some(22));
    let (market, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MARKET_AGENTLIST"),
    );
    assert_eq!(
        market.list("market_agent_list").unwrap()[1].num("use_count"),
        Some(1)
    );
    let restarted = logged_in(&config(through_sqlite("agents", &kept), &econ));
    let back = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_GAMEPLAYERLIST"))
        .unwrap();
    assert_eq!(back, list, "the same after a restart");
    let refused = restarted.handler().answer(&once).unwrap();
    assert_eq!(
        result_of(&refused),
        Some("ERR_REFUSED"),
        "the use count survived the restart"
    );

    let mut small = with_agents();
    small.inventory_max = 20;
    let econ = economy(small);
    let cfg = config(PlayerSettings::default(), &econ);
    let conn = ConnId(0x2021_0e00_0007);
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(ESPIMAS));
    let (full, events) = send(&service, &mut world, conn, &draw);
    assert_eq!(result_of(&full), Some("ERR_TOOMANYRECORDS"));
    assert!(events.is_empty());
}

#[test]
fn the_tutorial_agent_is_offered_alone_at_its_step_and_is_free_in_coins_once() {
    let conn = ConnId(0x2021_0e00_0017);
    let econ = economy(with_agents());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    kept.extend(send(&service, &mut world, conn, &create(ESPIMAS)).1);
    let ids = |market: &KvMessage| -> Vec<i64> {
        market
            .list("market_agent_list")
            .unwrap()
            .iter()
            .map(|m| m.record("agent").unwrap().num("agent_id").unwrap())
            .collect()
    };
    let (market, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MARKET_AGENTLIST"),
    );
    assert_eq!(
        ids(&market),
        vec![900_001],
        "at the squad step, which the tutorial can skip without telling the server"
    );

    let mut progress = request("CMD_SEND_MYCLUB_PROGRESS_STATUS");
    progress.set_text("status", "PROGRESS_MEMBER_CHANGE");
    kept.extend(send(&service, &mut world, conn, &progress).1);
    let (market, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MARKET_AGENTLIST"),
    );
    assert_eq!(ids(&market), vec![900_001], "the tutorial agent alone");
    let only = &market.list("market_agent_list").unwrap()[0];
    let agent = only.record("agent").unwrap();
    assert_eq!(
        (
            agent.text("name"),
            agent.text("type"),
            agent.text("is_buy_gp_pes_point")
        ),
        (Some("Special Agent"), Some("SA_SINGLE"), Some("YES"))
    );
    assert_eq!(
        (
            only.num("gp"),
            only.num("pes_point"),
            only.num("limit_count")
        ),
        (Some(10_000), Some(0), Some(1))
    );
    let now = pes_era_keyvalue::competitions::now();
    let end = only.num("agent_end_time").unwrap();
    assert!(
        end > now && end <= now + 7 * 86_400 && end % (7 * 86_400) == 0,
        "the end of this week's rotation"
    );

    let rates = ask("CMD_GET_MYCLUB_AGENT_DRAW_RATE", |m| {
        m.set_num("agent_id", 900_001);
    });
    ok(&send(&service, &mut world, conn, &rates).0);
    let by_gp = ask("CMD_USE_MYCLUB_AGENT", |m| {
        m.set_num("agent_id", 900_001)
            .set_text("use_pes_point", "NO");
    });
    let by_coins = ask("CMD_USE_MYCLUB_AGENT", |m| {
        m.set_num("agent_id", 900_001)
            .set_text("use_pes_point", "YES");
    });
    let (drawn, events) = send(&service, &mut world, conn, &by_coins);
    ok(&drawn);
    kept.extend(events);
    assert_eq!(drawn.num("gameplayer_list_num"), Some(1));
    assert_eq!(
        (drawn.num("gp"), drawn.num("pes_point")),
        (Some(100_000), Some(0)),
        "nothing spent"
    );
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &by_coins).0),
        Some("ERR_REFUSED"),
        "once"
    );
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &by_gp).0),
        Some("ERR_REFUSED"),
        "once, in either currency"
    );

    let (market, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MARKET_AGENTLIST"),
    );
    assert_eq!(ids(&market), vec![1, 2, 3], "used: back to the market");
    for m in market.list("market_agent_list").unwrap() {
        assert_eq!(
            m.num("agent_end_time"),
            Some(end),
            "every agent ends with the rotation"
        );
    }
    let restarted = logged_in(&config(through_sqlite("tutorial-agent", &kept), &econ));
    let back = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_MARKET_AGENTLIST"))
        .unwrap();
    assert_eq!(ids(&back), vec![1, 2, 3], "the use survived a restart");
}

#[test]
fn contracts_renew_cards_sell_and_managers_are_bought_renewed_and_sold() {
    let conn = ConnId(0x2021_0e00_0008);
    let econ = economy(with_agents());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(ESPIMAS));
    let cards = |command: &str, uids: &[i64]| {
        let mut m = request(command);
        m.set_num_array("gameplayer_unique_id_list", uids);
        m
    };

    let (renewed, _) = send(
        &service,
        &mut world,
        conn,
        &cards("CMD_EXTEND_MYCLUB_GAMEPLAYER", &[1, 2]),
    );
    ok(&renewed);
    assert_eq!(
        renewed.num("gp"),
        Some(100_000 - 2 * 600),
        "bronze at level 1"
    );
    assert_eq!(
        renewed.list("contract_term_list").unwrap()[1].num("contract_term"),
        Some(20 * 90)
    );

    let sell = |uids: &[i64]| cards("CMD_SELL_MYCLUB_GAMEPLAYER", uids);
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &sell(&[1])).0),
        Some("ERR_REFUSED"),
        "in a squad"
    );
    let draw = ask("CMD_USE_MYCLUB_AGENT", |m| {
        m.set_num("agent_id", 2);
    });
    ok(&send(&service, &mut world, conn, &draw).0);
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &sell(&[19])).0),
        Some("ERR_REFUSED"),
        "the loan"
    );
    ok(&send(
        &service,
        &mut world,
        conn,
        &cards("CMD_SET_MYCLUB_PROTECTED_ENABLE", &[20]),
    )
    .0);
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &sell(&[20])).0),
        Some("ERR_REFUSED"),
        "protected"
    );
    ok(&send(
        &service,
        &mut world,
        conn,
        &cards("CMD_SET_MYCLUB_PROTECTED_DISABLE", &[20]),
    )
    .0);
    let (sold, _) = send(&service, &mut world, conn, &sell(&[20]));
    ok(&sold);
    assert_eq!(sold.num("gain_gp"), Some(1000));
    assert_eq!(sold.num("gp"), Some(100_000 - 1200 - 5000 + 1000));
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &sell(&[20])).0),
        Some("ERR_PLAYERNOTEXIST")
    );

    let (market, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MARKET_COACHLIST"),
    );
    assert_eq!(market.num("market_coach_list_num"), Some(3));
    assert!(market.num("end_time") > market.num("now_time"));
    let available = |id: i64| {
        let mut m = request("CMD_GET_MYCLUB_IS_MARKET_COACH_AVAILABLE");
        m.set_num("coach_id", id);
        m
    };
    assert_eq!(
        send(&service, &mut world, conn, &available(ESPIMAS))
            .0
            .text("is_get"),
        Some("NO"),
        "already held"
    );
    assert_eq!(
        send(&service, &mut world, conn, &available(VALENY))
            .0
            .text("is_get"),
        Some("YES")
    );
    let buy = ask("CMD_BUY_MYCLUB_MARKET_COACH", |m| {
        m.set_num("coach_id", VALENY)
            .set_text("use_pes_point", "NO");
    });
    let (bought, _) = send(&service, &mut world, conn, &buy);
    ok(&bought);
    assert_eq!(
        bought
            .record("coach")
            .and_then(|c| c.num("coach_unique_id")),
        Some(2)
    );
    let gp = bought.num("gp").unwrap();
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &buy).0),
        Some("ERR_TEAM_COACH_DUPLICATE")
    );
    let renew = ask("CMD_EXTEND_MYCLUB_COACH", |m| {
        m.set_num("coach_unique_id", 2);
    });
    let (extended, _) = send(&service, &mut world, conn, &renew);
    assert_eq!(
        (extended.num("contract_term"), extended.num("gp")),
        (Some(20), Some(gp - 2000))
    );
    let sell_coach = |uid: i64| {
        let mut m = request("CMD_SELL_MYCLUB_COACH");
        m.set_num("coach_unique_id", uid);
        m
    };
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &sell_coach(1)).0),
        Some("ERR_REFUSED"),
        "the squad's manager"
    );
    let (sold, _) = send(&service, &mut world, conn, &sell_coach(2));
    assert_eq!(
        (sold.num("gain_gp"), sold.num("gp")),
        (Some(10_000), Some(gp - 2000 + 10_000))
    );
    let (held, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_COACHLIST"),
    );
    assert_eq!(held.num("coach_list_num"), Some(1));
}

#[test]
fn an_online_myclub_result_is_credited_once_and_only_after_a_myclub_search() {
    let conn = ConnId(0x2021_0e00_0009);
    let econ = economy(enabled());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    kept.extend(send(&service, &mut world, conn, &create(ESPIMAS)).1);
    let search = |kind: &str| {
        let mut m = request("CMD_START_MATCHING");
        m.set_text("matching_type", kind);
        service.handler().answer(&m);
    };
    let result = |home: i64, away: i64| {
        let mut m = request("CMD_SEND_GAME_RESULT");
        m.set_text("side", "AWAY")
            .set_num("home_score", home)
            .set_num("away_score", away);
        m.set_num("home_team_id", 101).set_num("away_team_id", 102);
        m
    };

    search("OC_QUICK");
    let (_, events) = send(&service, &mut world, conn, &result(0, 2));
    assert!(
        !saved_keys(&events)
            .iter()
            .any(|k| k.starts_with("pes2021.myclub.")),
        "a quick match pays nothing"
    );

    search("MYCLUB_RANK");
    let (_, events) = send(&service, &mut world, conn, &result(0, 2));
    let keys = saved_keys(&events);
    assert!(
        keys.iter().any(|k| k == "pes2021.myclub.wallet"),
        "{keys:?}"
    );
    kept.extend(events);
    let (bonus, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAME_BONUS"),
    );
    kept.extend(events);
    assert_eq!(
        (bonus.num("gain_gp"), bonus.text("game_res")),
        (Some(3750), Some("WIN")),
        "a win at the online factor"
    );
    assert_eq!(bonus.num("match_num"), Some(1));
    assert_eq!(
        bonus.text("old_cpu_level"),
        bonus.text("new_cpu_level"),
        "the COM ladder does not move"
    );

    let (_, events) = send(&service, &mut world, conn, &result(3, 0));
    assert!(
        !saved_keys(&events)
            .iter()
            .any(|k| k.starts_with("pes2021.myclub.")),
        "one result per search"
    );

    let (list, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    let cards = list.list("gameplayer_list").unwrap();
    assert_eq!(
        (
            cards[10].num("contract_term"),
            cards[11].num("contract_term")
        ),
        (Some(9 * 90), Some(10 * 90)),
        "the first eleven played"
    );
    let restarted = logged_in(&config(through_sqlite("online", &kept), &econ));
    let info = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_USER_INFO"))
        .unwrap();
    assert_eq!(info.num("gp"), Some(100_000 + 3750));
    let menu = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_MAINMENU_INFO"))
        .unwrap();
    let strip = menu.list("game_result_wdl").expect("the win is listed");
    assert_eq!(strip.len(), 1, "a quick match is not a myClub result");
    assert_eq!(
        (strip[0].num("team_id"), strip[0].text("game_result")),
        (Some(101), Some("WIN")),
        "the away player's opponent is home"
    );
    let mut ask = request("CMD_GET_GAMERESULTS");
    ask.set_text("game_res_type", "MYCLUB");
    let rows = restarted.handler().answer(&ask).unwrap();
    let row = &rows.list("rlist").unwrap()[0];
    let players = row.list("player").unwrap();
    assert_eq!(
        players[1].num("pid"),
        Some(PID),
        "the requester played away"
    );
    assert!(players.iter().all(|p| p.text("is_com") == Some("NO")));
    assert_eq!(row.text("match_category"), Some("MYCLUB_RANK_MATCH"));
    let score = row.list("score").unwrap();
    assert_eq!(
        (score[0].num("score_1st"), score[1].num("score_1st")),
        (Some(0), Some(2))
    );
}

/// A client with a leftover vs COM result sends it while entering myClub,
/// before it has a club; a refusal there stops the entry (C_UZNR_0095).
#[test]
fn a_vscom_result_before_any_club_is_acknowledged() {
    let conn = ConnId(0x2021_0e00_0009);
    let econ = economy(enabled());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut result = request("CMD_SET_MYCLUB_VSCOM_GAMERESULT");
    result
        .set_text("winner_side", "WINNER_HOME")
        .set_text("gameend_reason", "NORMAL");
    let (reply, _) = send(&service, &mut world, conn, &result);
    ok(&reply);
    assert_eq!(
        reply.record("player_data").and_then(|d| d.num("pid")),
        Some(PID)
    );
}

/// The client resends its last vs COM result on every entry to myClub; only
/// the first report for an issued opponent is paid.
#[test]
fn a_resent_vscom_result_is_acknowledged_and_not_paid_again() {
    let conn = ConnId(0x2021_0e00_000a);
    let econ = economy(enabled());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(ESPIMAS));
    let (opponent, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_VSCOM_OPPONENT"),
    );
    let side = own_side(&opponent);
    let mut result = request("CMD_SET_MYCLUB_VSCOM_GAMERESULT");
    result
        .set_text("winner_side", &format!("WINNER_{side}"))
        .set_text("gameend_reason", "NORMAL");
    let (first, _) = send(&service, &mut world, conn, &result);
    ok(&first);
    let (bonus, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAME_BONUS"),
    );
    let gp = bonus.num("gp").expect("gp");
    assert!(bonus.num("gain_gp").unwrap_or(0) > 0);

    let (again, _) = send(&service, &mut world, conn, &result);
    ok(&again);
    let (bonus, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAME_BONUS"),
    );
    assert_eq!(bonus.num("gain_gp"), Some(0), "a resend pays nothing");
    let (info, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_USER_INFO"),
    );
    assert_eq!(info.num("gp"), Some(gp));
}

/// `side` in the opponent reply is the COM's: a player who loses as the away
/// team is not paid a win (OBSERVED 2026-10-06: `side` `HOME`, the player
/// away, `team` `[opponent, own]`, `winner_side` `WINNER_HOME` for a 0-2
/// loss), and the result's `team` list decides the player's side when the
/// opponent's club is in it.
#[test]
fn a_vscom_result_is_judged_from_the_players_side_not_the_coms() {
    let lose_as = |conn: ConnId, with_team: bool| {
        let econ = economy(enabled());
        let cfg = config(PlayerSettings::default(), &econ);
        let (mut world, service) = login(&cfg, conn);
        send(&service, &mut world, conn, &create(ESPIMAS));
        let (opponent, _) = send(
            &service,
            &mut world,
            conn,
            &request("CMD_GET_MYCLUB_VSCOM_OPPONENT"),
        );
        let com = opponent.text("side").expect("a side").to_string();
        let club = opponent.num("base_team_id").expect("base_team_id");
        let mut result = request("CMD_SET_MYCLUB_VSCOM_GAMERESULT");
        result
            .set_text("winner_side", &format!("WINNER_{com}"))
            .set_text("gameend_reason", "NORMAL_END");
        if with_team {
            let own = 174;
            let teams = if com == "HOME" {
                [club, own]
            } else {
                [own, club]
            };
            result.set_array("team", teams.iter().map(|t| KvValue::Number(*t)).collect());
        }
        let (reply, _) = send(&service, &mut world, conn, &result);
        ok(&reply);
        let mine = if com == "HOME" { "AWAY" } else { "HOME" };
        assert_eq!(
            reply.record("player_data").and_then(|d| d.text("side")),
            Some(mine)
        );
        let (bonus, _) = send(
            &service,
            &mut world,
            conn,
            &request("CMD_GET_MYCLUB_GAME_BONUS"),
        );
        assert_eq!(bonus.text("game_res"), Some("LOSE"), "the COM won");
    };
    lose_as(ConnId(0x2021_0e00_0b01), true);
    lose_as(ConnId(0x2021_0e00_0b02), false);
}

/// A request with `scout_list` as the client sends it: one held scout per
/// slot, `count` 1.
fn with_scouts(command: &str, list: &[KvMessage]) -> KvMessage {
    let set: Vec<KvMessage> = list
        .iter()
        .map(|s| {
            let mut s = s.clone();
            s.set_num("count", 1);
            s
        })
        .collect();
    let mut m = request(command);
    m.set_num("scout_list_num", set.len() as i64);
    m.set_list("scout_list", set);
    m
}

#[test]
fn the_tutorial_scouts_narrow_to_one_player_who_is_signed_and_a_match_leaves_a_scout_to_sell() {
    let conn = ConnId(0x2021_0e00_0021);
    let econ = economy(enabled());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    let (reply, events) = send(&service, &mut world, conn, &create(ESPIMAS));
    ok(&reply);
    assert!(
        saved_keys(&events)
            .iter()
            .any(|k| k == "pes2021.myclub.scouts"),
        "the gift is kept with the club"
    );
    kept.extend(events);

    let (held, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_SCOUTLIST"),
    );
    ok(&held);
    assert!(events.is_empty(), "granted once, at creation");
    assert_eq!(
        held.num("scout_list_num"),
        Some(3),
        "three stacks: the set screen leaves the tutorial with fewer"
    );
    let list = held.list("scout_list").unwrap().to_vec();
    let skill = |s: &KvMessage| {
        (
            s.record("skill")
                .unwrap()
                .text("skill_category")
                .unwrap()
                .to_string(),
            s.record("skill").unwrap().num("skill_id").unwrap(),
        )
    };
    assert_eq!(skill(&list[0]), (String::from("SPECIAL"), 0));
    assert_eq!(skill(&list[1]), (String::from("TEAM"), 101));
    assert_eq!(
        skill(&list[2]),
        (String::from("SPECIAL_AGENT"), 0),
        "the Scout List takes one scout of each category into a set"
    );
    assert_eq!(
        list.iter()
            .map(|s| s.num("grade").unwrap())
            .collect::<Vec<_>>(),
        [3, 2, 1]
    );
    assert!(list
        .iter()
        .all(|s| s.num("count") == Some(1) && s.get("rate").is_none()));
    assert_eq!(list[1].num("sell_gp"), Some(300));
    let (menu, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MAINMENU_INFO"),
    );
    assert_eq!(menu.num("scount_num"), Some(3));

    // The tutorial agent moves the server to the scout step with the client.
    let mut progress = request("CMD_SEND_MYCLUB_PROGRESS_STATUS");
    progress.set_text("status", "PROGRESS_MEMBER_CHANGE");
    kept.extend(send(&service, &mut world, conn, &progress).1);
    let agent = ask("CMD_USE_MYCLUB_AGENT", |m| {
        m.set_num("agent_id", 900_001)
            .set_text("use_pes_point", "YES");
    });
    let (drawn, events) = send(&service, &mut world, conn, &agent);
    ok(&drawn);
    kept.extend(events);
    assert_ne!(
        drawn.list("gameplayer_list").unwrap()[0].num("gameplayer_id"),
        Some(101_021),
        "kept for the Special Scout"
    );
    let (info, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_USER_INFO"),
    );
    assert_eq!(info.text("progress_status"), Some("PROGRESS_SCOUT_SETTING"));

    // One club scout reaches the club, less who is held; the three, one player.
    let (one, _) = send(
        &service,
        &mut world,
        conn,
        &with_scouts(
            "CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_SCOUT",
            &list[1..2],
        ),
    );
    ok(&one);
    let n = one.num("gameplayer_list_num").unwrap();
    assert!(n > 1 && n <= 22, "{n}");
    assert!(one
        .list("gameplayer_list")
        .unwrap()
        .iter()
        .all(|p| p.num("team_id") == Some(101) && p.text("is_draw") == Some("NO")));
    let (three, _) = send(
        &service,
        &mut world,
        conn,
        &with_scouts("CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_SCOUT", &list),
    );
    ok(&three);
    assert_eq!(three.num("gameplayer_list_num"), Some(1));
    assert_eq!(
        three.list("gameplayer_list").unwrap()[0].num("gameplayer_id"),
        Some(101_021)
    );
    let rate = three.record("rate").expect("rate");
    assert_eq!(
        rate.get("rate_table"),
        Some(&KvValue::Array(
            [0, 100_000, 0, 0, 0].map(KvValue::Number).to_vec()
        )),
        "one candidate is certain"
    );
    let mut simulated = list[1].clone();
    simulated.set_num("agent_id", -1);
    let (sim, _) = send(
        &service,
        &mut world,
        conn,
        &with_scouts(
            "CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_SCOUT",
            &[simulated.clone()],
        ),
    );
    assert_eq!(
        sim.num("gameplayer_list_num"),
        Some(n),
        "a simulated club scout reaches the same players"
    );

    let (signed, events) = send(
        &service,
        &mut world,
        conn,
        &with_scouts("CMD_USE_MYCLUB_SCOUT", &list),
    );
    ok(&signed);
    kept.extend(events);
    let card = signed.record("gameplayer").expect("the signed card");
    assert_eq!(card.num("gameplayer_id"), Some(101_021));
    assert_eq!(card.record("level_info").unwrap().num("level"), Some(1));
    let (info, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_USER_INFO"),
    );
    assert_eq!(
        info.text("progress_status"),
        Some("PROGRESS_INFO_MYCLUB"),
        "where the client put itself"
    );
    let (empty, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_SCOUTLIST"),
    );
    assert_eq!(empty.num("scout_list_num"), Some(0));
    assert_eq!(
        result_of(
            &send(
                &service,
                &mut world,
                conn,
                &with_scouts("CMD_USE_MYCLUB_SCOUT", &list)
            )
            .0
        ),
        Some("ERR_NOTFOUND"),
        "used up"
    );
    assert_eq!(
        result_of(
            &send(
                &service,
                &mut world,
                conn,
                &with_scouts("CMD_USE_MYCLUB_SCOUT", &[simulated])
            )
            .0
        ),
        Some("ERR_NOTFOUND"),
        "a simulation signs no one"
    );

    // A vs COM match leaves a scout, shown with the bonus and then held.
    let (opponent, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_VSCOM_OPPONENT"),
    );
    kept.extend(events);
    let mut result = request("CMD_SET_MYCLUB_VSCOM_GAMERESULT");
    result.set_text("winner_side", &format!("WINNER_{}", own_side(&opponent)));
    kept.extend(send(&service, &mut world, conn, &result).1);
    let (bonus, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAME_BONUS"),
    );
    kept.extend(events);
    let won = bonus
        .record("scout")
        .expect("a scout after the match")
        .clone();
    assert_eq!(
        (
            won.num("count"),
            won.record("skill").unwrap().text("skill_category")
        ),
        (Some(1), Some("TEAM"))
    );
    let (held, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_SCOUTLIST"),
    );
    assert_eq!(held.num("scout_list_num"), Some(1));
    let gp_before = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_USER_INFO"),
    )
    .0
    .num("gp")
    .unwrap();

    let restarted = logged_in(&config(through_sqlite("scouts", &kept), &econ));
    assert_eq!(
        restarted
            .handler()
            .answer(&request("CMD_GET_MYCLUB_SCOUTLIST"))
            .unwrap()
            .list("scout_list"),
        held.list("scout_list"),
        "kept across a restart"
    );

    let (sold, _) = send(
        &service,
        &mut world,
        conn,
        &with_scouts("CMD_SELL_MYCLUB_SCOUT", std::slice::from_ref(&won)),
    );
    ok(&sold);
    let price = won.num("sell_gp").unwrap();
    assert_eq!(
        (sold.num("gain_gp"), sold.num("gp")),
        (Some(price), Some(gp_before + price))
    );
    assert_eq!(
        result_of(
            &send(
                &service,
                &mut world,
                conn,
                &with_scouts("CMD_SELL_MYCLUB_SCOUT", &[won])
            )
            .0
        ),
        Some("ERR_NOTFOUND")
    );

    // Every myClub header's GP is what the achievement replies say, and a new
    // bit pays the client's own amount for it once (bit 0: 240 GP).
    let ach = ask("CMD_SET_GP_ACHIEVEMENT", |m| {
        m.set_num_array("new_achievement_bit_array", &[1]);
    });
    let paid = gp_before + price + 240;
    let (reply, _) = send(&service, &mut world, conn, &ach);
    assert_eq!(reply.num("all_gp"), Some(paid));
    let (again, _) = send(&service, &mut world, conn, &ach);
    assert_eq!(
        again.num("all_gp"),
        Some(paid),
        "a held bit does not pay twice"
    );
    let (read, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_GP_ACHIEVEMENT"),
    );
    assert_eq!(
        (read.num("all_gp"), read.num("pes_point")),
        (Some(paid), Some(0))
    );
    assert_eq!(
        pes_era_keyvalue::player_settings::numbers_of(&read, "all_achievement_bit_array"),
        vec![1]
    );
}

#[test]
fn a_club_stuck_at_the_agent_step_resumes_at_the_scout_step() {
    let conn = ConnId(0x2021_0e00_0022);
    let econ = economy(enabled());
    let store = PlayerSettings::default();
    let cfg = config(store.clone(), &econ);
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(ESPIMAS));
    // As a club looked before the server followed the client: the agent
    // used, the step not moved.
    let mut book = Book::load(&store, PID);
    book.wallet.progress = "PROGRESS_CONTRACT_SPECIAL_AGENT".into();
    book.agent_uses.insert(900_001, 1);
    assert!(store.save_all(PID, &book.changes()));
    let (info, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_USER_INFO"),
    );
    assert_eq!(info.text("progress_status"), Some("PROGRESS_SCOUT_SETTING"));
    let (held, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_SCOUTLIST"),
    );
    assert_eq!(held.num("scout_list_num"), Some(3));
}

#[test]
fn a_club_given_two_club_scouts_for_the_tutorial_gets_a_special_agent_scout_for_the_second() {
    use pes_era_keyvalue::pes2021_myclub_scouts::{special_scout, team_scout};
    let conn = ConnId(0x2021_0e00_0023);
    let econ = economy(enabled());
    let store = PlayerSettings::default();
    let cfg = config(store.clone(), &econ);
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(ESPIMAS));
    // The set an earlier server gave: no set can hold both club scouts.
    let mut book = Book::load(&store, PID);
    book.wallet.progress = "PROGRESS_SCOUT_SETTING".into();
    book.scouts = vec![
        special_scout(101_021, 3),
        team_scout(101, 2),
        team_scout(101, 1),
    ];
    assert!(store.save_all(PID, &book.changes()));

    let (held, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_SCOUTLIST"),
    );
    assert!(
        saved_keys(&events)
            .iter()
            .any(|k| k == "pes2021.myclub.scouts"),
        "the repair is kept"
    );
    let list = held.list("scout_list").unwrap().to_vec();
    let kinds: Vec<(String, i64)> = list
        .iter()
        .map(|s| {
            (
                s.record("skill")
                    .unwrap()
                    .text("skill_category")
                    .unwrap()
                    .to_string(),
                s.num("grade").unwrap(),
            )
        })
        .collect();
    assert_eq!(
        kinds,
        [
            ("SPECIAL".to_string(), 3),
            ("TEAM".to_string(), 2),
            ("SPECIAL_AGENT".to_string(), 1)
        ]
    );
    let (three, _) = send(
        &service,
        &mut world,
        conn,
        &with_scouts("CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_SCOUT", &list),
    );
    assert_eq!(
        three
            .list("gameplayer_list")
            .unwrap()
            .iter()
            .map(|p| p.num("gameplayer_id"))
            .collect::<Vec<_>>(),
        [Some(101_021)]
    );
    let (again, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_SCOUTLIST"),
    );
    assert!(events.is_empty(), "repaired once");
    assert_eq!(again.list("scout_list"), held.list("scout_list"));

    // Past the scout step a club's scouts are its own.
    let mut book = Book::load(&store, PID);
    book.wallet.progress = "PROGRESS_INFO_MYCLUB".into();
    book.scouts = vec![
        special_scout(101_021, 3),
        team_scout(101, 2),
        team_scout(101, 1),
    ];
    assert!(store.save_all(PID, &book.changes()));
    let (left, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_SCOUTLIST"),
    );
    assert_eq!(
        left.list("scout_list")
            .unwrap()
            .iter()
            .filter(|s| s.record("skill").unwrap().text("skill_category") == Some("TEAM"))
            .count(),
        2
    );
}

// Presents, the login bonus, achievements, the eFootball point store and
// items: `docs/pes2021-community-myclub.md` sections 1.7, 1.10 and 1.11.

use pes_era_keyvalue::pes2021_myclub_config::{GrantConfig, PresentConfig};
use pes_era_keyvalue::pes2021_myclub_presents::http_answer;

/// The player's side against a vs COM opponent: the other one from the
/// COM's `side`.
fn own_side(opponent: &KvMessage) -> String {
    match opponent.text("side").expect("a side") {
        "HOME" => "AWAY".to_string(),
        _ => "HOME".to_string(),
    }
}

/// One vs COM match, won or lost, through the same commands a client sends.
fn play_vscom(
    service: &Pes2021Profile,
    world: &mut World,
    conn: ConnId,
    kept: &mut Vec<Event>,
    win: bool,
) {
    let (opponent, events) = send(
        service,
        world,
        conn,
        &request("CMD_GET_MYCLUB_VSCOM_OPPONENT"),
    );
    kept.extend(events);
    let side = own_side(&opponent);
    let winner = if win {
        side
    } else if side == "HOME" {
        "AWAY".into()
    } else {
        "HOME".into()
    };
    let result = ask("CMD_SET_MYCLUB_VSCOM_GAMERESULT", |m| {
        m.set_text("winner_side", &format!("WINNER_{winner}"));
    });
    let (reply, events) = send(service, world, conn, &result);
    ok(&reply);
    kept.extend(events);
    kept.extend(send(service, world, conn, &request("CMD_GET_MYCLUB_GAME_BONUS")).1);
}

fn form(pairs: &[(&str, String)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

fn with_grants() -> MyclubConfig {
    let mut c = enabled();
    let grant = |id: i64, present: PresentConfig| GrantConfig {
        id,
        title: format!("Grant {id}"),
        present,
        ..Default::default()
    };
    c.presents = vec![
        grant(1, PresentConfig::currency("PES_POINT", 300)),
        grant(
            2,
            PresentConfig {
                present_type: "PLAYER".into(),
                entity_id: 103_005,
                level: 3,
                ..Default::default()
            },
        ),
        grant(
            3,
            PresentConfig {
                present_type: "COACH".into(),
                entity_id: ESPIMAS,
                contract: 4,
                ..Default::default()
            },
        ),
        GrantConfig {
            pids: vec![PID + 1],
            ..grant(4, PresentConfig::currency("GP", 1))
        },
    ];
    c
}

#[test]
fn an_operator_grant_reaches_the_box_once_and_receiving_it_over_http_reaches_the_world() {
    let conn = ConnId(0x2021_0e00_0101);
    let econ = economy(with_grants());
    let settings = PlayerSettings::default();
    let cfg = config(settings.clone(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    kept.extend(send(&service, &mut world, conn, &create(ESPIMAS)).1);

    let (menu, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MAINMENU_INFO"),
    );
    assert_eq!(
        menu.num("present_num"),
        Some(3),
        "the fourth grant is for another player"
    );
    assert!(saved_keys(&events).contains(&"pes2021.myclub.presents".to_string()));
    kept.extend(events);
    let (list, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_PRESENTLIST"),
    );
    ok(&list);
    let presents = list.list("present_list").unwrap();
    assert_eq!(presents.len(), 3, "delivered once");
    assert_eq!(
        (presents[0].text("present_type"), presents[0].num("count")),
        (Some("PES_POINT"), Some(300))
    );
    assert_eq!(presents[0].text("title"), Some("Grant 1"));
    assert!(presents[0].num("receipt_deadline") > Some(crate_now()));
    assert_eq!(presents[1].text("present_type"), Some("PLAYER"));
    assert_eq!(
        (
            presents[1].num("entity_id"),
            presents[1].num("player_level")
        ),
        (Some(103_005), Some(3))
    );
    assert_eq!(presents[1].num("contract_term"), Some(10 * 90));
    assert!(presents[0].get("skill").is_none() && presents[0].get("item").is_none());
    let coins_id = presents[0].num("present_id").unwrap();

    // One present over HTTP: applied, out of the box, and posted for the World.
    let one = http_answer(
        &econ,
        &settings,
        "CMD_RECV_MYCLUB_PRESENT",
        &form(&[
            ("pid", PID.to_string()),
            ("present_id", coins_id.to_string()),
            ("is_all", "NO".into()),
        ]),
    )
    .expect("answered");
    assert_eq!(one.text("result"), Some("NOERR"));
    let received = one.list("receive_result_list").unwrap();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].text("result"), Some("SUCCESS_ADDED"));
    assert_eq!(
        received[0].record("item").and_then(|p| p.num("present_id")),
        Some(coins_id)
    );
    let (info, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_USER_INFO"),
    );
    assert_eq!(info.num("pes_point"), Some(300));
    let keys = saved_keys(&events);
    assert!(
        keys.contains(&"pes2021.myclub.wallet".to_string())
            && keys.contains(&"pes2021.myclub.presents".to_string()),
        "{keys:?}"
    );
    kept.extend(events);

    // The rest at once: a player card at level 3, and a manager already held,
    // whose contract grows instead.
    let all = http_answer(
        &econ,
        &settings,
        "CMD_RECV_MYCLUB_PRESENT",
        &form(&[("pid", PID.to_string()), ("is_all", "YES".into())]),
    )
    .expect("answered");
    let results: Vec<&str> = all
        .list("receive_result_list")
        .unwrap()
        .iter()
        .filter_map(|e| e.text("result"))
        .collect();
    assert_eq!(results, ["SUCCESS_ADDED", "SUCCESS_EXTEND"]);
    assert_eq!(all.num("receive_result_list_num"), Some(2));
    let (cards, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    kept.extend(events);
    let card = cards
        .list("gameplayer_list")
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(card.num("gameplayer_id"), Some(103_005));
    assert_eq!(
        card.record("level_info").and_then(|l| l.num("level")),
        Some(3)
    );
    let (coaches, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_COACHLIST"),
    );
    assert_eq!(
        coaches.list("coach_list").unwrap()[0].num("contract_term"),
        Some(10 + 4)
    );
    let (empty, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_PRESENTLIST"),
    );
    assert_eq!(empty.num("present_list_num"), Some(0));

    let nothing = http_answer(
        &econ,
        &settings,
        "CMD_RECV_MYCLUB_PRESENT",
        &form(&[("pid", PID.to_string()), ("is_all", "YES".into())]),
    )
    .expect("answered");
    assert_eq!(
        (
            nothing.text("result"),
            nothing.num("receive_result_list_num")
        ),
        (Some("NOERR"), Some(0))
    );
    let gone = http_answer(
        &econ,
        &settings,
        "CMD_RECV_MYCLUB_PRESENT",
        &form(&[("pid", PID.to_string()), ("present_id", "99".into())]),
    )
    .expect("answered");
    assert_eq!(gone.text("result"), Some("ERR_NOTFOUND"));
    let stranger = http_answer(
        &econ,
        &settings,
        "CMD_RECV_MYCLUB_PRESENT",
        &form(&[("pid", "5".into()), ("is_all", "YES".into())]),
    )
    .expect("answered");
    assert_eq!(
        stranger.text("result"),
        Some("ERR_DATABASE"),
        "no club, no box"
    );

    let restarted = logged_in(&config(through_sqlite("presents", &kept), &econ));
    let menu = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_MAINMENU_INFO"))
        .unwrap();
    assert_eq!(
        menu.num("present_num"),
        Some(0),
        "received grants are not delivered again after a restart"
    );
    let info = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_USER_INFO"))
        .unwrap();
    assert_eq!(info.num("pes_point"), Some(300));
}

fn crate_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

#[test]
fn every_fifth_myclub_match_leaves_a_contract_ticket_and_a_full_inventory_keeps_a_player_present() {
    let conn = ConnId(0x2021_0e00_0102);
    let mut c = with_grants();
    c.inventory_max = 19;
    let econ = economy(c);
    let settings = PlayerSettings::default();
    let cfg = config(settings.clone(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    kept.extend(send(&service, &mut world, conn, &create(ESPIMAS)).1);
    for _ in 0..5 {
        play_vscom(&service, &mut world, conn, &mut kept, true);
    }
    let (list, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_PRESENTLIST"),
    );
    let presents = list.list("present_list").unwrap();
    let ticket = presents
        .iter()
        .find(|p| p.text("present_type") == Some("ITEM"))
        .expect("a ticket");
    let item = ticket.record("item").expect("item");
    assert_eq!(
        (
            item.text("item_type"),
            item.text("item_variation"),
            item.num("item_effect_arg")
        ),
        (Some("EXTEND_PLAYER"), Some("NONE"), Some(10))
    );
    assert_eq!(ticket.text("title"), Some("Contract Renewal Ticket"));

    let all = http_answer(
        &econ,
        &settings,
        "CMD_RECV_MYCLUB_PRESENT",
        &form(&[("pid", PID.to_string()), ("is_all", "YES".into())]),
    )
    .expect("answered");
    let full: Vec<i64> = all
        .list("receive_result_list")
        .unwrap()
        .iter()
        .filter(|e| e.text("result") == Some("FAIL_FULL"))
        .filter_map(|e| e.record("item").and_then(|p| p.num("entity_id")))
        .collect();
    assert_eq!(full, [103_005], "19 cards held, the inventory's most");
    let (left, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_PRESENTLIST"),
    );
    assert_eq!(
        left.num("present_list_num"),
        Some(1),
        "the player stays in the box"
    );
}

#[test]
fn a_present_the_client_cannot_hold_stops_the_start_naming_its_grant() {
    let mut c = enabled();
    c.presents = vec![GrantConfig {
        id: 7,
        present: PresentConfig::currency("UNIFORM", 1),
        ..Default::default()
    }];
    let err = Catalogue::build(c, &test_database(4, 22), None).unwrap_err();
    assert!(
        err.contains("[[myclub.presents]] 0 (id 7)") && err.contains("UNIFORM"),
        "{err}"
    );
    let mut c = enabled();
    c.presents = vec![GrantConfig {
        id: 1,
        present: PresentConfig {
            present_type: "PLAYER".into(),
            entity_id: 5,
            ..Default::default()
        },
        ..Default::default()
    }];
    assert!(Catalogue::build(c, &test_database(4, 22), None)
        .unwrap_err()
        .contains("entity_id 5"));
    let mut c = enabled();
    c.presents = vec![GrantConfig {
        id: 1,
        present: PresentConfig::item("POTION", 1),
        ..Default::default()
    }];
    assert!(Catalogue::build(c, &test_database(4, 22), None)
        .unwrap_err()
        .contains("item_type"));
}

#[test]
fn the_login_bonus_gives_one_day_of_its_cycle_per_utc_day_into_the_box() {
    let conn = ConnId(0x2021_0e00_0103);
    let econ = economy(enabled());
    let settings = PlayerSettings::default();
    let cfg = config(settings.clone(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    kept.extend(send(&service, &mut world, conn, &create(ESPIMAS)).1);

    let (first, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_LOGIN_BONUS"),
    );
    ok(&first);
    kept.extend(events);
    assert_eq!(
        (first.text("is_bonus"), first.num("today_bonus_number")),
        (Some("YES"), Some(1))
    );
    let days = first.list("login_bonus_list").unwrap();
    assert_eq!(days.len(), 7);
    assert_eq!(
        (
            days[0].text("present_type"),
            days[0].num("count"),
            days[0].num("present_id")
        ),
        (Some("GP"), Some(1000), Some(1))
    );
    assert_eq!(
        days[4].record("item").and_then(|i| i.text("item_type")),
        Some("EXTEND_PLAYER")
    );
    let (again, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_LOGIN_BONUS"),
    );
    assert_eq!(
        (again.text("is_bonus"), again.num("today_bonus_number")),
        (Some("NO"), Some(1)),
        "once a day"
    );
    let (box_, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_PRESENTLIST"),
    );
    let given = &box_.list("present_list").unwrap()[0];
    assert_eq!(
        (given.text("title"), given.num("count")),
        (Some("Login Bonus: Day 1"), Some(1000))
    );

    // Later days, by the clock the function is given.
    use pes_era_keyvalue::pes2021_myclub_presents::login_bonus;
    let mut book = Book::load(&settings, PID);
    let day = book.wallet.login_day;
    let at = |d: i64| (day + d) * 86_400 + 3_600;
    let mut seen = Vec::new();
    for d in 1..=8 {
        let mut reply = KvMessage::new();
        login_bonus(&econ, &mut book, at(d), &mut reply);
        assert_eq!(reply.text("is_bonus"), Some("YES"));
        seen.push(reply.num("today_bonus_number").unwrap());
    }
    assert_eq!(
        seen,
        [2, 3, 4, 5, 6, 7, 1, 2],
        "the cycle starts over after its last day"
    );
    assert_eq!(book.presents.len(), 9);

    let restarted = logged_in(&config(through_sqlite("loginbonus", &kept), &econ));
    let back = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_LOGIN_BONUS"))
        .unwrap();
    assert_eq!(
        back.text("is_bonus"),
        Some("NO"),
        "the day given is kept across a restart"
    );
}

#[test]
fn a_login_bonus_longer_than_the_screen_stops_the_start() {
    let mut c = enabled();
    c.login_bonus.days = vec![PresentConfig::currency("GP", 1); 10];
    let err = Catalogue::build(c, &test_database(4, 22), None).unwrap_err();
    assert!(
        err.contains("[myclub.login_bonus]") && err.contains("1 to 9"),
        "{err}"
    );
}

#[test]
fn a_reached_milestone_is_new_until_read_and_its_bonus_is_paid_once_at_once() {
    let conn = ConnId(0x2021_0e00_0104);
    let econ = economy(enabled());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    kept.extend(send(&service, &mut world, conn, &create(ESPIMAS)).1);
    let category = |list: &KvMessage, name: &str| {
        list.list("achievement_list")
            .unwrap()
            .iter()
            .find(|a| a.text("achievement_category") == Some(name))
            .cloned()
            .expect(name)
    };

    let (list, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_ACHIEVEMENTLIST"),
    );
    ok(&list);
    let vscom = category(&list, "PLAY_VSCOM_MATCH");
    assert_eq!(
        (
            vscom.num("value"),
            vscom.text("is_new"),
            vscom.text("received_all")
        ),
        (Some(0), Some("NO"), Some("NO"))
    );
    let first = &vscom.list("milestone_list").unwrap()[0];
    assert_eq!(first.num("target_value"), Some(1));
    assert_eq!(
        first.record("present").and_then(|p| p.num("count")),
        Some(5_000)
    );

    play_vscom(&service, &mut world, conn, &mut kept, true);
    let (menu, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MAINMENU_INFO"),
    );
    let info = menu.record("achievement_info").expect("achievement_info");
    assert_eq!(info.num("achievement_not_recieved_num"), Some(1));
    // The Records header prints achievement_num / achievement_total_num.
    assert_eq!(
        (
            info.num("achievement_num"),
            info.num("achievement_total_num")
        ),
        (Some(1), Some(19))
    );
    let (list, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_ACHIEVEMENTLIST"),
    );
    let vscom = category(&list, "PLAY_VSCOM_MATCH");
    assert_eq!(
        (vscom.num("value"), vscom.text("is_new")),
        (Some(1), Some("YES"))
    );

    let gp_before = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_USER_INFO"),
    )
    .0
    .num("gp")
    .unwrap();
    let recv = ask("CMD_RECV_MYCLUB_ACHIEVEMENT_BONUS", |m| {
        m.set_text("achievement_category", "PLAY_VSCOM_MATCH")
            .set_text("is_all", "NO");
    });
    let (bonus, events) = send(&service, &mut world, conn, &recv);
    ok(&bonus);
    kept.extend(events);
    let got = bonus.list("recv_achievement_list").unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].num("received_milestone_level"), Some(1));
    assert_eq!(
        got[0]
            .record("achievement_bonus")
            .and_then(|b| b.record("present"))
            .and_then(|p| p.text("present_type")),
        Some("GP")
    );
    let gp_after = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_USER_INFO"),
    )
    .0
    .num("gp")
    .unwrap();
    assert_eq!(
        gp_after,
        gp_before + 5_000,
        "given at once: the client refetches the balances"
    );
    let (again, _) = send(&service, &mut world, conn, &recv);
    assert!(
        again
            .list("recv_achievement_list")
            .is_none_or(|l| l.is_empty()),
        "paid once"
    );
    let (menu, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MAINMENU_INFO"),
    );
    let info = menu.record("achievement_info").expect("achievement_info");
    assert_eq!(
        (
            info.num("achievement_not_recieved_num"),
            info.num("achievement_num")
        ),
        (Some(0), Some(1)),
        "receiving does not move the header"
    );

    let mut seen = request("CMD_SEND_MYCLUB_READ_ACHIEVEMENTLIST");
    seen.set_text_array("achievement_category_list", &["PLAY_VSCOM_MATCH"]);
    kept.extend(send(&service, &mut world, conn, &seen).1);
    let report = |c: &str| {
        ask("CMD_SET_MYCLUB_ACHIEVEMENT", |m| {
            m.set_text("achievement_category", c);
        })
    };
    kept.extend(send(&service, &mut world, conn, &report("PERFECT_TEAM_SPIRIT")).1);
    kept.extend(send(&service, &mut world, conn, &report("PLAY_VSCOM_MATCH")).1);
    let (list, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_ACHIEVEMENTLIST"),
    );
    assert_eq!(
        category(&list, "PLAY_VSCOM_MATCH").text("is_new"),
        Some("NO")
    );
    assert_eq!(
        category(&list, "PLAY_VSCOM_MATCH").num("value"),
        Some(1),
        "the client cannot count a server category"
    );
    assert_eq!(category(&list, "PERFECT_TEAM_SPIRIT").num("value"), Some(1));

    let all = ask("CMD_RECV_MYCLUB_ACHIEVEMENT_BONUS", |m| {
        m.set_text("is_all", "YES");
    });
    let (bonus, events) = send(&service, &mut world, conn, &all);
    kept.extend(events);
    let names: Vec<&str> = bonus
        .list("recv_achievement_list")
        .unwrap()
        .iter()
        .filter_map(|e| e.text("achievement_category"))
        .collect();
    assert_eq!(names, ["PERFECT_TEAM_SPIRIT"]);

    let restarted = logged_in(&config(through_sqlite("achievements", &kept), &econ));
    let list = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_ACHIEVEMENTLIST"))
        .unwrap();
    assert_eq!(
        category(&list, "PERFECT_TEAM_SPIRIT").text("received_all"),
        Some("YES")
    );
    assert_eq!(
        category(&list, "PLAY_VSCOM_MATCH").num("received_milestone_level"),
        Some(1)
    );
}

#[test]
fn the_efootball_point_store_lists_its_products_and_exchanges_at_once_within_limits() {
    use pes_era_keyvalue::pes2021_myclub_config::ProductConfig;
    let conn = ConnId(0x2021_0e00_0105);
    let mut c = enabled();
    c.start.efp = 160;
    c.store = vec![
        ProductConfig {
            product_id: 1,
            name: "A striker".into(),
            price: 100,
            limit: 1,
            present: PresentConfig {
                present_type: "PLAYER".into(),
                entity_id: 104_002,
                level: 5,
                ..Default::default()
            },
            ..Default::default()
        },
        ProductConfig {
            product_id: 2,
            name: "Tickets".into(),
            price: 30,
            present: PresentConfig::item("EXTEND_PLAYER", 3),
            ..Default::default()
        },
    ];
    let econ = economy(c);
    let settings = PlayerSettings::default();
    let cfg = config(settings.clone(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    kept.extend(send(&service, &mut world, conn, &create(ESPIMAS)).1);

    let (store, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_EFP_EXCHANGE_STORELIST"),
    );
    ok(&store);
    let products = store.list("store_list").unwrap();
    assert_eq!(products.len(), 2);
    assert_eq!(
        (
            products[0].num("price"),
            products[0].num("entity_id"),
            products[0].text("present_type")
        ),
        (Some(100), Some(104_002), Some("PLAYER"))
    );
    assert_eq!(
        (
            products[0].num("player_level"),
            products[0].num("contract_term")
        ),
        (Some(5), Some(10 * 90))
    );
    assert_eq!(
        (products[0].num("limit_count"), products[0].num("use_count")),
        (Some(1), Some(0))
    );
    assert_eq!(
        products[1].record("item").and_then(|i| i.num("count")),
        Some(3)
    );

    let exchange = |product: i64| {
        http_answer(
            &econ,
            &settings,
            "CMD_EXCHANGE_E_FOOTBALL_POINT",
            &form(&[
                ("pid", PID.to_string()),
                ("product_id", product.to_string()),
            ]),
        )
        .expect("answered")
    };
    let bought = exchange(1);
    assert_eq!(
        (bought.text("result"), bought.num("e_football_point_num")),
        (Some("NOERR"), Some(60))
    );
    let (cards, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    kept.extend(events);
    let card = cards
        .list("gameplayer_list")
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(
        card.num("gameplayer_id"),
        Some(104_002),
        "the newest card is the product's player, as the client looks for it"
    );
    assert_eq!(
        exchange(1).text("result"),
        Some("ERR_ENABLE_BUY_NUM"),
        "limit 1"
    );
    assert_eq!(exchange(2).num("e_football_point_num"), Some(30));
    assert_eq!(exchange(2).num("e_football_point_num"), Some(0));
    assert_eq!(
        exchange(2).text("result"),
        Some("ERR_INSUFFICIENT_EFP_POINT")
    );
    assert_eq!(exchange(9).text("result"), Some("ERR_REFUSED"));
    let (store, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_EFP_EXCHANGE_STORELIST"),
    );
    kept.extend(events);
    assert_eq!(
        store.list("store_list").unwrap()[0].num("use_count"),
        Some(1)
    );

    let restarted = logged_in(&config(through_sqlite("store", &kept), &econ));
    let back = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_EFP_EXCHANGE_STORELIST"))
        .unwrap();
    assert_eq!(
        back.list("store_list").unwrap()[0].num("use_count"),
        Some(1),
        "kept across a restart"
    );
}

#[test]
fn a_contract_ticket_from_the_box_renews_a_card_and_recovery_items_are_spent() {
    let conn = ConnId(0x2021_0e00_0106);
    let mut c = enabled();
    c.presents = vec![
        GrantConfig {
            id: 1,
            present: PresentConfig::item("EXTEND_PLAYER", 1),
            ..Default::default()
        },
        GrantConfig {
            id: 2,
            present: PresentConfig::item("RECOVERY_ONE", 2),
            ..Default::default()
        },
    ];
    let econ = economy(c);
    let settings = PlayerSettings::default();
    let cfg = config(settings.clone(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    kept.extend(send(&service, &mut world, conn, &create(ESPIMAS)).1);
    kept.extend(
        send(
            &service,
            &mut world,
            conn,
            &request("CMD_GET_MYCLUB_PRESENTLIST"),
        )
        .1,
    );
    let all = http_answer(
        &econ,
        &settings,
        "CMD_RECV_MYCLUB_PRESENT",
        &form(&[("pid", PID.to_string()), ("is_all", "YES".into())]),
    )
    .expect("answered");
    assert_eq!(all.num("receive_result_list_num"), Some(2));

    let (items, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_ITEMLIST"),
    );
    ok(&items);
    kept.extend(events);
    let held: Vec<(Option<&str>, Option<i64>)> = items
        .list("item_list")
        .unwrap()
        .iter()
        .map(|i| (i.text("item_type"), i.num("count")))
        .collect();
    assert_eq!(
        held,
        [
            (Some("RECOVERY_ONE"), Some(2)),
            (Some("EXTEND_PLAYER"), Some(1))
        ]
    );

    let ticket = ask("CMD_EXTEND_MYCLUB_ITEM_GAMEPLAYER", |m| {
        m.set_num("gameplayer_unique_id", 1);
    });
    let (renewed, events) = send(&service, &mut world, conn, &ticket);
    ok(&renewed);
    kept.extend(events);
    let contract = renewed.record("contract_term").expect("contract_term");
    assert_eq!(
        (
            contract.num("gameplayer_unique_id"),
            contract.num("contract_term")
        ),
        (Some(1), Some(20 * 90))
    );
    assert_eq!(renewed.num("extend_ticket"), Some(0));
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &ticket).0),
        Some("ERR_REFUSED"),
        "no ticket left"
    );
    let loan = ask("CMD_EXTEND_MYCLUB_ITEM_GAMEPLAYER", |m| {
        m.set_num("gameplayer_unique_id", 19);
    });
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &loan).0),
        Some("ERR_PLAYERNOTEXIST"),
        "a loan is not renewed"
    );

    let recover = ask("CMD_USE_MYCLUB_ITEM_RECOVERY", |m| {
        m.set_num_array("gameplayer_unique_id_list", &[2, 3])
            .set_text("is_all", "NO")
            .set_text("use_pes_point", "NO");
    });
    let (used, events) = send(&service, &mut world, conn, &recover);
    ok(&used);
    kept.extend(events);
    assert_eq!(used.num("pes_point"), Some(0));
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &recover).0),
        Some("ERR_UNUSABLE_ITEM_RECOVERY")
    );
    let (items, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_ITEMLIST"),
    );
    assert_eq!(items.num("item_list_num"), Some(0));

    let restarted = logged_in(&config(through_sqlite("items", &kept), &econ));
    let cards = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_GAMEPLAYERLIST"))
        .unwrap();
    assert_eq!(
        cards.list("gameplayer_list").unwrap()[0].num("contract_term"),
        Some(20 * 90)
    );
}

#[test]
fn myclub_matches_add_weekly_points_and_a_player_can_leave_the_weekly_ranking() {
    let conn = ConnId(0x2021_0e00_0107);
    let econ = economy(enabled());
    let settings = PlayerSettings::default();
    let cfg = config(settings.clone(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    kept.extend(send(&service, &mut world, conn, &create(ESPIMAS)).1);
    play_vscom(&service, &mut world, conn, &mut kept, true);
    play_vscom(&service, &mut world, conn, &mut kept, false);

    let (result, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_WEEKLYPOINT_RESULT"),
    );
    ok(&result);
    let info = &result.list("weekly_point_info").unwrap()[0];
    assert_eq!(
        (info.num("weekly_point"), info.num("old_weekly_point")),
        (Some(3), Some(3)),
        "a win 3, a loss 0"
    );
    assert_eq!(info.text("is_entry_weekly_myclub"), Some("YES"));
    assert_eq!(
        (result.num("hi_score"), result.text("is_hi_score")),
        (Some(3), Some("NO"))
    );
    let (com, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_COM_MATCH_INFO"),
    );
    let stats = com.record("match_stats").unwrap();
    assert_eq!(
        (
            stats.num("current_weekly_point"),
            stats.num("max_weekly_point")
        ),
        (Some(3), Some(3))
    );

    let basic = |world: &mut World| {
        let (reply, _) = send(
            &service,
            world,
            conn,
            &request("CMD_GET_MYCLUB_WEEKLY_RANKING_BASIC_INFO"),
        );
        ok(&reply);
        let info = reply.record("basic_info").expect("basic_info").clone();
        let flag = |k: &str| info.text(k).map(str::to_string);
        (
            flag("is_join"),
            flag("is_rejected"),
            flag("is_season_end"),
            flag("is_beginner"),
        )
    };
    let (yes, no) = (Some("YES".to_string()), Some("NO".to_string()));
    assert_eq!(
        basic(&mut world),
        (yes.clone(), no.clone(), no.clone(), no.clone()),
        "on the board: no entry offer, no season end"
    );

    let leave = ask("CMD_ENTRY_MYCLUB_WEEKLY_RANKING", |m| {
        m.set_text("is_entry", "NO");
    });
    kept.extend(send(&service, &mut world, conn, &leave).1);
    assert_eq!(
        basic(&mut world),
        (no.clone(), yes.clone(), no.clone(), no.clone()),
        "off the board"
    );
    let wallet = settings.get(PID, "pes2021.myclub.wallet").unwrap();
    let get = |k: &str| wallet.iter().find(|(f, _)| f == k).map(|(_, v)| v.clone());
    assert_eq!(
        (get("weekly_point").as_deref(), get("weekly_out").as_deref()),
        (Some("3"), Some("1"))
    );
    assert_eq!(
        get("week").and_then(|w| w.parse::<i64>().ok()),
        Some(pes_service_gate_week(crate_now())),
        "the board's week"
    );
}

/// `pes_service_gate::rankings::week_start`, which this crate does not
/// depend on, restated so the two are checked against each other here.
fn pes_service_gate_week(now: i64) -> i64 {
    pes_era_keyvalue::pes2021_myclub_economy::week_start(now)
}

/// `base_player_info` as the client sends it for one card (the twelve keys
/// of request builder `0x141cb54d0`).
fn player_info(uid: i64, gid: i64) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("gameplayer_unique_id", uid)
        .set_num("gameplayer_base_id", gid)
        .set_num("gameplayer_id", gid)
        .set_num("gameplayer_level", 1)
        .set_text("registared_position", "CF")
        .set_text_array("position", &["CF", "SS"])
        .set_text("stronger_foot", "RIGHT")
        .set_num("overall", 70)
        .set_num_array("ability", &[70, 71, 72])
        .set_text("play_style", "GOAL_POACHER")
        .set_num("nation_id", 9)
        .set_num("club_team_id", 101);
    m
}

#[test]
fn a_card_becomes_a_trainer_and_trainers_and_items_train_another_card() {
    let conn = ConnId(0x2021_0e00_0108);
    let mut c = enabled();
    let grant = |id: i64, present: PresentConfig| GrantConfig {
        id,
        title: format!("Grant {id}"),
        present,
        ..Default::default()
    };
    c.presents = vec![
        grant(
            1,
            PresentConfig {
                present_type: "PLAYER".into(),
                entity_id: 104_002,
                level: 5,
                ..Default::default()
            },
        ),
        grant(
            2,
            PresentConfig {
                present_type: "PLAYER".into(),
                entity_id: 103_005,
                level: 1,
                ..Default::default()
            },
        ),
        grant(
            3,
            PresentConfig {
                item_variation: "MEDIUM".into(),
                ..PresentConfig::item("SPECIAL_TRAINING_COACH", 2)
            },
        ),
    ];
    let econ = economy(c);
    let settings = PlayerSettings::default();
    let cfg = config(settings.clone(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    kept.extend(send(&service, &mut world, conn, &create(ESPIMAS)).1);
    kept.extend(
        send(
            &service,
            &mut world,
            conn,
            &request("CMD_GET_MYCLUB_PRESENTLIST"),
        )
        .1,
    );
    let all = http_answer(
        &econ,
        &settings,
        "CMD_RECV_MYCLUB_PRESENT",
        &form(&[("pid", PID.to_string()), ("is_all", "YES".into())]),
    )
    .expect("answered");
    assert_eq!(all.num("receive_result_list_num"), Some(3));
    let (items, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_ITEMLIST"),
    );
    kept.extend(events);
    let item = &items.list("item_list").unwrap()[0];
    assert_eq!(
        (
            item.text("item_type"),
            item.text("item_variation"),
            item.num("item_effect_arg")
        ),
        (Some("SPECIAL_TRAINING_COACH"), Some("MEDIUM"), Some(3_000))
    );
    let (cards, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    kept.extend(events);
    let cards = cards.list("gameplayer_list").unwrap().to_vec();
    let uid_of = |gid: i64| {
        cards
            .iter()
            .rev()
            .find(|c| c.num("gameplayer_id") == Some(gid))
            .and_then(|c| c.num("gameplayer_unique_id"))
            .unwrap()
    };
    let (spare, other) = (uid_of(104_002), uid_of(103_005));

    let (list, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_STAFF_LIST"),
    );
    ok(&list);
    assert_eq!(list.num("staff_list_num"), Some(0));

    let convert = |infos: Vec<KvMessage>| {
        ask("CMD_CREATE_MYCLUB_STAFF", |m| {
            m.set_list("player_info_list", infos)
                .set_text("is_use_cloud_match", "NO");
        })
    };
    let starter = cards[0].clone();
    let refused = |world: &mut World, infos| {
        result_of(&send(&service, world, conn, &convert(infos)).0).map(str::to_string)
    };
    let starter_info = player_info(
        starter.num("gameplayer_unique_id").unwrap(),
        starter.num("gameplayer_id").unwrap(),
    );
    assert_eq!(
        refused(&mut world, vec![starter_info]).as_deref(),
        Some("ERR_TEAM_MEMBER_LACK"),
        "a squad member stays"
    );
    assert_eq!(
        refused(&mut world, vec![player_info(19, 1)]).as_deref(),
        Some("ERR_REFUSED"),
        "a loan is not converted"
    );
    assert_eq!(
        refused(&mut world, vec![player_info(999, 1)]).as_deref(),
        Some("ERR_PLAYERNOTEXIST")
    );
    let protect = ask("CMD_SET_MYCLUB_PROTECTED_ENABLE", |m| {
        m.set_num("gameplayer_unique_id", spare);
    });
    kept.extend(send(&service, &mut world, conn, &protect).1);
    assert_eq!(
        refused(&mut world, vec![player_info(spare, 104_002)]).as_deref(),
        Some("ERR_PLAYER_PROTECTED")
    );
    let unprotect = ask("CMD_SET_MYCLUB_PROTECTED_DISABLE", |m| {
        m.set_num("gameplayer_unique_id", spare);
    });
    kept.extend(send(&service, &mut world, conn, &unprotect).1);

    let (made, events) = send(
        &service,
        &mut world,
        conn,
        &convert(vec![player_info(spare, 104_002)]),
    );
    ok(&made);
    kept.extend(events);
    let staff = made.list("staff_info_list").unwrap()[0].clone();
    let info = staff.record("base_player_info").unwrap();
    assert_eq!(
        info.num("gameplayer_unique_id"),
        Some(spare),
        "the client removes the card this names"
    );
    assert_eq!(
        (
            info.text("registared_position"),
            info.text("play_style"),
            info.num("gameplayer_level")
        ),
        (Some("CF"), Some("GOAL_POACHER"), Some(5))
    );
    assert!(matches!(info.get("position"), Some(KvValue::Array(p)) if p.len() == 2));
    let base_exp = staff.num("base_exp").unwrap();
    assert!(
        base_exp >= 300 + 4 * 20,
        "by rarity, plus 20 a level above 1"
    );
    let (cards_after, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    assert!(
        cards_after
            .list("gameplayer_list")
            .unwrap()
            .iter()
            .all(|c| c.num("gameplayer_unique_id") != Some(spare)),
        "the card is gone"
    );
    let (menu, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MAINMENU_INFO"),
    );
    assert_eq!(menu.num("staff_num"), Some(1));

    let train = |items: i64| {
        ask("CMD_USE_MYCLUB_STAFF", |m| {
            let mut s = KvMessage::new();
            s.set_num("id", staff.num("id").unwrap())
                .set_record("base_player_info", info.clone())
                .set_num("base_exp", base_exp);
            let mut i = KvMessage::new();
            i.set_text("item_variation", "MEDIUM")
                .set_num("count", items);
            m.set_record("player_info", player_info(other, 103_005))
                .set_list("staff_info_list", vec![s])
                .set_list("use_item_list", vec![i]);
        })
    };
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &train(3)).0),
        Some("ERR_INSUFFICIENT_ITEM")
    );
    let (used, events) = send(&service, &mut world, conn, &train(1));
    ok(&used);
    kept.extend(events);
    assert_eq!(used.num("gameplayer_unique_id"), Some(other));
    assert_eq!(used.num("exp_added"), Some(base_exp + 3_000));
    let pre = used.record("exp_info_pre").unwrap();
    let post = used.record("exp_info_post").unwrap();
    assert_eq!(
        post.num("exp_total"),
        Some(pre.num("exp_total").unwrap() + base_exp + 3_000)
    );
    assert!(post.num("level") > pre.num("level"));
    let abilities = |m: &KvMessage| -> Vec<i64> {
        m.array("parameters")
            .expect("108 parameters")
            .iter()
            .filter_map(|v| v.as_i64())
            .collect()
    };
    assert_eq!(
        abilities(pre).len(),
        108,
        "the client applies exactly 108 (0x14102ccb0)"
    );
    assert_eq!(
        abilities(pre),
        abilities(post),
        "no growth with level (CHOSEN)"
    );
    // The handler copies the staged `enhanced_parameters` into the card's
    // second record whether or not they came (READ, `0x1410d39c0`).
    for staged in [pre, post] {
        let enhanced: Vec<i64> = staged
            .array("enhanced_parameters")
            .expect("enhanced_parameters")
            .iter()
            .filter_map(|v| v.as_i64())
            .collect();
        assert_eq!(
            enhanced,
            abilities(staged),
            "the second record, or Squad Management shows it at zero"
        );
    }
    // The 25 abilities a training result raises are indices 14 to 39 but 32
    // (`pes_gamedata::pesdb::TRAINING_ABILITIES`), each 40 to 99.
    assert!(
        (14..40)
            .filter(|i| *i != 32)
            .all(|i| (40..=99).contains(&abilities(post)[i])),
        "abilities, not zeros"
    );
    assert!(used.num("contract_gp").is_some() && used.num("sell_gp").is_some());
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &train(1)).0),
        Some("ERR_PLAYERNOTEXIST"),
        "the trainer was spent"
    );
    let (items, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_ITEMLIST"),
    );
    kept.extend(events);
    assert_eq!(items.list("item_list").unwrap()[0].num("count"), Some(1));

    let (made, events) = send(
        &service,
        &mut world,
        conn,
        &convert(vec![player_info(other, 103_005)]),
    );
    ok(&made);
    kept.extend(events);

    let restarted = logged_in(&config(through_sqlite("trainers", &kept), &econ));
    let back = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_STAFF_LIST"))
        .unwrap();
    assert_eq!(back.num("staff_list_num"), Some(1), "kept across a restart");
    let kept_info = back.list("staff_list").unwrap()[0]
        .record("base_player_info")
        .unwrap()
        .clone();
    assert_eq!(
        (
            kept_info.num("gameplayer_unique_id"),
            kept_info.text("stronger_foot")
        ),
        (Some(other), Some("RIGHT"))
    );
    assert!(matches!(kept_info.get("ability"), Some(KvValue::Array(a)) if a.len() == 3));
}

#[test]
fn a_card_carries_the_experience_of_every_level_step_as_an_array() {
    let conn = ConnId(0x2021_0e00_0109);
    let econ = economy(enabled());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(ESPIMAS));
    let (cards, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    let card = &cards.list("gameplayer_list").unwrap()[0];
    let level = card.record("level_info").unwrap();
    let Some(KvValue::Array(steps)) = card.get("player_level_need_exp") else {
        panic!("an array: {card:?}")
    };
    let steps: Vec<i64> = steps.iter().filter_map(|v| v.as_i64()).collect();
    assert_eq!(
        steps.len() as i64,
        level.num("level_limit").unwrap() - 1,
        "one step per level below the cap"
    );
    assert_eq!(
        Some(steps[0]),
        level.num("exp_to_next_level"),
        "a new card's first step is what it lacks"
    );
    assert!(steps.windows(2).all(|w| w[0] <= w[1]));
}

/// A reply too long for one frame goes out split, as the client splits its
/// own: the own-club `CMD_GET_MYCLUB_MAIN_SQUAD` deflates past 1024 bytes of
/// frame body on a real install, and a single frame that long never reached
/// the command (traced; `C_WNJJ_0002`).
#[test]
fn a_long_main_squad_reply_is_split_into_frames_the_client_reads() {
    let econ = economy(enabled());
    let settings = PlayerSettings::default();
    let mut book = Book::load(&settings, PID);
    book.wallet.progress = "PROGRESS_CONTINUE_MYCLUB".into();
    let ids: Vec<i64> = econ.catalogue.players.keys().copied().collect();
    for n in 0..300 {
        book.add_card(ids[n % ids.len()], 10, Source::Starter, 0);
    }
    assert!(settings.save_all(PID, &book.changes()));
    let service = logged_in(&config(settings, &econ));
    let reply = service
        .handler()
        .answer(&request("CMD_GET_MYCLUB_GAMEPLAYERLIST"))
        .unwrap();
    let cipher = pes_proto::LoginCipher::pes2013().unwrap();
    let frames =
        envelope::encode_frames_for(envelope::BodyFormat::of(Title::Pes2021), &cipher, &reply);
    assert!(frames.len() > 1, "split");
    assert_eq!(frames[0].0, envelope::CHUNK_FIRST_ID);
    assert_eq!(frames.last().unwrap().0, envelope::CHUNK_LAST_ID);
    let mut stored = Vec::new();
    let mut header = None;
    for (n, (id, body)) in frames.iter().enumerate() {
        assert!(
            body.len() <= envelope::MAX_FRAME_BODY,
            "frame {n} is {} bytes",
            body.len()
        );
        let kind = envelope::Chunk::of(*id).expect("a chunk id");
        let plain = envelope::decrypt_body(&cipher, body).unwrap();
        if n == 0 {
            let read = |at: usize| {
                u32::from_be_bytes([plain[at], plain[at + 1], plain[at + 2], plain[at + 3]])
            };
            header = Some((read(0), read(8), plain[12]));
        }
        stored.extend_from_slice(envelope::chunk_slice(kind, &plain).unwrap().0);
    }
    let (total, full, flag) = header.unwrap();
    assert_eq!(
        total as usize,
        stored.len(),
        "the first frame's total is every slice together"
    );
    assert_eq!(flag, pes_proto::kv2021::FLAG_DEFLATE);
    let mut body = Vec::new();
    body.extend_from_slice(&total.to_be_bytes());
    body.extend_from_slice(&full.to_be_bytes());
    body.push(flag);
    body.extend_from_slice(&stored);
    let back = pes_proto::kv2021::decode(&body).expect("the slices are the deflated body");
    assert_eq!(back.list("gameplayer_list").map(<[_]>::len), Some(300));

    let small = service
        .handler()
        .answer(&request("CMD_GET_MYCLUB_USER_INFO"))
        .unwrap();
    let frames =
        envelope::encode_frames_for(envelope::BodyFormat::of(Title::Pes2021), &cipher, &small);
    assert_eq!(
        frames.iter().map(|f| f.0).collect::<Vec<_>>(),
        [envelope::ENVELOPE_ID],
        "one frame when it fits"
    );
}

/// Manager items raise the held manager's Management Skills and Familiarity
/// (％) up to the client's caps and answer the whole manager record; a Skill
/// Trainer teaches a card one of the 41 skills; a Position Trainer is spent;
/// all of it survives a restart.
#[test]
fn manager_and_skill_items_change_the_manager_and_the_card() {
    let conn = ConnId(0x2021_0e00_0108);
    let mut c = enabled();
    c.manager_items.management = 500;
    c.manager_items.familiarity = 50_000;
    c.presents = vec![
        GrantConfig {
            id: 1,
            present: PresentConfig::item("IMPROVE_MANAGEMENT", 3),
            ..Default::default()
        },
        GrantConfig {
            id: 2,
            present: PresentConfig::item("IMPROVE_TEAM_ADAPTABILITY_RATE", 3),
            ..Default::default()
        },
        GrantConfig {
            id: 3,
            present: PresentConfig::item("ADD_SKILL", 2),
            ..Default::default()
        },
        GrantConfig {
            id: 4,
            present: PresentConfig::item("ADD_POSITION_APTITUDE", 1),
            ..Default::default()
        },
    ];
    let econ = economy(c);
    let settings = PlayerSettings::default();
    let cfg = config(settings.clone(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    kept.extend(send(&service, &mut world, conn, &create(ESPIMAS)).1);
    kept.extend(
        send(
            &service,
            &mut world,
            conn,
            &request("CMD_GET_MYCLUB_PRESENTLIST"),
        )
        .1,
    );
    http_answer(
        &econ,
        &settings,
        "CMD_RECV_MYCLUB_PRESENT",
        &form(&[("pid", PID.to_string()), ("is_all", "YES".into())]),
    )
    .expect("answered");
    let (items, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_ITEMLIST"),
    );
    kept.extend(events);
    let boost = items
        .list("item_list")
        .unwrap()
        .iter()
        .find(|i| i.text("item_type") == Some("IMPROVE_MANAGEMENT"))
        .cloned();
    assert_eq!(boost.and_then(|b| b.num("item_effect_arg")), Some(500));

    let (coaches, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_COACHLIST"),
    );
    let coach = coaches.list("coach_list").unwrap()[0].clone();
    let uid = coach.num("coach_unique_id").unwrap();
    let base = coach.num("management").unwrap();
    let on_coach = |command: &str, n: i64| {
        ask(command, |m| {
            m.set_num("coach_unique_id", uid).set_num("use_count", n);
        })
    };
    let (raised, events) = send(
        &service,
        &mut world,
        conn,
        &on_coach("CMD_USE_MYCLUB_MANAGEMENT_ITEM", 2),
    );
    ok(&raised);
    kept.extend(events);
    let record = raised.record("coach").expect("the manager record");
    assert_eq!(
        (record.num("coach_unique_id"), record.num("management")),
        (Some(uid), Some(base + 1_000))
    );
    let (capped, events) = send(
        &service,
        &mut world,
        conn,
        &on_coach("CMD_USE_MYCLUB_MANAGEMENT_ITEM", 1),
    );
    kept.extend(events);
    assert_eq!(
        capped.record("coach").and_then(|c| c.num("management")),
        Some(1_200),
        "stops at 1,200"
    );
    let (full, _) = send(
        &service,
        &mut world,
        conn,
        &on_coach("CMD_USE_MYCLUB_MANAGEMENT_ITEM", 1),
    );
    assert_eq!(result_of(&full), Some("ERR_MANAGEMENT_MAX"));

    let (familiar, events) = send(
        &service,
        &mut world,
        conn,
        &on_coach("CMD_USE_MYCLUB_ADAPTABILITY_RATE_ITEM", 3),
    );
    ok(&familiar);
    kept.extend(events);
    assert_eq!(
        familiar
            .record("coach")
            .and_then(|c| c.num("adaptability_rate")),
        Some(120_000),
        "every item spent, capped at 120％ in thousandths"
    );
    let (short, _) = send(
        &service,
        &mut world,
        conn,
        &on_coach("CMD_USE_MYCLUB_ADAPTABILITY_RATE_ITEM", 1),
    );
    assert_eq!(result_of(&short), Some("ERR_ADAPTABILITY_MAX"));

    let on_card = |command: &str| {
        ask(command, |m| {
            m.set_num("gameplayer_unique_id", 2).set_num("use_count", 1);
        })
    };
    let (taught, events) = send(
        &service,
        &mut world,
        conn,
        &on_card("CMD_USE_MYCLUB_ADD_SKILL_ITEM"),
    );
    ok(&taught);
    kept.extend(events);
    let first = taught.num("add_skill_id").expect("a skill");
    assert!((0..41).contains(&first));
    let parameters = |m: &KvMessage| -> Vec<i64> {
        m.array("result_parameters")
            .expect("result_parameters")
            .iter()
            .filter_map(|v| v.as_i64())
            .collect()
    };
    let before = parameters(&taught);
    assert_eq!(before.len(), 108);
    let (again, events) = send(
        &service,
        &mut world,
        conn,
        &on_card("CMD_USE_MYCLUB_ADD_SKILL_ITEM"),
    );
    kept.extend(events);
    let second = again.num("add_skill_id").expect("a skill");
    assert_ne!(second, first, "an exchange teaches another skill");
    assert_eq!(
        result_of(
            &send(
                &service,
                &mut world,
                conn,
                &on_card("CMD_USE_MYCLUB_ADD_SKILL_ITEM")
            )
            .0
        ),
        Some("ERR_REFUSED")
    );
    let (moved, events) = send(
        &service,
        &mut world,
        conn,
        &on_card("CMD_USE_MYCLUB_ADD_POSITION_APTITUDE_ITEM"),
    );
    ok(&moved);
    kept.extend(events);
    let after = parameters(&moved);
    let raised: Vec<usize> = (0..108).filter(|&i| after[i] != before[i]).collect();
    assert_eq!(raised.len(), 1, "one position rating per item: {raised:?}");
    let rating = raised[0];
    assert!(
        (1..=12).contains(&rating) && before[rating] < 2 && after[rating] == 2,
        "an outfield rating raised to 2"
    );
    let (items, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_ITEMLIST"),
    );
    assert_eq!(items.num("item_list_num"), Some(0), "every item spent");
    let (main, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_MAIN_SQUAD"),
    );
    let members = main
        .record("squad")
        .and_then(|s| s.list("member_list"))
        .expect("members")
        .to_vec();
    let member = |uid: i64| {
        members
            .iter()
            .find(|m| m.num("gameplayer_unique_id") == Some(uid))
            .cloned()
            .expect("in the main squad")
    };
    let carried: Vec<i64> = member(2)
        .array("parameters")
        .expect("a changed card's member carries them")
        .iter()
        .filter_map(|v| v.as_i64())
        .collect();
    assert_eq!(carried, after);
    assert!(
        member(3).get("parameters").is_none(),
        "a member as the database has it leaves them out"
    );

    let restarted = logged_in(&config(through_sqlite("manager-items", &kept), &econ));
    let coaches = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_COACHLIST"))
        .unwrap();
    let coach = &coaches.list("coach_list").unwrap()[0];
    assert_eq!(
        (coach.num("management"), coach.num("adaptability_rate")),
        (Some(1_200), Some(120_000))
    );
    let cards = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_GAMEPLAYERLIST"))
        .unwrap();
    let card = cards
        .list("gameplayer_list")
        .unwrap()
        .iter()
        .find(|c| c.num("gameplayer_unique_id") == Some(2))
        .cloned()
        .unwrap();
    assert_eq!(
        card.record("level_info")
            .and_then(|l| l.num("add_skill_id")),
        Some(second)
    );
    let info = card.record("level_info").unwrap();
    let kept_parameters: Vec<i64> = info
        .array("parameters")
        .expect("a trained card carries its parameters")
        .iter()
        .filter_map(|v| v.as_i64())
        .collect();
    assert_eq!(
        kept_parameters, after,
        "the raised rating is kept across a restart"
    );
    assert!(info.array("enhanced_parameters").is_some());
    let untouched = cards
        .list("gameplayer_list")
        .unwrap()
        .iter()
        .find(|c| c.num("gameplayer_unique_id") == Some(3))
        .cloned()
        .unwrap();
    assert!(
        untouched
            .record("level_info")
            .unwrap()
            .get("parameters")
            .is_none(),
        "a card as the database has it leaves them out"
    );
}

/// A Skill Trainer teaches a skill the card does not hold, and a card that
/// holds ten is refused with the item kept, as the client's own screen
/// refuses it (`pes2021_myclub_items::SKILLS_HELD_MAX`).
#[test]
fn a_skill_trainer_teaches_a_skill_the_card_lacks() {
    use pes_era_keyvalue::pes2021_myclub_items::{
        ADD_SKILL_ORDER, GOALKEEPER_SKILLS, SKILL_PARAMETER,
    };
    // Every player in the database holds the first `held` of the 41 skills.
    let run = |held: usize, conn: ConnId| -> Vec<KvMessage> {
        let mut c = enabled();
        c.presents = vec![GrantConfig {
            id: 1,
            present: PresentConfig::item("ADD_SKILL", 2),
            ..Default::default()
        }];
        let mut catalogue = Catalogue::build(c, &test_database(4, 22), None).expect("a catalogue");
        for p in catalogue.players.values_mut() {
            for (s, at) in SKILL_PARAMETER.iter().enumerate() {
                p.parameters[*at] = u8::from(s < held);
            }
        }
        let econ = SharedEconomy(Arc::new(Economy::with_seed(catalogue, 2021)));
        let settings = PlayerSettings::default();
        let cfg = config(settings.clone(), &econ);
        let (mut world, service) = login(&cfg, conn);
        send(&service, &mut world, conn, &create(ESPIMAS));
        send(
            &service,
            &mut world,
            conn,
            &request("CMD_GET_MYCLUB_PRESENTLIST"),
        );
        http_answer(
            &econ,
            &settings,
            "CMD_RECV_MYCLUB_PRESENT",
            &form(&[("pid", PID.to_string()), ("is_all", "YES".into())]),
        )
        .expect("answered");
        let on_card = ask("CMD_USE_MYCLUB_ADD_SKILL_ITEM", |m| {
            m.set_num("gameplayer_unique_id", 2).set_num("use_count", 1);
        });
        let mut replies: Vec<KvMessage> = (0..2)
            .map(|_| send(&service, &mut world, conn, &on_card).0)
            .collect();
        replies.push(
            send(
                &service,
                &mut world,
                conn,
                &request("CMD_GET_MYCLUB_ITEMLIST"),
            )
            .0,
        );
        replies
    };

    let nine = run(9, ConnId(0x2021_0e00_0109));
    // The client names a taught skill through its own order of ids.
    let skill =
        |reply: &KvMessage| ADD_SKILL_ORDER[reply.num("add_skill_id").expect("a skill") as usize];
    let (first, second) = (skill(&nine[0]), skill(&nine[1]));
    assert!(
        first >= 9 && second >= 9,
        "never a skill the card holds: {first}, {second}"
    );
    assert_ne!(first, second);
    // Card 2 of the synthetic starter squad is an outfield player.
    assert!(!GOALKEEPER_SKILLS.contains(&first) && !GOALKEEPER_SKILLS.contains(&second));

    let ten = run(
        pes_era_keyvalue::pes2021_myclub_items::SKILLS_HELD_MAX,
        ConnId(0x2021_0e00_010a),
    );
    assert_eq!(result_of(&ten[0]), Some("ERR_ADD_SKILL_FULL"));
    let kept = ten[2]
        .list("item_list")
        .unwrap()
        .iter()
        .any(|i| i.text("item_type") == Some("ADD_SKILL"));
    assert!(kept, "a refused trainer is not spent");
}

/// Three duplicates of one rarity trade for a player of that rarity from the
/// rarity's list; a card not duplicated, or a trade of two, is refused.
#[test]
fn three_duplicates_trade_for_a_player_of_their_rarity() {
    let conn = ConnId(0x2021_0e00_0109);
    let mut c = enabled();
    let econ_probe = economy(enabled());
    let mut gids: Vec<i64> = econ_probe.0.catalogue.players.keys().copied().collect();
    gids.sort_unstable();
    let (dup, single) = (gids[0], gids[1]);
    let player = |gid: i64| PresentConfig {
        present_type: "PLAYER".into(),
        entity_id: gid,
        ..Default::default()
    };
    c.presents = (1..=3)
        .map(|id| GrantConfig {
            id,
            present: player(dup),
            ..Default::default()
        })
        .collect();
    c.presents.push(GrantConfig {
        id: 4,
        present: player(single),
        ..Default::default()
    });
    let econ = economy(c);
    let settings = PlayerSettings::default();
    let cfg = config(settings.clone(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    kept.extend(send(&service, &mut world, conn, &create(ESPIMAS)).1);
    kept.extend(
        send(
            &service,
            &mut world,
            conn,
            &request("CMD_GET_MYCLUB_PRESENTLIST"),
        )
        .1,
    );
    http_answer(
        &econ,
        &settings,
        "CMD_RECV_MYCLUB_PRESENT",
        &form(&[("pid", PID.to_string()), ("is_all", "YES".into())]),
    )
    .expect("answered");
    let (list, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    kept.extend(events);
    let cards: Vec<(i64, i64)> = list
        .list("gameplayer_list")
        .unwrap()
        .iter()
        .filter_map(|c| Some((c.num("gameplayer_unique_id")?, c.num("gameplayer_id")?)))
        .collect();
    let dups: Vec<i64> = cards
        .iter()
        .filter(|(_, g)| *g == dup)
        .map(|(u, _)| *u)
        .rev()
        .take(3)
        .collect();
    let lone = cards
        .iter()
        .find(|(_, g)| *g == single)
        .map(|(u, _)| *u)
        .unwrap();
    assert_eq!(dups.len(), 3);

    let rarity = list
        .list("gameplayer_list")
        .unwrap()
        .iter()
        .find(|c| c.num("gameplayer_id") == Some(dup))
        .and_then(|c| c.text("default_rarity"))
        .unwrap()
        .to_string();
    let (offer, _) = send(
        &service,
        &mut world,
        conn,
        &ask("CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_RARITY", |m| {
            m.set_text("rarity", &rarity);
        }),
    );
    ok(&offer);
    let target = offer
        .list("gameplayer_list")
        .unwrap()
        .iter()
        .filter_map(|p| p.num("gameplayer_id"))
        .find(|g| *g != dup)
        .unwrap();

    let trade = |uids: &[i64]| {
        ask("CMD_TRADE_MYCLUB_GAMEPLAYER", |m| {
            m.set_num_array("my_player_trade_list", uids)
                .set_num("target_trade_player", target);
        })
    };
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &trade(&dups[..2])).0),
        Some("ERR_PLAYERNOTEXIST"),
        "two is not a trade"
    );
    assert_eq!(
        result_of(
            &send(
                &service,
                &mut world,
                conn,
                &trade(&[dups[0], dups[1], lone])
            )
            .0
        ),
        Some("ERR_REFUSED"),
        "the lone card is no duplicate"
    );
    let (traded, events) = send(&service, &mut world, conn, &trade(&dups));
    ok(&traded);
    kept.extend(events);
    let got = traded.record("gameplayer").expect("the new card");
    assert_eq!(got.num("gameplayer_id"), Some(target));
    assert_eq!(
        got.record("level_info").and_then(|l| l.num("level")),
        Some(1),
        "signings begin at Lv.1"
    );

    let restarted = logged_in(&config(through_sqlite("trade", &kept), &econ));
    let cards = restarted
        .handler()
        .answer(&request("CMD_GET_MYCLUB_GAMEPLAYERLIST"))
        .unwrap();
    let ids: Vec<i64> = cards
        .list("gameplayer_list")
        .unwrap()
        .iter()
        .filter_map(|c| c.num("gameplayer_unique_id"))
        .collect();
    assert!(dups.iter().all(|u| !ids.contains(u)), "the three are gone");
    assert!(ids.contains(&got.num("gameplayer_unique_id").unwrap()));
}

#[test]
fn the_contract_tab_full_player_list_lists_every_open_agents_players_once() {
    let conn = ConnId(0x2021_0e00_0031);
    let mut c = with_agents();
    c.pools
        .push(pes_era_keyvalue::pes2021_myclub_config::PoolConfig {
            name: "one".into(),
            ids: vec![101_001],
            ..Default::default()
        });
    c.agents[1].pool = "one".into();
    let econ = economy(c);
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(ESPIMAS));

    // The main menu's Y sends `agent_id` 0: no agent is selected there.
    let full = ask("CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST", |m| {
        m.set_text("is_top_agent", "NO")
            .set_num("agent_id", 0)
            .set_text("is_subscription", "NO");
    });
    let (list, _) = send(&service, &mut world, conn, &full);
    ok(&list);
    let ids: Vec<i64> = list
        .list("gameplayer_list")
        .unwrap()
        .iter()
        .filter_map(|m| m.num("gameplayer_id"))
        .collect();
    assert_eq!(
        ids.len(),
        88,
        "the pools of agents 1 and 3 hold all 88; agent 2's one player is among them"
    );
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), ids.len(), "each player once");
    assert!(
        ids.iter().all(|id| *id != 0),
        "the client drops an element whose gameplayer_id is 0"
    );

    let one = ask("CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST", |m| {
        m.set_num("agent_id", 2);
    });
    assert_eq!(
        send(&service, &mut world, conn, &one)
            .0
            .num("gameplayer_list_num"),
        Some(1),
        "one agent's own pool"
    );
}

#[test]
fn a_managers_contract_extension_points_come_from_the_main_squads_matches() {
    let conn = ConnId(0x2021_0e00_0032);
    let mut c = enabled();
    c.coach_norma.vscom = 4;
    let econ = economy(c);
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    let mut kept = Vec::new();
    kept.extend(send(&service, &mut world, conn, &create(ESPIMAS)).1);

    let (info, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_USER_INFO"),
    );
    assert_eq!(
        (
            info.num("norma_point_division"),
            info.num("norma_point_sim"),
            info.num("norma_point_vscom")
        ),
        (Some(30), Some(30), Some(4)),
        "the targets the norma reply answers"
    );
    let (coaches, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_COACHLIST"),
    );
    let uid = coaches.list("coach_list").unwrap()[0]
        .num("coach_unique_id")
        .expect("a held manager");
    let norma = ask("CMD_GET_MYCLUB_COACH_CONTRACT_NORMA", |m| {
        m.set_num("coach_unique_id", uid);
    });
    let (before, _) = send(&service, &mut world, conn, &norma);
    ok(&before);
    assert_eq!(before.num("current_point_vscom"), Some(0));
    assert_eq!(before.num("norma_point_vscom"), Some(4));
    assert_eq!(before.text("is_contract_end"), Some("NO"), "Locked");

    play_vscom(&service, &mut world, conn, &mut kept, true);
    let (one_win, _) = send(&service, &mut world, conn, &norma);
    assert_eq!(one_win.num("current_point_vscom"), Some(3));
    assert_eq!(
        (
            one_win.num("current_point_division"),
            one_win.num("current_point_sim")
        ),
        (Some(0), Some(0))
    );
    assert_eq!(one_win.text("is_contract_end"), Some("NO"));
    play_vscom(&service, &mut world, conn, &mut kept, false);
    assert_eq!(
        send(&service, &mut world, conn, &norma)
            .0
            .num("current_point_vscom"),
        Some(3),
        "a loss is worth nothing"
    );
    play_vscom(&service, &mut world, conn, &mut kept, true);
    let (met, _) = send(&service, &mut world, conn, &norma);
    assert_eq!(met.num("current_point_vscom"), Some(6));
    assert_eq!(
        met.text("is_contract_end"),
        Some("YES"),
        "Extension Agreed: one category is enough"
    );
    let (coaches, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_COACHLIST"),
    );
    assert_eq!(
        coaches.list("coach_list").unwrap()[0].num("current_point_vscom"),
        Some(6),
        "the manager record agrees"
    );

    let restarted = logged_in(&config(through_sqlite("norma", &kept), &econ));
    let back = restarted.handler().answer(&norma).unwrap();
    assert_eq!(
        (
            back.num("current_point_vscom"),
            back.text("is_contract_end")
        ),
        (Some(6), Some("YES")),
        "kept across a restart"
    );

    let stranger = ask("CMD_GET_MYCLUB_COACH_CONTRACT_NORMA", |m| {
        m.set_num("coach_unique_id", uid + 1000);
    });
    let (none, _) = send(&service, &mut world, conn, &stranger);
    assert_eq!(
        (
            none.num("current_point_vscom"),
            none.text("is_contract_end")
        ),
        (Some(0), Some("NO"))
    );
}

/// The auction house through the handler: the lots a search finds, a bid
/// that debits the wallet and lists the lot on the Watch List, the detail
/// watch reporting nothing until the lot changes, the house kept as a server
/// setting in the same outcome as the wallet, and read back after a restart.
#[test]
fn an_auction_bid_debits_the_wallet_and_the_house_is_kept_as_a_setting() {
    let conn = ConnId(0x2021_0e00_00a1);
    let mut cfg = enabled();
    cfg.auctions.enabled = true;
    let econ = economy(cfg);
    let settings = PlayerSettings::default();
    let cfg = config(settings.clone(), &econ);
    let (mut world, service) = login(&cfg, conn);
    // Any economy request opens the round due, here the club's creation.
    let (_, events) = send(&service, &mut world, conn, &create(VALENY));
    let stored: Vec<&String> = events
        .iter()
        .filter_map(|e| match e {
            Event::SettingSaved { key, value } if key == "pes2021.myclub.auctions" => Some(value),
            _ => None,
        })
        .collect();
    assert_eq!(stored.len(), 1, "opening the round is kept: {events:?}");
    let (search, events) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_REFINE_SEARCH_AUCTION_LIST"),
    );
    ok(&search);
    assert!(
        events
            .iter()
            .all(|e| !matches!(e, Event::SettingSaved { .. })),
        "a read changes nothing"
    );
    assert_eq!(
        search.num("total_auction_info_list_num"),
        Some(5),
        "one round of the default five lots"
    );
    let lot = search.list("auction_info_list").unwrap()[0].clone();
    assert_eq!(lot.text("auction_state"), Some("AUCTION_USER_STATE_NONE"));

    let product = lot.num("product_id").unwrap();
    let mut detail = request("CMD_GET_MYCLUB_AUCTION_SCOUT_DETAIL");
    detail.set_num("product_id", product);
    let (detail, _) = send(&service, &mut world, conn, &detail);
    let d = detail.record("auction_scout_detail").expect("a detail");
    let start = d.num("price_start").unwrap();
    let (watch, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL"),
    );
    assert!(
        watch.get("update_auction_scout_detail").is_none(),
        "nothing changed since the detail"
    );

    let mut bid = request("CMD_TENDER_MYCLUB_AUCTION_SCOUT");
    bid.set_num("product_id", product)
        .set_num("tender_gp", start)
        .set_text("is_finalround", "NO");
    let (reply, events) = send(&service, &mut world, conn, &bid);
    ok(&reply);
    assert_eq!(reply.num("gp"), Some(100_000 - start));
    let d = reply.record("auction_scout_detail").unwrap();
    assert_eq!(
        d.text("auction_state"),
        Some("AUCTION_USER_STATE_HIGHEST_BIDER")
    );
    assert_eq!(
        (d.num("my_price"), d.num("bid_num")),
        (Some(start), Some(1))
    );
    let keys = saved_keys(&events);
    assert!(
        keys.iter().any(|k| k == "pes2021.myclub.wallet"),
        "{keys:?}"
    );
    let house = events
        .iter()
        .find_map(|e| match e {
            Event::SettingSaved { key, value } if key == "pes2021.myclub.auctions" => {
                Some(value.clone())
            }
            _ => None,
        })
        .expect("the bid keeps the house");
    let (watch, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL"),
    );
    let update = watch
        .record("update_auction_scout_detail")
        .expect("the bid changed the lot");
    assert_eq!(update.num("auction_agent_id"), Some(product));
    assert_eq!(update.text("is_finished"), Some("NO"));

    let (list, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_AUCTION_WATCH_LIST"),
    );
    assert_eq!(
        list.num("total_auction_info_list_num"),
        Some(1),
        "the lot bid on"
    );
    assert_eq!(
        list.list("auction_info_list").unwrap()[0].text("is_bid"),
        Some("YES")
    );
    let (refunds, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_REQWATCH_MYCLUB_AUCTION_REFUNDED_GP"),
    );
    ok(&refunds);
    assert!(
        refunds.get("refunded_gp_list").is_none() && refunds.get("total_gp").is_none(),
        "nothing returned yet"
    );

    let mut wish = request("CMD_ADD_MYCLUB_AUCTION_WISH_LIST");
    wish.set_record("skill", lot.record("skill").unwrap().clone())
        .set_num("grade", lot.num("grade").unwrap());
    ok(&send(&service, &mut world, conn, &wish).0);
    let (wishes, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_AUCTION_WISH_LIST"),
    );
    let w = &wishes.list("wish_info_list").unwrap()[0];
    assert_eq!(
        (w.num("wishlist_id"), w.text("is_exhibited")),
        (Some(1), Some("YES"))
    );
    let mut ranking = request("CMD_GET_MYCLUB_AUCTION_PRICE_RANKING");
    ranking.set_text("ranking_kind", "ALL");
    ok(&send(&service, &mut world, conn, &ranking).0);

    // A restart: the house comes back from the setting, the bid in it.
    let restarted = economy({
        let mut c = enabled();
        c.auctions.enabled = true;
        c
    });
    restarted.restore_auctions(&house);
    let lot = restarted.auctions().lot(product).cloned().expect("kept");
    assert_eq!(lot.bids.len(), 1);
    assert_eq!(lot.bids[0].held, start);
}

/// Off by default: a bid is still refused as unaffordable and no lot exists.
#[test]
fn auctions_stay_closed_unless_enabled() {
    let conn = ConnId(0x2021_0e00_00a2);
    let econ = economy(enabled());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(VALENY));
    let mut bid = request("CMD_TENDER_MYCLUB_AUCTION_SCOUT");
    bid.set_num("product_id", 1).set_num("tender_gp", 10);
    let (reply, _) = send(&service, &mut world, conn, &bid);
    assert_eq!(
        reply.text(envelope::RESULT),
        Some("ERR_INSUFFICIENT_TENDER_GP")
    );
    assert!(econ.auctions().lots.is_empty());
}

/// Tactical Training raises every Team Instruction value of the squad's
/// cards, takes the items, keeps the values on the cards, and is refused
/// with the client's own code once everyone is at 99.
#[test]
fn tactical_training_raises_the_squad_and_stops_at_99() {
    let conn = ConnId(0x2021_0e00_00b1);
    let mut cfg = enabled();
    cfg.tactical_training.step = 60;
    let econ = economy(cfg);
    let settings = PlayerSettings::default();
    let cfg = config(settings.clone(), &econ);
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(VALENY));
    let mut book = Book::load(&settings, PID);
    book.items.insert(
        (pes_era_keyvalue::pes2021_myclub_items::TACTICS_TRAINING, 0),
        3,
    );
    assert!(settings.save_all(PID, &book.changes()));

    let (list, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    assert!(
        list.list("gameplayer_list")
            .unwrap()
            .iter()
            .all(|c| c.get("concept").is_none()),
        "untrained cards as before"
    );

    let mut train = request("CMD_USE_MYCLUB_TACTICAL_TRAINING");
    train
        .set_num("squad_id", 1)
        .set_text("is_offensive_formation", "YES")
        .set_num("use_count", 1);
    let (reply, events) = send(&service, &mut world, conn, &train);
    ok(&reply);
    let cards = reply.list("gameplayer_list").expect("the squad's cards");
    assert_eq!(cards.len(), 18, "the starter squad");
    let concept = cards[0].record("concept").expect("trained");
    assert_eq!(
        concept.num("transition_counter"),
        Some(60),
        "18 members: one step"
    );
    assert!(saved_keys(&events)
        .iter()
        .any(|k| k == "pes2021.myclub.cards.0"));
    let (list, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    let trained = list
        .list("gameplayer_list")
        .unwrap()
        .iter()
        .filter(|c| c.get("concept").is_some())
        .count();
    assert_eq!(trained, 18, "kept on the cards");

    let (reply, _) = send(&service, &mut world, conn, &train);
    ok(&reply);
    assert_eq!(
        reply.list("gameplayer_list").unwrap()[0]
            .record("concept")
            .unwrap()
            .num("first_df_safety"),
        Some(99)
    );
    let (reply, _) = send(&service, &mut world, conn, &train);
    assert_eq!(reply.text(envelope::RESULT), Some("ERR_CONCEPT_ALL_MAX"));
    assert_eq!(
        Book::load(&settings, PID).items.values().sum::<i64>(),
        1,
        "two used, the refused one kept"
    );
}

/// A vs COM match played inside a `COM` event's mode credits that event's
/// run: the economy knows the side the player took, the event counts the
/// outcome.
#[test]
fn a_vs_com_result_in_a_com_event_credits_the_event() {
    use pes_era_keyvalue::competitions::{self as comp, Schedule};
    let conn = ConnId(0x2021_0e00_00c1);
    let econ = economy(enabled());
    let now = comp::now();
    let schedule = pes_era_keyvalue::competitions::SharedSchedule::new(Schedule {
        events: vec![comp::Event {
            id: 41,
            mode: "COM".into(),
            kind: "LEAGUE".into(),
            name: "COM Cup".into(),
            start: now - 3_600,
            end: now + 86_400,
            entry_type: "NOTYPE".into(),
            clear_match_num: 3,
            clear_win_point: 3,
            ..Default::default()
        }],
        ..Default::default()
    });
    let cfg = Pes2021Config {
        schedule,
        ..config(PlayerSettings::default(), &econ)
    };
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(VALENY));
    let mut join = request("CMD_JOIN_COMPEV");
    join.set_text("compe_mode", "COM")
        .set_num("compe_id", 41)
        .set_text("compe_cpu_level", "NORMAL");
    ok(&send(&service, &mut world, conn, &join).0);
    let mut mode = request("CMD_JOIN_COMPEV_MODE");
    mode.set_text("compe_mode", "COM");
    send(&service, &mut world, conn, &mode);

    let (opponent, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_VSCOM_OPPONENT"),
    );
    let side = own_side(&opponent);
    let mut result = request("CMD_SET_MYCLUB_VSCOM_GAMERESULT");
    result
        .set_text("winner_side", &format!("WINNER_{side}"))
        .set_text("gameend_reason", "NORMAL");
    let (reply, events) = send(&service, &mut world, conn, &result);
    ok(&reply);
    assert!(
        saved_keys(&events).contains(&comp::event_progress_key(41)),
        "{:?}",
        saved_keys(&events)
    );

    let mut menu = request("CMD_GET_COMPEV_MAINMENU_INFO");
    menu.set_text("compe_mode", "COM").set_num("compe_id", 41);
    let (reply, _) = send(&service, &mut world, conn, &menu);
    assert_eq!(
        (reply.num("win_point"), reply.num("progress_game_count")),
        (Some(3), Some(1))
    );
}

#[test]
fn a_vs_com_result_credits_the_event_when_the_mode_is_joined_before_the_event() {
    use pes_era_keyvalue::competitions::{self as comp, Schedule};
    let conn = ConnId(0x2021_0e00_00c1);
    let econ = economy(enabled());
    let now = comp::now();
    let schedule = pes_era_keyvalue::competitions::SharedSchedule::new(Schedule {
        events: vec![comp::Event {
            id: 41,
            mode: "COM".into(),
            kind: "LEAGUE".into(),
            name: "COM Cup".into(),
            start: now - 3_600,
            end: now + 86_400,
            entry_type: "NOTYPE".into(),
            clear_match_num: 3,
            clear_win_point: 3,
            ..Default::default()
        }],
        ..Default::default()
    });
    let cfg = Pes2021Config {
        schedule,
        ..config(PlayerSettings::default(), &econ)
    };
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(VALENY));
    let mut join = request("CMD_JOIN_COMPEV");
    join.set_text("compe_mode", "COM")
        .set_num("compe_id", 41)
        .set_text("compe_cpu_level", "NORMAL");
    let mut mode = request("CMD_JOIN_COMPEV_MODE");
    mode.set_text("compe_mode", "COM");
    send(&service, &mut world, conn, &mode);
    ok(&send(&service, &mut world, conn, &join).0);

    let (opponent, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_VSCOM_OPPONENT"),
    );
    let side = own_side(&opponent);
    let mut result = request("CMD_SET_MYCLUB_VSCOM_GAMERESULT");
    result
        .set_text("winner_side", &format!("WINNER_{side}"))
        .set_text("gameend_reason", "NORMAL");
    let (reply, events) = send(&service, &mut world, conn, &result);
    ok(&reply);
    assert!(
        saved_keys(&events).contains(&comp::event_progress_key(41)),
        "{:?}",
        saved_keys(&events)
    );

    let mut menu = request("CMD_GET_COMPEV_MAINMENU_INFO");
    menu.set_text("compe_mode", "COM").set_num("compe_id", 41);
    let (reply, _) = send(&service, &mut world, conn, &menu);
    assert_eq!(
        (reply.num("win_point"), reply.num("progress_game_count")),
        (Some(3), Some(1))
    );
}

#[test]
fn a_lost_vs_com_match_counts_as_a_game_of_the_event() {
    use pes_era_keyvalue::competitions::{self as comp, Schedule};
    let conn = ConnId(0x2021_0e00_00c1);
    let econ = economy(enabled());
    let now = comp::now();
    let schedule = pes_era_keyvalue::competitions::SharedSchedule::new(Schedule {
        events: vec![comp::Event {
            id: 41,
            mode: "COM".into(),
            kind: "LEAGUE".into(),
            name: "COM Cup".into(),
            start: now - 3_600,
            end: now + 86_400,
            entry_type: "NOTYPE".into(),
            clear_match_num: 3,
            clear_win_point: 3,
            ..Default::default()
        }],
        ..Default::default()
    });
    let cfg = Pes2021Config {
        schedule,
        ..config(PlayerSettings::default(), &econ)
    };
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(VALENY));
    let mut join = request("CMD_JOIN_COMPEV");
    join.set_text("compe_mode", "COM")
        .set_num("compe_id", 41)
        .set_text("compe_cpu_level", "NORMAL");
    let mut mode = request("CMD_JOIN_COMPEV_MODE");
    mode.set_text("compe_mode", "COM");
    send(&service, &mut world, conn, &mode);
    ok(&send(&service, &mut world, conn, &join).0);

    let (opponent, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_VSCOM_OPPONENT"),
    );
    let side = own_side(&opponent);
    let mut result = request("CMD_SET_MYCLUB_VSCOM_GAMERESULT");
    result
        .set_text(
            "winner_side",
            if side == "HOME" {
                "WINNER_AWAY"
            } else {
                "WINNER_HOME"
            },
        )
        .set_text("gameend_reason", "NORMAL");
    let (reply, events) = send(&service, &mut world, conn, &result);
    ok(&reply);
    assert!(
        saved_keys(&events).contains(&comp::event_progress_key(41)),
        "{:?}",
        saved_keys(&events)
    );

    let mut menu = request("CMD_GET_COMPEV_MAINMENU_INFO");
    menu.set_text("compe_mode", "COM").set_num("compe_id", 41);
    let (reply, _) = send(&service, &mut world, conn, &menu);
    assert_eq!(
        (reply.num("win_point"), reply.num("progress_game_count")),
        (Some(0), Some(1))
    );
}

/// Contract > Loan Contract: the market always offers someone (the client
/// refuses an empty list with `C_NDZS_0112`), and a loan is charged and
/// joins the club on loan.
#[test]
fn the_loan_market_offers_players_and_a_loan_joins_the_club() {
    let conn = ConnId(0x2021_0e00_010b);
    let econ = economy(enabled());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(ESPIMAS));
    let (market, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_RENTAL_GAMEPLAYERLIST"),
    );
    ok(&market);
    let offers = market
        .list("rental_gameplayer_list")
        .expect("offers")
        .to_vec();
    assert!(
        !offers.is_empty() && market.num("rental_gameplayer_list_num") == Some(offers.len() as i64)
    );
    let first = &offers[0];
    assert_eq!(
        (first.num("gp"), first.num("pes_point")),
        (Some(1_000), Some(20))
    );
    let gid = first
        .record("gameplayer")
        .and_then(|g| g.num("gameplayer_id"))
        .expect("a card");
    assert_eq!(
        first.record("gameplayer").and_then(|g| g.text("is_rental")),
        Some("YES")
    );

    let (before, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    let held = before.list("gameplayer_list").unwrap().len();
    let (rented, _) = send(
        &service,
        &mut world,
        conn,
        &ask("CMD_RENT_MYCLUB_GAMEPLAYER", |m| {
            m.set_num("gameplayer_id", gid)
                .set_text("use_pes_point", "NO");
        }),
    );
    ok(&rented);
    let card = rented.record("gameplayer").expect("the loan");
    assert_eq!(
        (card.num("gameplayer_id"), card.text("is_rental")),
        (Some(gid), Some("YES"))
    );
    let (after, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_GAMEPLAYERLIST"),
    );
    assert_eq!(after.list("gameplayer_list").unwrap().len(), held + 1);
    let (refused, _) = send(
        &service,
        &mut world,
        conn,
        &ask("CMD_RENT_MYCLUB_GAMEPLAYER", |m| {
            m.set_num("gameplayer_id", 1)
                .set_text("use_pes_point", "NO");
        }),
    );
    assert_eq!(
        result_of(&refused),
        Some("ERR_REFUSED"),
        "a player not offered"
    );
}

/// The detail watch is pushed behind the heartbeat, because the client never
/// sends it as a request: a heartbeat after the lot changed carries
/// `CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL` with `rqid` 0, once, and a
/// heartbeat with nothing new carries nothing.
#[test]
fn a_changed_lot_is_pushed_to_its_viewer_behind_the_heartbeat() {
    let conn = ConnId(0x2021_0e00_00a2);
    let mut cfg = enabled();
    cfg.auctions.enabled = true;
    let econ = economy(cfg);
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(VALENY));
    let (search, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_REFINE_SEARCH_AUCTION_LIST"),
    );
    let product = search.list("auction_info_list").unwrap()[0]
        .num("product_id")
        .unwrap();
    let mut detail = request("CMD_GET_MYCLUB_AUCTION_SCOUT_DETAIL");
    detail.set_num("product_id", product);
    let (detail_reply, _) = send(&service, &mut world, conn, &detail);
    let start = detail_reply
        .record("auction_scout_detail")
        .unwrap()
        .num("price_start")
        .unwrap();

    let heartbeat = {
        let mut m = KvMessage::new();
        m.set_text("msg", "CMD_SEND_HEARTBEAT").set_num("rqid", 7);
        m
    };
    let beat = |world: &mut World| {
        let handler = service.handler();
        let reply = KvMessage::new();
        let pushes = handler.follow_up(&heartbeat, &reply);
        if let Some(command) = handler.world_side_effect(conn, &heartbeat) {
            world.apply(command);
        }
        pushes
    };
    assert!(
        beat(&mut world).is_empty(),
        "nothing changed since the detail"
    );

    let mut bid = request("CMD_TENDER_MYCLUB_AUCTION_SCOUT");
    bid.set_num("product_id", product)
        .set_num("tender_gp", start)
        .set_text("is_finalround", "NO");
    ok(&send(&service, &mut world, conn, &bid).0);
    let pushes = beat(&mut world);
    assert_eq!(pushes.len(), 1, "{pushes:?}");
    assert_eq!(
        pushes[0].command(),
        Some("CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL")
    );
    assert_eq!(pushes[0].num("rqid"), Some(0));
    assert_eq!(
        pushes[0]
            .record("update_auction_scout_detail")
            .unwrap()
            .num("auction_agent_id"),
        Some(product)
    );
    assert!(beat(&mut world).is_empty(), "once");
}

#[test]
fn a_tuned_agent_changes_its_price_draws_rates_and_availability_without_a_restart() {
    use pes_era_keyvalue::pes2021_myclub_config::Rates;
    use pes_era_keyvalue::pes2021_myclub_tuning::{Tuning, TuningSet, Window};
    let conn = ConnId(0x2021_0e00_0206);
    let econ = economy(with_agents());
    let cfg = config(PlayerSettings::default(), &econ);
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(ESPIMAS));
    let mut done = request("CMD_SEND_MYCLUB_PROGRESS_STATUS");
    done.set_text("status", "PROGRESS_INFO_MYCLUB");
    send(&service, &mut world, conn, &done);
    let market = || {
        service
            .handler()
            .answer(&request("CMD_GET_MYCLUB_MARKET_AGENTLIST"))
            .expect("answered")
    };
    assert_eq!(market().num("market_agent_list_num"), Some(3));

    let mut set = TuningSet::default();
    set.agents.insert(
        1,
        Tuning {
            gp: Some(2_000),
            draws: Some(3),
            rates: Some(Rates {
                bronze: 7,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    set.agents.insert(
        2,
        Tuning {
            off: true,
            ..Default::default()
        },
    );
    let json = econ.set_tuning(set.clone()).expect("a valid set");
    let listed = market();
    assert_eq!(
        listed.num("market_agent_list_num"),
        Some(2),
        "agent 2 is off"
    );
    let first = &listed.list("market_agent_list").unwrap()[0];
    assert_eq!(
        (
            first.num("gp"),
            first.record("agent").and_then(|a| a.num("get_player_num"))
        ),
        (Some(2_000), Some(3))
    );
    assert_eq!(econ.agent(1).unwrap().by_rarity[0].1, 7);

    let draw = ask("CMD_USE_MYCLUB_AGENT", |m| {
        m.set_num("agent_id", 1).set_text("use_pes_point", "NO");
    });
    let (drawn, _) = send(&service, &mut world, conn, &draw);
    ok(&drawn);
    assert_eq!(drawn.num("gameplayer_list_num"), Some(3));
    assert_eq!(drawn.num("gp"), Some(98_000), "charged the tuned price");
    let off = ask("CMD_USE_MYCLUB_AGENT", |m| {
        m.set_num("agent_id", 2);
    });
    assert_eq!(
        result_of(&send(&service, &mut world, conn, &off).0),
        Some("ERR_REFUSED")
    );

    // A set that does not fit the catalogue changes nothing, whole.
    let mut bad = set.clone();
    bad.agents.insert(
        3,
        Tuning {
            draws: Some(11),
            ..Default::default()
        },
    );
    assert!(econ.set_tuning(bad).unwrap_err().contains("agent 3"));
    let mut unknown = TuningSet::default();
    unknown.agents.insert(
        99,
        Tuning {
            gp: Some(1),
            ..Default::default()
        },
    );
    assert!(econ.set_tuning(unknown).is_err());
    let mut closed_first = TuningSet::default();
    closed_first.agents.insert(
        3,
        Tuning {
            window: Some(Window {
                opens: Some(200),
                closes: Some(100),
            }),
            ..Default::default()
        },
    );
    assert!(econ.set_tuning(closed_first).is_err());
    assert_eq!(econ.tuning(), set);

    // The kept JSON puts the same set back on a fresh economy; an empty set
    // returns the configured values.
    let fresh = economy(with_agents());
    fresh.restore_tuning(&json).expect("restores");
    assert_eq!(fresh.tuning(), set);
    assert!(fresh
        .restore_tuning("{\"agents\":{\"99\":{\"gp\":1}}}")
        .is_err());
    assert_eq!(fresh.tuning(), set, "a refused set leaves the one in force");
    econ.set_tuning(TuningSet::default()).unwrap();
    let back = market();
    assert_eq!(back.num("market_agent_list_num"), Some(3));
    assert_eq!(
        back.list("market_agent_list").unwrap()[0].num("gp"),
        Some(10_000)
    );
}

#[test]
fn a_tuned_store_product_changes_its_price_and_closes_without_a_restart() {
    use pes_era_keyvalue::pes2021_myclub_config::ProductConfig;
    use pes_era_keyvalue::pes2021_myclub_tuning::{Tuning, TuningSet};
    let conn = ConnId(0x2021_0e00_0106);
    let mut c = enabled();
    c.start.efp = 160;
    c.store = vec![
        ProductConfig {
            product_id: 1,
            name: "A striker".into(),
            price: 100,
            present: PresentConfig {
                present_type: "PLAYER".into(),
                entity_id: 104_002,
                level: 5,
                ..Default::default()
            },
            ..Default::default()
        },
        ProductConfig {
            product_id: 2,
            name: "Tickets".into(),
            price: 30,
            present: PresentConfig::item("EXTEND_PLAYER", 3),
            ..Default::default()
        },
    ];
    let econ = economy(c);
    let settings = PlayerSettings::default();
    let cfg = config(settings.clone(), &econ);
    let (mut world, service) = login(&cfg, conn);
    send(&service, &mut world, conn, &create(ESPIMAS));

    let mut set = TuningSet::default();
    set.products.insert(
        1,
        Tuning {
            price: Some(40),
            limit: Some(1),
            ..Default::default()
        },
    );
    set.products.insert(
        2,
        Tuning {
            off: true,
            ..Default::default()
        },
    );
    econ.set_tuning(set).expect("a valid set");
    let (store, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_MYCLUB_EFP_EXCHANGE_STORELIST"),
    );
    let products = store.list("store_list").unwrap();
    assert_eq!(products.len(), 1, "product 2 is off");
    assert_eq!(
        (products[0].num("price"), products[0].num("limit_count")),
        (Some(40), Some(1))
    );
    let exchange = |product: i64| {
        http_answer(
            &econ,
            &settings,
            "CMD_EXCHANGE_E_FOOTBALL_POINT",
            &form(&[
                ("pid", PID.to_string()),
                ("product_id", product.to_string()),
            ]),
        )
        .expect("answered")
    };
    let bought = exchange(1);
    assert_eq!(
        (bought.text("result"), bought.num("e_football_point_num")),
        (Some("NOERR"), Some(120)),
        "charged the tuned price"
    );
    assert_eq!(exchange(1).text("result"), Some("ERR_ENABLE_BUY_NUM"));
    assert_eq!(exchange(2).text("result"), Some("ERR_REFUSED"));

    // An agent field on a product, or a product that is not configured, is refused.
    let mut wrong = TuningSet::default();
    wrong.products.insert(
        1,
        Tuning {
            gp: Some(5),
            ..Default::default()
        },
    );
    assert!(econ.set_tuning(wrong).is_err());
    let mut missing = TuningSet::default();
    missing.products.insert(
        9,
        Tuning {
            price: Some(1),
            ..Default::default()
        },
    );
    // A tuning of a product that is not defined is dropped, not stored: removing
    // a defined product removes its tuning with it.
    assert!(econ.set_tuning(missing).is_ok());
    assert_eq!(econ.tuning().products.len(), 0);
}
