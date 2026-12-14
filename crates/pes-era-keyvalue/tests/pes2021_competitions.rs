//! Events, eFootball League, Matchday and the player's own myClub state,
//! through the chain a PES 2021 or PES 2017 connection runs.
//!
//! Each test logs a player in the way a real connection does, sends the
//! requests a client sends, hands every side effect to a real World, and reads
//! the replies. The ones that keep something follow it through SQLite and a
//! fresh store, as `pes-server` seeds itself at start.

use pes_era_keyvalue::competitions::{self as comp, Schedule, SharedSchedule};
use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2021::{profile, Pes2021Config, Pes2021Profile};
use pes_era_keyvalue::player_settings::PlayerSettings;
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::{KvMessage, Title};
use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::Event;
use pes_world::{Command, ConnId, World};

const PID: i64 = 141458799;
const OTHER: i64 = 39734314;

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

/// An event, a league and a Matchday that are all open now.
fn schedule() -> SharedSchedule {
    let now = comp::now();
    SharedSchedule::new(Schedule {
        events: vec![
            comp::Event {
                id: 11,
                mode: "EVENT".into(),
                kind: "LEAGUE".into(),
                name: "Weekend Cup".into(),
                start: now - 3_600,
                end: now + 86_400,
                entry_type: "NOTYPE".into(),
                entry_player_num: Some(1),
                difficulty: Some("COMPE_DIFFICULTY_2".into()),
                clear_match_num: 2,
                clear_win_point: 4,
                ..Default::default()
            },
            comp::Event {
                id: 12,
                mode: "EVENT".into(),
                kind: "KO".into(),
                name: "Later".into(),
                start: now + 86_400,
                end: now + 2 * 86_400,
                entry_type: "NOTYPE".into(),
                precondition: Some(11),
                ..Default::default()
            },
        ],
        leagues: vec![comp::League {
            id: 21,
            name: "Autumn League".into(),
            match_type: "PES_LEAGUE_MATCH_1VS1".into(),
            start_date: now - 3_600,
            end_date: now + 86_400,
            entry_limit_date: now + 86_400,
            match_end_date: now + 86_400,
            overview: "Play five matches.".into(),
            team_ids: vec![101, 102],
            ..Default::default()
        }],
        matchdays: vec![comp::Matchday {
            id: 31,
            name: "Derby".into(),
            match_type: "SINGLE_MATCH".into(),
            squad_type: "MATCHDAY_SQUAD_MYCLUB".into(),
            group_type: "MATCHDAY_GROUP_TYPE_TEAM".into(),
            rating_rank: "MATCHDAY_RATING_RANK_NONE".into(),
            start_date: now - 3_600,
            entry_limit_date: now + 3_600,
            end_group_match_date: now + 3_600,
            pickup_member_date: now + 3_600,
            end_date: now + 7_200,
            group_a: comp::MatchdayGroup {
                name: "Reds".into(),
                description: String::new(),
                team_ids: vec![101],
            },
            group_b: comp::MatchdayGroup {
                name: "Blues".into(),
                description: String::new(),
                team_ids: vec![102],
            },
            ..Default::default()
        }],
    })
}

fn config(settings: PlayerSettings) -> Pes2021Config {
    Pes2021Config {
        schedule: schedule(),
        settings,
        ..Default::default()
    }
}

/// A World with the player logged in and selected on `conn`, through the
/// chain's own side effects.
fn login(title: Title, config: &Pes2021Config, conn: ConnId) -> (World, Pes2021Profile) {
    let mut world = World::new([]);
    world.apply(Command::Connected { conn, title });
    let service = profile(title, config);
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

/// A new connection's chain after its login was answered: reads answer for
/// the logged-in player, as they would after a restart.
fn logged_in(title: Title, config: &Pes2021Config) -> Pes2021Profile {
    let service = profile(title, config);
    let mut login = request("CMD_LOGIN");
    login.set_text("username", &format!("{:x}", steam_id(PID)));
    service.handler().answer(&login);
    service
}

/// Answer `m` as the runtime does, then hand its side effect to the World and
/// return the reply and what the World recorded.
fn send(
    service: &Pes2021Profile,
    world: &mut World,
    conn: ConnId,
    m: &KvMessage,
) -> (KvMessage, Vec<Event>) {
    let reply = service.handler().answer(m).expect("answered");
    let events = match service.handler().world_side_effect(conn, m) {
        Some(command) => world.apply(command).events,
        None => Vec::new(),
    };
    (reply, events)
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
    let path =
        std::env::temp_dir().join(format!("pes-competitions-{name}-{}.db", std::process::id()));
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

fn result_of(side: &str, home: i64, away: i64) -> KvMessage {
    let mut m = request("CMD_SEND_GAME_RESULT");
    m.set_text("side", side)
        .set_num("home_score", home)
        .set_num("away_score", away);
    m.set_num("home_team_id", 101).set_num("away_team_id", 102);
    m
}

fn ok(reply: &KvMessage) {
    assert_eq!(reply.text(envelope::RESULT), Some("NOERR"), "{reply:?}");
}

#[test]
fn an_event_run_is_listed_joined_credited_cleared_and_survives_a_restart() {
    let conn = ConnId(0x2021_0c00_0001);
    let cfg = config(PlayerSettings::default());
    let (mut world, service) = login(Title::Pes2021, &cfg, conn);
    let mut all_events = Vec::new();

    let mut list = request("CMD_GET_COMPEV_LIST");
    list.set_text("compe_list_kind", "NOW_PLAY")
        .set_text("compe_mode", "EVENT");
    let (reply, _) = send(&service, &mut world, conn, &list);
    ok(&reply);
    assert_eq!(reply.text("compe_list_kind"), Some("NOW_PLAY"));
    assert_eq!(
        reply.num("compe_num"),
        Some(1),
        "the later event is not running yet"
    );
    let event = &reply.list("compe_list").expect("a list")[0];
    assert_eq!(event.num("compe_id"), Some(11));
    assert_eq!(event.text("compe_kind"), Some("LEAGUE"));
    assert_eq!(event.text("difficulty"), Some("COMPE_DIFFICULTY_2"));
    assert_eq!(event.text("is_cleared"), Some("NO"));
    assert_eq!(event.num("entry_player_num"), Some(1));
    assert!(
        event.get("entry_national_id").is_none(),
        "unset limits are left to the client"
    );

    let mut join = request("CMD_JOIN_COMPEV");
    join.set_text("compe_mode", "EVENT")
        .set_num("compe_id", 11)
        .set_text("compe_cpu_level", "NORMAL");
    let (reply, events) = send(&service, &mut world, conn, &join);
    ok(&reply);
    assert_eq!(
        saved_keys(&events),
        [comp::event_entry_key("EVENT"), comp::event_progress_key(11)]
    );
    all_events.extend(events);

    // A result outside the mode's menus counts for nothing.
    let (_, events) = send(&service, &mut world, conn, &result_of("HOME", 2, 0));
    assert!(saved_keys(&events).is_empty(), "{events:?}");

    let mut mode = request("CMD_JOIN_COMPEV_MODE");
    mode.set_text("compe_mode", "EVENT");
    send(&service, &mut world, conn, &mode);
    for (side, home, away) in [("HOME", 2, 1), ("AWAY", 1, 1)] {
        let (reply, events) = send(&service, &mut world, conn, &result_of(side, home, away));
        ok(&reply);
        assert_eq!(
            saved_keys(&events),
            [comp::event_progress_key(11), comp::event_rating_key(11)]
        );
        all_events.extend(events);
    }

    let mut menu = request("CMD_GET_COMPEV_MAINMENU_INFO");
    menu.set_text("compe_mode", "EVENT").set_num("compe_id", 11);
    let (reply, _) = send(&service, &mut world, conn, &menu);
    assert_eq!(reply.text("status"), Some("END"));
    assert_eq!(
        reply.text("compe_result"),
        Some("FINISHWIN"),
        "4 points reaches clear_win_point"
    );
    assert_eq!(reply.num("win_point"), Some(4));
    assert_eq!(reply.num("progress_game_count"), Some(2));
    assert_eq!(reply.num("clear_count"), Some(1));
    assert_eq!(reply.text("cpu_level"), Some("NORMAL"));

    // Clearing it unlocks the event that names it as its precondition.
    let mut info = request("CMD_GET_COMPEV_INFO");
    info.set_text("compe_mode", "EVENT").set_num("compe_id", 12);
    let (reply, _) = send(&service, &mut world, conn, &info);
    let data = reply.record("compe_data").expect("compe_data");
    assert_eq!(
        data.record("compe_info").and_then(|i| i.text("is_locked")),
        Some("NO")
    );
    assert_eq!(data.text("precondition_compe_name"), Some("Weekend Cup"));

    let restarted = logged_in(
        Title::Pes2021,
        &config(through_sqlite("event", &all_events)),
    );
    let mut mine = request("CMD_GET_COMPEV_MYENTRY_COMPEID");
    mine.set_text("compe_mode", "EVENT");
    let reply = restarted.handler().answer(&mine).expect("answered");
    assert_eq!(reply.num("compe_id"), Some(11));
    assert_eq!(reply.text("compe_cpu_level"), Some("NORMAL"));
    assert_eq!(reply.num("progress_game_count"), Some(2));
}

#[test]
fn an_event_that_is_not_open_is_refused_and_nothing_is_kept() {
    let conn = ConnId(0x2021_0c00_0002);
    let cfg = config(PlayerSettings::default());
    let (mut world, service) = login(Title::Pes2021, &cfg, conn);
    // The results are ones the client's table lists for each command: an
    // entry before the start has its own, a re-entry has no such row.
    for (command, id, result) in [
        ("CMD_JOIN_COMPEV", 12, "ERR_COMPE_BEFORE_ENTRYTIME"),
        ("CMD_REENTRY_COMPEV", 12, "ERR_COMPE_NOTFOUND"),
        ("CMD_JOIN_COMPEV", 99, "ERR_COMPE_NOTFOUND"),
    ] {
        let mut join = request(command);
        join.set_text("compe_mode", "EVENT").set_num("compe_id", id);
        let (reply, events) = send(&service, &mut world, conn, &join);
        assert_eq!(reply.text(envelope::RESULT), Some(result), "{command} {id}");
        assert!(events.is_empty());
    }
}

#[test]
fn an_efootball_league_table_follows_reported_results() {
    let conn = ConnId(0x2021_0c00_0003);
    let settings = PlayerSettings::default();
    // Somebody already in the table, with one win.
    let mut rival = comp::Standing {
        name: "Rival".into(),
        team_id: 102,
        ..Default::default()
    };
    rival.apply(
        comp::MatchOutcome {
            scored: 1,
            conceded: 0,
        },
        1,
    );
    settings.tag_title(OTHER, "pes2021");
    settings.save(OTHER, &comp::league_standing_key(21), rival.to_fields());
    let cfg = config(settings);
    let (mut world, service) = login(Title::Pes2021, &cfg, conn);

    let mut join = request("CMD_JOIN_PESLEAGUE_COMPE");
    join.set_num("compe_id", 21).set_num("team_id", 101);
    let (reply, events) = send(&service, &mut world, conn, &join);
    ok(&reply);
    assert_eq!(
        saved_keys(&events),
        [
            comp::LEAGUE_ENTRY_KEY.to_string(),
            comp::league_standing_key(21)
        ]
    );

    let mut mode = request("CMD_JOIN_PESLEAGUE_COMPE_MODE");
    mode.set_text("compe_mode", "PESLEAGUE");
    send(&service, &mut world, conn, &mode);
    // The World link keeps the same report as its match record; both reach
    // the World in one command.
    let report = result_of("HOME", 3, 0);
    let command = service
        .handler()
        .world_side_effect(conn, &report)
        .expect("a side effect");
    assert!(matches!(command, Command::Both(..)), "{command:?}");
    assert!(saved_keys(&world.apply(command).events).contains(&comp::league_standing_key(21)));
    send(&service, &mut world, conn, &result_of("AWAY", 0, 0));

    let mut ranking = request("CMD_GET_PESLEAGUE_COMPE_RANKING");
    ranking
        .set_num("compe_id", 21)
        .set_num("start_index", 0)
        .set_num("view_num", 10);
    let (reply, _) = send(&service, &mut world, conn, &ranking);
    ok(&reply);
    let rows = reply.list("rank_list").expect("rank_list");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].num("pid"), Some(PID));
    assert_eq!(rows[0].text("entry_name"), Some("Striker"));
    assert_eq!(rows[0].num("point"), Some(4));
    assert_eq!(rows[0].num("win_count"), Some(1));
    assert_eq!(rows[0].num("draw_count"), Some(1));
    assert_eq!(rows[0].num("diff_score"), Some(3));
    assert_eq!(rows[0].num("rank"), Some(1));
    assert_eq!(rows[0].text("is_mydata"), Some("YES"));
    assert_eq!(rows[1].num("pid"), Some(OTHER));
    assert_eq!(reply.num("list_max"), Some(2));

    let mut list = request("CMD_GET_PESLEAGUE_COMPE_LIST");
    list.set_text("mode", "PESLEAGUE")
        .set_num("start_index", 0)
        .set_text("is_end", "NO")
        .set_text("is_join_only", "NO");
    let (reply, _) = send(&service, &mut world, conn, &list);
    let entry = &reply.list("compe_list").expect("compe_list")[0];
    assert_eq!(entry.text("match_type"), Some("PES_LEAGUE_MATCH_1VS1"));
    assert_eq!(entry.text("is_entry"), Some("YES"));
    assert_eq!(entry.num("entry_user_num"), Some(2));

    let mut one = request("CMD_GET_PESLEAGUE_1VS1_MAINMENU_INFO");
    one.set_num("compe_id", 21);
    let (reply, _) = send(&service, &mut world, conn, &one);
    assert_eq!(reply.num("point"), Some(4));
    assert_eq!(reply.num("match_num"), Some(2));
    assert_eq!(reply.text("rank_type"), Some("POINT"));

    let mut teams = request("CMD_GET_PESLEAGUE_COMPE_TEAM_LIST");
    teams.set_num("compe_id", 21);
    let (reply, _) = send(&service, &mut world, conn, &teams);
    assert_eq!(reply.num("team_list_num"), Some(2));

    let mut overview = request("CMD_GET_PESLEAGUE_COMPE_OVERVIEW_INFO");
    overview.set_num("compe_id", 21);
    assert_eq!(
        send(&service, &mut world, conn, &overview)
            .0
            .text("overview_info"),
        Some("Play five matches.")
    );

    let mut missing = request("CMD_GET_PESLEAGUE_COMPE_INFO");
    missing.set_num("compe_id", 999);
    assert_eq!(
        send(&service, &mut world, conn, &missing)
            .0
            .text(envelope::RESULT),
        Some("ERR_COMPE_NOTFOUND")
    );
}

#[test]
fn the_special_game_plan_a_matchday_join_carries_is_read_back() {
    let conn = ConnId(0x2021_0c00_0005);
    let cfg = config(PlayerSettings::default());
    let (mut world, service) = login(Title::Pes2021, &cfg, conn);

    let mut join = request("CMD_JOIN_MATCHDAY");
    join.set_num("compe_id", 31)
        .set_text("entry_matchday_group", "MATCHDAY_GROUP_A")
        .set_num("team_id", 101)
        .set_num("sp_gameplan_data_size", 4)
        .set_text("sp_gameplan_data", "AAEBAQ==")
        .set_num_array("sp_member_list", &[7, 8]);
    let (reply, events) = send(&service, &mut world, conn, &join);
    ok(&reply);
    assert_eq!(
        saved_keys(&events),
        [
            comp::matchday_entry_key(31),
            "pes2021.sp_gameplan.31".to_string()
        ]
    );

    let mut get = request("CMD_GET_MATCHDAY_SP_GAMEPLAN");
    get.set_num("compe_id", 31);
    let (reply, _) = send(&service, &mut world, conn, &get);
    ok(&reply);
    assert_eq!(reply.num("gameplan_data_size"), Some(4));
    assert_eq!(reply.text("gameplan_data"), Some("AAEBAQ=="));
}

#[test]
fn a_matchday_side_collects_points_into_its_total() {
    let conn = ConnId(0x2021_0c00_0004);
    let cfg = config(PlayerSettings::default());
    let (mut world, service) = login(Title::Pes2021, &cfg, conn);

    let mut join = request("CMD_JOIN_MATCHDAY");
    join.set_num("compe_id", 31)
        .set_text("entry_matchday_group", "MATCHDAY_GROUP_A")
        .set_num("team_id", 101);
    let (reply, events) = send(&service, &mut world, conn, &join);
    ok(&reply);
    assert_eq!(saved_keys(&events), [comp::matchday_entry_key(31)]);

    send(
        &service,
        &mut world,
        conn,
        &request("CMD_JOIN_MATCHDAY_MODE"),
    );
    send(&service, &mut world, conn, &result_of("HOME", 1, 0));

    let mut menu = request("CMD_GET_MATCHDAY_MAINMENU_INFO");
    menu.set_num("compe_id", 31);
    let (reply, _) = send(&service, &mut world, conn, &menu);
    let info = reply.record("mainmenu_info").expect("mainmenu_info");
    assert_eq!(
        info.text("matchday_progress"),
        Some("MATCHDAY_PROGRESS_GROUP_MATCH")
    );
    let group = info.record("group_match_info").expect("group_match_info");
    assert_eq!(group.num("matchday_point"), Some(3));
    assert_eq!(group.num("total_matchday_point_group_a"), Some(3));
    assert_eq!(group.num("total_matchday_point_group_b"), Some(0));

    let mut info = request("CMD_GET_MATCHDAY_INFO");
    info.set_num("compe_id", 31);
    let (reply, _) = send(&service, &mut world, conn, &info);
    let compe = reply.record("compe_info").expect("compe_info");
    assert_eq!(
        compe.text("joined_matchday_group"),
        Some("MATCHDAY_GROUP_A")
    );
    let overview = compe.record("info_overview").expect("info_overview");
    assert_eq!(
        overview
            .record("group_info_a")
            .and_then(|g| g.text("group_name")),
        Some("Reds")
    );
    assert_eq!(overview.text("is_entry"), Some("YES"));

    let mut ranking = request("CMD_GET_MATCHDAY_RANKING");
    ranking
        .set_num("compe_id", 31)
        .set_num("start_index", 0)
        .set_num("view_num", 10);
    let (reply, _) = send(&service, &mut world, conn, &ranking);
    let row = &reply.list("rank_list").expect("rank_list")[0];
    // `pname` is a user record holding the player's own `pname`.
    let user = row.record("pname").expect("user record");
    assert_eq!(user.num("pid"), Some(PID));
    assert_eq!(
        user.record("pname").and_then(|p| p.text("name")),
        Some("Striker")
    );
    assert_eq!(row.num("matchday_point"), Some(3));

    let mut wrong = request("CMD_JOIN_MATCHDAY");
    wrong
        .set_num("compe_id", 31)
        .set_text("entry_matchday_group", "MATCHDAY_GROUP_NONE");
    assert_eq!(
        send(&service, &mut world, conn, &wrong)
            .0
            .text(envelope::RESULT),
        Some("ERR_REFUSED")
    );
}

#[test]
fn the_category_list_counts_what_is_open() {
    let conn = ConnId(0x2021_0c00_0005);
    let cfg = config(PlayerSettings::default());
    let (mut world, service) = login(Title::Pes2021, &cfg, conn);
    let (reply, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_EVENT_CATEGORY_LIST"),
    );
    let rows = reply
        .list("event_category_list")
        .expect("event_category_list");
    let names: Vec<&str> = rows
        .iter()
        .filter_map(|r| r.text("event_category"))
        .collect();
    assert_eq!(
        names,
        ["MYCLUB_EVENT_COMPE", "MYCLUB_PESLEAGUE", "MYCLUB_MATCHDAY"]
    );
    assert_eq!(rows[0].num("open_event_num"), Some(1));
}

#[test]
fn a_myclub_team_and_its_squads_are_kept_and_survive_a_restart() {
    let conn = ConnId(0x2021_0c00_0006);
    let cfg = config(PlayerSettings::default());
    let (mut world, service) = login(Title::Pes2021, &cfg, conn);
    let mut kept = Vec::new();

    let mut create = request("CMD_CREATE_MYCLUB_TEAM");
    create
        .set_text("team_name", "Harbour FC")
        .set_text("team_name_short", "HFC")
        .set_num("base_team_id", 101)
        .set_num("nation_id", 5)
        .set_text("label", "Port")
        .set_text("name", "Harbourtown");
    let (reply, events) = send(&service, &mut world, conn, &create);
    ok(&reply);
    kept.extend(events);

    let mut squad = request("CMD_CREATE_MYCLUB_SQUAD");
    squad
        .set_text("name", "First XI")
        .set_num("coach_unique_id", 900);
    let (reply, events) = send(&service, &mut world, conn, &squad);
    assert_eq!(reply.num("squad_id"), Some(1));
    kept.extend(events);

    let member = |uid: i64, id: i64, number: i64| {
        let mut m = KvMessage::new();
        m.set_num("gameplayer_unique_id", uid)
            .set_num("gameplayer_id", id)
            .set_num("uniform_number", number);
        m.set_num("player_level", 30)
            .set_text("default_rarity", "GOLD");
        m
    };
    let mut members = request("CMD_SET_MYCLUB_SQUAD_GAMEPLAYER");
    members
        .set_num("squad_id", 1)
        .set_list("member_list", vec![member(1, 4001, 9), member(2, 4002, 1)]);
    let (reply, events) = send(&service, &mut world, conn, &members);
    ok(&reply);
    kept.extend(events);

    let mut unknown = request("CMD_SET_MYCLUB_SQUAD_NAME");
    unknown.set_num("squad_id", 5).set_text("name", "x");
    assert_eq!(
        send(&service, &mut world, conn, &unknown)
            .0
            .text(envelope::RESULT),
        Some("ERR_SQUAD_NOTFOUND")
    );

    let read = |service: &Pes2021Profile| {
        let info = service
            .handler()
            .answer(&request("CMD_GET_MYCLUB_USER_INFO"))
            .expect("answered");
        let list = service
            .handler()
            .answer(&request("CMD_GET_MYCLUB_SQUADLIST"))
            .expect("answered");
        (info, list)
    };
    let (info, list) = read(&service);
    assert_eq!(info.text("team_name"), Some("Harbour FC"));
    assert_eq!(info.num("base_team_id"), Some(101));
    assert_eq!(
        info.record("home_town").and_then(|t| t.text("name")),
        Some("Harbourtown")
    );
    assert_eq!(list.num("main_squad_id"), Some(1));
    let squad = &list.list("squad_list").expect("squad_list")[0];
    assert_eq!(squad.text("name"), Some("First XI"));
    assert_eq!(squad.num("member_num"), Some(2));
    let first = &squad.list("member_list").expect("member_list")[0];
    assert_eq!(first.num("gameplayer_id"), Some(4001));
    assert_eq!(first.text("default_rarity"), Some("GOLD"));

    let restarted = logged_in(Title::Pes2021, &config(through_sqlite("myclub", &kept)));
    let (info_after, list_after) = read(&restarted);
    assert_eq!(
        (info_after, list_after),
        read(&service),
        "the same after a restart"
    );
}

#[test]
fn spending_is_refused_with_the_clients_own_result_and_the_store_is_closed() {
    let conn = ConnId(0x2021_0c00_0007);
    let cfg = config(PlayerSettings::default());
    let (mut world, service) = login(Title::Pes2021, &cfg, conn);
    let mut agent = request("CMD_USE_MYCLUB_AGENT");
    agent
        .set_num("agent_id", 1)
        .set_text("use_pes_point", "YES");
    let (reply, events) = send(&service, &mut world, conn, &agent);
    assert_eq!(
        reply.text(envelope::RESULT),
        Some("ERR_INSUFFICIENT_PES_POINT")
    );
    assert!(events.is_empty());
    agent.set_text("use_pes_point", "NO");
    assert_eq!(
        send(&service, &mut world, conn, &agent)
            .0
            .text(envelope::RESULT),
        Some("ERR_INSUFFICIENT_GP")
    );
    let mut bid = request("CMD_TENDER_MYCLUB_AUCTION_SCOUT");
    bid.set_num("product_id", 1).set_num("tender_gp", 100);
    assert_eq!(
        send(&service, &mut world, conn, &bid)
            .0
            .text(envelope::RESULT),
        Some("ERR_INSUFFICIENT_TENDER_GP")
    );
    let (store, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_CHECK_MYCLUB_STORE"),
    );
    assert_eq!(store.text("is_enable_myclub_coin"), Some("NO"));
    assert!(
        store.get("is_enable").is_none(),
        "a PES 2017 field is not sent to PES 2021"
    );
}

#[test]
fn a_seam_is_acknowledged() {
    let conn = ConnId(0x2021_0c00_0008);
    let cfg = config(PlayerSettings::default());
    let (mut world, service) = login(Title::Pes2021, &cfg, conn);
    let mut pickup = request("CMD_START_MATCHDAY_PICKUP_MATCHING");
    pickup.set_num("compe_id", 31);
    let (reply, events) = send(&service, &mut world, conn, &pickup);
    ok(&reply);
    assert!(events.is_empty());
}

#[test]
fn pes2017_is_sent_only_the_fields_its_own_schema_reads() {
    let conn = ConnId(0x2017_0c00_0001);
    let cfg = config(PlayerSettings::default());
    let (mut world, service) = login(Title::Pes2017, &cfg, conn);
    let mut list = request("CMD_GET_COMPEV_LIST");
    list.set_text("compe_list_kind", "NOW_PLAY")
        .set_text("compe_mode", "EVENT");
    let (reply, _) = send(&service, &mut world, conn, &list);
    ok(&reply);
    let event = &reply.list("compe_list").expect("compe_list")[0];
    assert_eq!(event.text("compe_name"), Some("Weekend Cup"));
    assert!(
        event.get("difficulty").is_none(),
        "PES 2017 has no difficulty"
    );
    assert!(
        event.get("is_coop_match").is_none(),
        "PES 2017 has no co-op events"
    );
    let (reply, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_PESLEAGUE_MAINMENU_INFO"),
    );
    ok(&reply);
    // PES 2017 has no Matchday: nothing here claims one.
    let matchday = service.handler().answer(&request("CMD_GET_MATCHDAY_LIST"));
    assert!(
        matchday
            .as_ref()
            .is_none_or(|r| r.get("compe_list").is_none()),
        "{matchday:?}"
    );
}

/// Every command `docs/pes-online-events-and-myclub.md` classifies (a) is
/// answered by a handler that means it, and none is left to the schema's
/// acknowledgement, which would make the document's claim false silently.
#[test]
fn every_command_classified_hostable_is_claimed() {
    const DOC: &str = include_str!("../../../docs/pes-online-events-and-myclub.md");
    let mut title = None;
    let mut checked = 0;
    for line in DOC.lines() {
        if let Some(rest) = line.strip_prefix("### ") {
            title = if rest.starts_with("PES 2017") {
                Some(Title::Pes2017)
            } else if rest.starts_with("PES 2021") {
                Some(Title::Pes2021)
            } else {
                None
            };
            continue;
        }
        let (Some(title), Some(row)) = (title, line.strip_prefix("| `")) else {
            continue;
        };
        let Some((command, rest)) = row.split_once('`') else {
            continue;
        };
        if !rest.contains("| (a) |") {
            continue;
        }
        let service = profile(title, &Pes2021Config::default());
        let own = service.handler().first.fidelity(command).is_some();
        let settings = match title {
            Title::Pes2017 => pes_era_keyvalue::pes2021_settings::PES2017_SETTINGS_COMMANDS,
            _ => pes_era_keyvalue::pes2021_settings::PES2021_SETTINGS_COMMANDS,
        }
        .contains(&command);
        assert!(
            own || settings,
            "{title:?} {command} is classified (a) and nothing claims it"
        );
        checked += 1;
    }
    assert_eq!(checked, 94, "the document's (a) count");
}

#[test]
fn a_match_that_ended_abnormally_is_not_credited() {
    let mut called_off = request("CMD_SEND_GAME_RESULT");
    called_off
        .set_num("home_score", 0)
        .set_num("away_score", 0)
        .set_text("side", "HOME")
        .set_text("abnormalend_reason", "NO_OPERATION");
    assert!(pes_era_keyvalue::pes2021_events::reported_outcome(&called_off).is_none());
    called_off.set_text("abnormalend_reason", "NOERR");
    assert!(pes_era_keyvalue::pes2021_events::reported_outcome(&called_off).is_some());
}

/// The eFootball League main menu's `division` is one of the client's own
/// spellings (`NONE D12 ... D1`, READ), the player's weekly myClub division
/// in a myClub mode and `NONE` otherwise.
#[test]
fn the_league_main_menu_names_a_division_the_client_reads() {
    let conn = ConnId(0x2021_0c00_0101);
    let settings = PlayerSettings::default();
    settings.save(
        PID,
        "pes2021.myclub.wallet",
        vec![("weekly_division".into(), "7".into())],
    );
    let cfg = config(settings);
    let (mut world, service) = login(Title::Pes2021, &cfg, conn);
    let mut menu = request("CMD_GET_PESLEAGUE_MAINMENU_INFO");
    menu.set_text("mode", "MYCLUB_PESLEAGUE");
    let (reply, _) = send(&service, &mut world, conn, &menu);
    assert_eq!(
        (reply.text("division"), reply.text("new_result")),
        (Some("D7"), Some("NO"))
    );
    menu.set_text("mode", "PESLEAGUE");
    let (reply, _) = send(&service, &mut world, conn, &menu);
    assert_eq!(reply.text("division"), Some("NONE"));
}

/// Two `EVENT`s with matchmaking windows: one open round the clock, one whose
/// only window opens tomorrow, and an invite-only one.
fn windowed_schedule() -> SharedSchedule {
    let now = comp::now();
    let tomorrow = (now.div_euclid(86_400) + 4).rem_euclid(7);
    let event = |id: i64, name: &str, windows: Vec<comp::Window>, invite: Vec<i64>| comp::Event {
        id,
        mode: "EVENT".into(),
        kind: "LEAGUE".into(),
        name: name.into(),
        start: now - 3_600,
        end: now + 86_400 * 14,
        entry_type: "NOTYPE".into(),
        clear_match_num: 5,
        clear_win_point: 9,
        windows,
        invite,
        ..Default::default()
    };
    SharedSchedule::new(Schedule {
        events: vec![
            event(
                41,
                "Always",
                vec![comp::Window {
                    days: comp::DAYS_ALL,
                    start_minute: 0,
                    minutes: 1_440,
                }],
                vec![],
            ),
            event(
                42,
                "Tomorrow",
                vec![comp::Window {
                    days: 1 << tomorrow,
                    start_minute: 0,
                    minutes: 60,
                }],
                vec![],
            ),
            event(43, "Invited", vec![], vec![OTHER]),
        ],
        ..Default::default()
    })
}

fn join_and_play(service: &Pes2021Profile, world: &mut World, conn: ConnId, id: i64) -> KvMessage {
    let mut join = request("CMD_JOIN_COMPEV");
    join.set_text("compe_mode", "EVENT").set_num("compe_id", id);
    let (reply, _) = send(service, world, conn, &join);
    let mut mode = request("CMD_JOIN_COMPEV_MODE");
    mode.set_text("compe_mode", "EVENT");
    send(service, world, conn, &mode);
    reply
}

#[test]
fn a_search_is_refused_outside_the_events_window_and_never_reaches_the_queue() {
    let conn = ConnId(0x2021_0c00_0010);
    let cfg = Pes2021Config {
        schedule: windowed_schedule(),
        ..config(PlayerSettings::default())
    };
    let (mut world, service) = login(Title::Pes2021, &cfg, conn);
    ok(&join_and_play(&service, &mut world, conn, 42));
    let mut search = request("CMD_START_MATCHING");
    search.set_text("matching_type", "OC_RANK");
    let reply = service.handler().answer(&search).expect("answered");
    assert_eq!(reply.text(envelope::RESULT), Some("ERR_COMMAND_BLOCKED"));
    assert!(
        service.handler().world_side_effect(conn, &search).is_none(),
        "the World is not asked to seat a refused search"
    );
}

#[test]
fn a_search_inside_the_window_goes_on_to_the_queue() {
    let conn = ConnId(0x2021_0c00_0011);
    let cfg = Pes2021Config {
        schedule: windowed_schedule(),
        ..config(PlayerSettings::default())
    };
    let (mut world, service) = login(Title::Pes2021, &cfg, conn);
    ok(&join_and_play(&service, &mut world, conn, 41));
    let mut search = request("CMD_START_MATCHING");
    search.set_text("matching_type", "OC_RANK");
    let reply = service.handler().answer(&search).expect("answered");
    ok(&reply);
    assert!(matches!(
        service.handler().world_side_effect(conn, &search),
        Some(Command::QuickMatch { .. })
    ));
}

#[test]
fn a_search_outside_an_event_is_not_gated() {
    let conn = ConnId(0x2021_0c00_0012);
    let cfg = Pes2021Config {
        schedule: windowed_schedule(),
        ..config(PlayerSettings::default())
    };
    let (_world, service) = login(Title::Pes2021, &cfg, conn);
    let mut search = request("CMD_START_MATCHING");
    search.set_text("matching_type", "OC_QUICK");
    ok(&service.handler().answer(&search).expect("answered"));
    assert!(service.handler().world_side_effect(conn, &search).is_some());
}

#[test]
fn an_invite_only_event_refuses_a_player_not_on_the_list() {
    let conn = ConnId(0x2021_0c00_0013);
    let cfg = Pes2021Config {
        schedule: windowed_schedule(),
        ..config(PlayerSettings::default())
    };
    let (mut world, service) = login(Title::Pes2021, &cfg, conn);
    let reply = join_and_play(&service, &mut world, conn, 43);
    assert_eq!(reply.text(envelope::RESULT), Some("ERR_COMPE_NOTFOUND"));
}

#[test]
fn an_event_result_rates_the_player_and_lands_on_the_board() {
    let conn = ConnId(0x2021_0c00_0014);
    let cfg = Pes2021Config {
        schedule: windowed_schedule(),
        ..config(PlayerSettings::default())
    };
    let (mut world, service) = login(Title::Pes2021, &cfg, conn);
    ok(&join_and_play(&service, &mut world, conn, 41));
    let (_, events) = send(&service, &mut world, conn, &result_of("HOME", 3, 1));
    let restored = through_sqlite("rating", &events);
    let board = comp::event_board_all(&restored, 41);
    assert_eq!(board.len(), 1);
    assert_eq!(board[0].0, PID);
    assert_eq!(board[0].1.rating, 516, "a win against a fresh 500");
    assert_eq!(board[0].1.name, "Striker");
}

/// A rival that plays another title is not on this title's league table.
#[test]
fn a_league_table_leaves_out_another_titles_players() {
    let conn = ConnId(0x2021_0c00_0090);
    let settings = PlayerSettings::default();
    let rival = comp::Standing::default();
    settings.save(OTHER, &comp::league_standing_key(21), rival.to_fields());
    settings.tag_title(OTHER, "pes2019");
    let cfg = config(settings);
    let (mut world, service) = login(Title::Pes2021, &cfg, conn);
    let mut join = request("CMD_JOIN_PESLEAGUE_COMPE");
    join.set_num("compe_id", 21).set_num("team_id", 101);
    ok(&send(&service, &mut world, conn, &join).0);
    let mut ranking = request("CMD_GET_PESLEAGUE_COMPE_RANKING");
    ranking
        .set_num("compe_id", 21)
        .set_num("start_index", 0)
        .set_num("view_num", 10);
    let (reply, _) = send(&service, &mut world, conn, &ranking);
    let rows = reply.list("rank_list").expect("rank_list");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].num("pid"), Some(PID));
}

/// A Matchday whose group stage has ended reads its result: the player's
/// group against the other on the group totals (CHOSEN, no pick-up match is
/// hosted), no final reward, and the final's own result says there was no
/// match.
#[test]
fn an_ended_matchday_reports_a_group_result_and_no_final() {
    let conn = ConnId(0x2021_0c00_0007);
    let now = comp::now();
    let mut cfg = config(PlayerSettings::default());
    cfg.schedule = SharedSchedule::new(Schedule {
        matchdays: vec![comp::Matchday {
            id: 32,
            name: "Ended".into(),
            match_type: "SINGLE_MATCH".into(),
            squad_type: "MATCHDAY_SQUAD_MYCLUB".into(),
            group_type: "MATCHDAY_GROUP_TYPE_TEAM".into(),
            rating_rank: "MATCHDAY_RATING_RANK_NONE".into(),
            start_date: now - 7_200,
            entry_limit_date: now - 5_400,
            end_group_match_date: now - 3_600,
            pickup_member_date: now - 3_600,
            end_date: now + 7_200,
            ..Default::default()
        }],
        ..Default::default()
    });
    let (mut world, service) = login(Title::Pes2021, &cfg, conn);
    // Entries close in the past, so the side is written as a stored record.
    let mut menu = request("CMD_GET_MATCHDAY_MAINMENU_INFO");
    menu.set_num("compe_id", 32);
    let (reply, _) = send(&service, &mut world, conn, &menu);
    let info = reply.record("mainmenu_info").expect("mainmenu_info");
    assert_eq!(
        info.text("matchday_progress"),
        Some("MATCHDAY_PROGRESS_RESULT")
    );
    assert_eq!(info.text("group_result"), Some("DRAW"));
    assert_eq!(info.text("is_final_reward"), Some("NO"));
    assert_eq!(
        info.text("pickup_reward_type"),
        Some("MATCHDAY_PICKUP_REWARD_NONE")
    );

    let mut fin = request("CMD_GET_MATCHDAY_FINAL_RESULT_INFO");
    fin.set_num("compe_id", 32);
    let (reply, _) = send(&service, &mut world, conn, &fin);
    let record = reply
        .record("final_result_info")
        .expect("final_result_info");
    assert_eq!(record.text("gameend_reason"), Some("NOMATCH"));
    assert_eq!(record.text("is_exist_watch_match_data"), Some("NO"));

    let (reply, _) = send(
        &service,
        &mut world,
        conn,
        &request("CMD_GET_PESLEAGUE_COMPE_PARTICIPATION_RIGHT"),
    );
    assert_eq!(reply.list("participation_right").map(<[_]>::len), Some(0));
}
