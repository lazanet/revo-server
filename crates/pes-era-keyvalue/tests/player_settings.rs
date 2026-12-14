//! A player's own records, set and read back through the chain a connection
//! runs, kept by a real World, written to SQLite, and read back by a new
//! process.
//!
//! Each test follows one record the whole way: the save is answered and
//! becomes `Command::SaveProfileData`; the World turns that into
//! `Event::ProfileDataSaved` for the connection's player; the read on the same
//! connection answers what was saved; the event goes into a database file,
//! which is closed and opened again; a fresh store seeded from it, as the
//! server seeds itself at start, answers the same read the same way.

use pes_era_keyvalue::envelope;
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_era_keyvalue::player_settings::PlayerSettings;
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::{KvMessage, Title};
use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::{Event, Message};
use pes_world::ids::{ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, ConnId, World};

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command)
        .set_num(envelope::RQID, 1);
    m
}

/// Write `events` to a new database file, close it, open it again, and seed a
/// fresh store from what it holds, the way `pes-server` does at start.
fn through_sqlite(name: &str, events: &[Event]) -> PlayerSettings {
    let path = std::env::temp_dir().join(format!(
        "pes-player-settings-{name}-{}.db",
        std::process::id()
    ));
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

/// Apply a command and keep what the World recorded.
fn events_of(world: &mut World, command: Command) -> Vec<Event> {
    world.apply(command).events
}

// --- PES 2013 ---------------------------------------------------------------

const PID_2013: i32 = 77;

/// A World with one PES 2013 player selected on `conn`.
fn world_2013(conn: ConnId) -> World {
    let mut world = World::new([]);
    world.apply(Command::Connected {
        conn,
        title: Title::Pes2013,
    });
    world.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(7),
            display_name: Name::new("p"),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(ProfileId(PID_2013), UserId(7), Name::new("p"))],
    });
    world.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(PID_2013),
    });
    world
}

/// A PES 2013 lobby chain whose connection has selected the player, as the
/// runtime tells it: the request mapped with the connection's id, and the
/// World's answer rendered for that connection.
fn chain_2013(settings: PlayerSettings, conn: ConnId) -> LobbyProfile {
    let service = LobbyProfile::menu_and_rooms_with_profiles(
        Title::Pes2013,
        MenuHandler::default().with_player_settings(settings),
        None,
    );
    let mut select = request("CMD_SET_CURRENTPLAYER");
    select.set_num("pid", i64::from(PID_2013));
    service.handler().world_command(conn, &select);
    service.handler().render_world_for(
        conn,
        &Message::ProfileSelected {
            profile: ProfileId(PID_2013),
            name: Name::new("p"),
            detail: None,
        },
    );
    service
}

/// Answer a save the way the runtime does, and give the World its side effect.
fn save_2013(
    service: &LobbyProfile,
    world: &mut World,
    conn: ConnId,
    save: &KvMessage,
) -> Vec<Event> {
    let reply = service.handler().answer(save).expect("answered");
    assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
    let command = service
        .handler()
        .world_side_effect(conn, save)
        .expect("kept through the World");
    assert!(
        matches!(command, Command::SaveProfileData { .. }),
        "{command:?}"
    );
    events_of(world, command)
}

#[test]
fn pes2013_unlocked_nicknames_accumulate_and_survive_a_restart() {
    let conn = ConnId(0x2013_0000_0001);
    let settings = PlayerSettings::default();
    let service = chain_2013(settings, conn);
    let mut world = world_2013(conn);

    // The client's own spelling: built raw, with a trailing comma.
    let first = KvMessage::parse_payload(
        r#"rqid=1,nickname_id_list=[3,7,],client="NETCLIENT",msg="CMD_SET_NICKNAME""#,
    );
    let mut events = save_2013(&service, &mut world, conn, &first);
    let again =
        KvMessage::parse_payload(r#"rqid=2,nickname_id_list=[7,12,],msg="CMD_SET_NICKNAME""#);
    events.extend(save_2013(&service, &mut world, conn, &again));
    assert!(matches!(
        &events[..],
        [
            Event::ProfileDataSaved {
                profile: ProfileId(PID_2013),
                ..
            },
            ..
        ]
    ));

    let ask = request("CMD_GET_UNLOCKEDNICKNAMELIST");
    let reply = service.handler().answer(&ask).expect("answered");
    assert_eq!(reply.num("nickname_id_list_num"), Some(3));
    let ids: Vec<i64> = match reply.get("nickname_id_list") {
        Some(pes_proto::KvValue::Array(v)) => v.iter().filter_map(|n| n.as_i64()).collect(),
        other => panic!("{other:?}"),
    };
    assert_eq!(ids, vec![3, 7, 12]);

    let restarted = chain_2013(through_sqlite("nick", &events), ConnId(0x2013_0000_0002));
    assert_eq!(restarted.handler().answer(&ask).expect("answered"), reply);
}

#[test]
fn pes2013_game_plans_are_kept_per_mode_and_survive_a_restart() {
    let conn = ConnId(0x2013_0000_0003);
    let service = chain_2013(PlayerSettings::default(), conn);
    let mut world = world_2013(conn);
    let ask = |mode: &str| {
        let mut m = request("CMD_GET_GAMEPLAN");
        m.set_text("mode", mode).set_num("pid", i64::from(PID_2013));
        m
    };
    assert_eq!(
        service
            .handler()
            .answer(&ask("ML"))
            .unwrap()
            .text(envelope::RESULT),
        Some("ERR_DATANOTFOUND"),
        "the client's own answer for a plan never saved",
    );

    let plan = "ab".repeat(1256);
    let mut save = request("CMD_SET_GAMEPLAN");
    save.set_num("pid", i64::from(PID_2013))
        .set_num("gameplan_data_size", 1256)
        .set_text("gameplan_data", &plan)
        .set_text("mode", "ML");
    let events = save_2013(&service, &mut world, conn, &save);

    let reply = service.handler().answer(&ask("ML")).expect("answered");
    assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
    assert_eq!(reply.num("gameplan_data_size"), Some(1256));
    assert_eq!(reply.text("gameplan_data"), Some(plan.as_str()));
    assert_eq!(
        service
            .handler()
            .answer(&ask("COMPE"))
            .unwrap()
            .text(envelope::RESULT),
        Some("ERR_DATANOTFOUND")
    );

    let restarted = chain_2013(through_sqlite("plan", &events), ConnId(0x2013_0000_0004));
    assert_eq!(
        restarted.handler().answer(&ask("ML")).expect("answered"),
        reply
    );
}

#[test]
fn pes2013_an_uploaded_avatar_is_handed_back_whole_and_survives_a_restart() {
    let conn = ConnId(0x2013_0000_0005);
    let service = chain_2013(PlayerSettings::default(), conn);
    let mut world = world_2013(conn);
    let data = "00".repeat(12288);
    let mut save = request("CMD_SET_AVATAR");
    save.set_num("pid", i64::from(PID_2013))
        .set_num("avatar_data_size", 12288)
        .set_text("avatar_data", &data)
        .set_text("avatar_md5", "45b5690ef07c5a1adcc382dbc59ee0b0");
    let events = save_2013(&service, &mut world, conn, &save);

    let mut ask = request("CMD_GET_AVATAR_HTTP");
    ask.set_num("pid", i64::from(PID_2013));
    let reply = service.handler().answer(&ask).expect("answered");
    assert_eq!(reply.num("avatar_data_size"), Some(12288));
    assert_eq!(reply.text("avatar_data").map(str::len), Some(24576));
    assert_eq!(
        reply.text("avatar_md5"),
        Some("45b5690ef07c5a1adcc382dbc59ee0b0")
    );

    let mut nobody = request("CMD_GET_AVATAR_HTTP");
    nobody.set_num("pid", 5);
    assert_eq!(
        service
            .handler()
            .answer(&nobody)
            .unwrap()
            .num("avatar_data_size"),
        Some(0)
    );

    let restarted = chain_2013(through_sqlite("avatar", &events), ConnId(0x2013_0000_0006));
    assert_eq!(restarted.handler().answer(&ask).expect("answered"), reply);
}

/// Nothing is kept for a connection that has not selected a player: there is
/// nobody to keep it for, and the World would refuse it for the same reason.
#[test]
fn pes2013_a_save_before_a_selection_is_not_kept() {
    let service =
        LobbyProfile::menu_and_rooms_with_profiles(Title::Pes2013, MenuHandler::default(), None);
    let save = KvMessage::parse_payload(r#"rqid=1,nickname_id_list=[3,],msg="CMD_SET_NICKNAME""#);
    assert_eq!(
        service
            .handler()
            .answer(&save)
            .unwrap()
            .text(envelope::RESULT),
        Some("NOERR")
    );
    assert_eq!(
        service
            .handler()
            .world_side_effect(ConnId(0x2013_0000_0009), &save),
        None
    );
}

/// Every field these reads send is one their readers take, and every one they
/// take is sent. `CMD_GET_AVATAR_HTTP` is checked against the client's own
/// field table; the other two have no reply block there, so they are checked
/// against the names their decompiled readers compare (`0x64c950`,
/// `0x5d2530`; see `player-settings.c`).
#[test]
fn pes2013_reads_send_what_their_readers_take() {
    let schema = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/pes2013/reference/command-schema.txt"
    ));
    let mut avatar_table: Vec<String> = Vec::new();
    let mut in_avatar_reply = false;
    let mut in_avatar = false;
    for line in schema.lines() {
        if !line.starts_with(' ') && !line.is_empty() {
            in_avatar = line.trim() == "CMD_GET_AVATAR_HTTP";
            in_avatar_reply = false;
        } else if in_avatar && line.trim() == "reply:" {
            in_avatar_reply = true;
        } else if in_avatar_reply {
            if let Some(name) = line.split_whitespace().next() {
                avatar_table.push(name.to_string());
            }
        }
    }
    let conn = ConnId(0x2013_0000_0007);
    let service = chain_2013(PlayerSettings::default(), conn);
    let mut world = world_2013(conn);
    let mut plan = request("CMD_SET_GAMEPLAN");
    plan.set_num("gameplan_data_size", 1256)
        .set_text("gameplan_data", &"0".repeat(2512))
        .set_text("mode", "ML");
    save_2013(&service, &mut world, conn, &plan);

    for (command, extra, want) in [
        (
            "CMD_GET_UNLOCKEDNICKNAMELIST",
            None,
            vec![
                "nickname_id_list".to_string(),
                "nickname_id_list_num".to_string(),
            ],
        ),
        (
            "CMD_GET_GAMEPLAN",
            Some(("mode", "ML")),
            vec![
                "gameplan_data".to_string(),
                "gameplan_data_size".to_string(),
            ],
        ),
        ("CMD_GET_AVATAR_HTTP", None, avatar_table.clone()),
    ] {
        let mut ask = request(command);
        ask.set_num("pid", i64::from(PID_2013));
        if let Some((k, v)) = extra {
            ask.set_text(k, v);
        }
        let reply = service.handler().answer(&ask).expect("answered");
        let mut sent: Vec<String> = reply
            .iter()
            .map(|(k, _)| k.to_string())
            .filter(|k| ![envelope::MSG, envelope::RESULT, envelope::RQID].contains(&k.as_str()))
            .collect();
        let mut want = want;
        sent.sort();
        want.sort();
        assert!(!want.is_empty(), "{command}");
        assert_eq!(sent, want, "{command}");
    }
}

// --- PES 2017 and PES 2021 ----------------------------------------------------

const PID_2021: i64 = 141458799;

/// A Steam id whose low 32 bits, the client's `pid`, are `pid`.
fn steam_id(pid: i64) -> u64 {
    0x0110_0001_0000_0000 | pid as u64
}

/// A new connection's chain after its login was answered, which is what
/// makes it this player's: reads answer for the logged-in player only.
fn logged_in_2021(
    title: Title,
    config: &Pes2021Config,
) -> pes_era_keyvalue::pes2021::Pes2021Profile {
    let service = profile(title, config);
    let mut login = request("CMD_LOGIN");
    login.set_text("username", &format!("{:x}", steam_id(PID_2021)));
    service.handler().answer(&login);
    service
}

/// A World with a PES 2021 player logged in and selected on `conn`, through
/// the same side effects a real connection's chain produces.
fn login_2021(
    title: Title,
    config: &Pes2021Config,
    conn: ConnId,
) -> (World, pes_era_keyvalue::pes2021::Pes2021Profile) {
    let mut world = World::new([]);
    world.apply(Command::Connected { conn, title });
    let service = profile(title, config);
    config.accounts.create("p");
    config
        .accounts
        .remember_steam_id(&steam_id(PID_2021).to_string());
    let mut login = request("CMD_LOGIN");
    login.set_text("username", &format!("{:x}", steam_id(PID_2021)));
    let mut select = request("CMD_SET_CURRENTPLAYER");
    select.set_num("player_id", 1);
    for step in [login, select] {
        // Answered first, as the runtime does: the account handler's verdict
        // on the login is what the World link reports.
        service.handler().answer(&step);
        let command = service
            .handler()
            .world_side_effect(conn, &step)
            .expect("reaches the World");
        world.apply(command);
    }
    (world, service)
}

fn save_2021(
    service: &pes_era_keyvalue::pes2021::Pes2021Profile,
    world: &mut World,
    conn: ConnId,
    save: &KvMessage,
) -> (KvMessage, Vec<Event>) {
    let reply = service.handler().answer(save).expect("answered");
    assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
    let command = service
        .handler()
        .world_side_effect(conn, save)
        .expect("kept through the World");
    let events = events_of(world, command);
    assert!(
        matches!(&events[..], [Event::ProfileDataSaved { profile, .. }] if pes_era_keyvalue::account::KEY_VALUE_2017_TITLES.iter().any(|t| pes_era_keyvalue::account::title_pid(*t, &steam_id(PID_2021).to_string()) == Some(i64::from(profile.0 as u32)))),
        "{events:?}",
    );
    (reply, events)
}

/// Save, read on the same connection, restart through SQLite, read again.
fn round_trip(
    title: Title,
    name: &str,
    conn: ConnId,
    save: KvMessage,
    ask: KvMessage,
) -> KvMessage {
    let config = Pes2021Config::default();
    let (mut world, service) = login_2021(title, &config, conn);
    let (_, events) = save_2021(&service, &mut world, conn, &save);
    let reply = service.handler().answer(&ask).expect("answered");
    let restarted = logged_in_2021(
        title,
        &Pes2021Config {
            settings: through_sqlite(name, &events),
            ..Default::default()
        },
    );
    assert_eq!(
        restarted.handler().answer(&ask).expect("answered"),
        reply,
        "{name} after a restart"
    );
    reply
}

fn with_pid(command: &str) -> KvMessage {
    let mut m = request(command);
    m.set_num("pid", PID_2021);
    m
}

#[test]
fn pes2021_achievement_bits_are_ored_answered_and_survive_a_restart() {
    let config = Pes2021Config::default();
    let conn = ConnId(0x2021_0000_0001);
    let (mut world, service) = login_2021(Title::Pes2021, &config, conn);
    let ask = with_pid("CMD_GET_GP_ACHIEVEMENT");
    let bits = |m: &KvMessage| match m.get("all_achievement_bit_array") {
        Some(pes_proto::KvValue::Array(v)) => {
            v.iter().filter_map(|n| n.as_i64()).collect::<Vec<_>>()
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(
        bits(&service.handler().answer(&ask).unwrap()),
        Vec::<i64>::new()
    );

    let mut first = with_pid("CMD_SET_GP_ACHIEVEMENT");
    first.set_num_array("new_achievement_bit_array", &[1, 0, 4]);
    let (reply, mut events) = save_2021(&service, &mut world, conn, &first);
    assert_eq!(
        bits(&reply),
        vec![1, 0, 4],
        "the reply carries every bit, as its decoder reads"
    );
    assert_eq!(reply.num("all_gp"), Some(0));
    let mut second = with_pid("CMD_SET_GP_ACHIEVEMENT");
    second.set_num_array("new_achievement_bit_array", &[2, 0x8000_0000]);
    events.extend(save_2021(&service, &mut world, conn, &second).1);

    let reply = service.handler().answer(&ask).unwrap();
    assert_eq!(bits(&reply), vec![3, 0x8000_0000, 4]);
    assert_eq!(reply.num("pes_point"), Some(0));

    let restarted = logged_in_2021(
        Title::Pes2021,
        &Pes2021Config {
            settings: through_sqlite("gp", &events),
            ..Default::default()
        },
    );
    assert_eq!(restarted.handler().answer(&ask).unwrap(), reply);
}

#[test]
fn pes2021_squad_and_matchday_game_plans_survive_a_restart() {
    let data = "QUJD".repeat(100);
    let mut save = with_pid("CMD_SET_MYCLUB_SQUAD_GAMEPLAN");
    save.set_num("squad_id", 2)
        .set_num("gameplan_data_size", 300)
        .set_text("gameplan_data", &data);
    let mut ask = with_pid("CMD_GET_MYCLUB_SQUAD_GAMEPLAN");
    ask.set_num("squad_id", 2);
    let reply = round_trip(Title::Pes2021, "squad", ConnId(0x2021_0000_0002), save, ask);
    assert_eq!(reply.num("gameplan_data_size"), Some(300));
    assert_eq!(reply.text("gameplan_data"), Some(data.as_str()));

    let mut save = with_pid("CMD_SET_MATCHDAY_SP_GAMEPLAN");
    save.set_num("compe_id", 9)
        .set_num("gameplan_data_size", 3)
        .set_text("gameplan_data", "QUJD")
        .set_num_array("sp_member_list", &[101, 202]);
    let mut ask = with_pid("CMD_GET_MATCHDAY_SP_GAMEPLAN");
    ask.set_num("compe_id", 9);
    let reply = round_trip(Title::Pes2021, "sp", ConnId(0x2021_0000_0003), save, ask);
    assert_eq!(reply.text("gameplan_data"), Some("QUJD"));
    assert!(
        matches!(reply.get("sp_member_list"), Some(pes_proto::KvValue::Array(v)) if v.len() == 2)
    );
}

#[test]
fn pes2021_coop_filters_and_match_data_survive_a_restart() {
    let mut save = with_pid("CMD_SET_COOP_QUICKMATCHOPTION");
    save.set_text("is_vscom", "YES")
        .set_text("cpu_level_min", "2")
        .set_text("cpu_level_max", "5");
    let reply = round_trip(
        Title::Pes2021,
        "coopqm",
        ConnId(0x2021_0000_0004),
        save,
        with_pid("CMD_GET_COOP_QUICKMATCHOPTION"),
    );
    assert_eq!(reply.text("is_vscom"), Some("YES"));
    assert_eq!(reply.text("cpu_level_min"), Some("2"));
    assert_eq!(reply.text("cpu_level_max"), Some("5"));
    assert_eq!(
        reply.get("force_alone"),
        None,
        "nothing sends it, so the client keeps its default"
    );

    let mut stats = KvMessage::new();
    stats.set_num("grade", 3);
    let mut save = with_pid("CMD_SET_COOP_MATCH_DATA");
    save.set_record("match_stats", stats)
        .set_num("match_data_size", 3)
        .set_text("match_data", "QUJD");
    let reply = round_trip(
        Title::Pes2021,
        "coopdata",
        ConnId(0x2021_0000_0005),
        save,
        with_pid("CMD_GET_COOP_MATCH_DATA"),
    );
    assert_eq!(reply.num("match_data_size"), Some(3));
    assert_eq!(reply.text("match_data"), Some("QUJD"));
    assert_eq!(
        reply.get("grade"),
        None,
        "the read takes back the data only"
    );
}

#[test]
fn pes2017_game_plans_are_kept_per_mode() {
    let mut save = with_pid("CMD_SET_GAMEPLAN");
    save.set_text("mode", "CAMPAIGN")
        .set_num("gameplan_data_size", 3)
        .set_text("gameplan_data", "QUJD");
    let mut ask = with_pid("CMD_GET_GAMEPLAN");
    ask.set_text("mode", "CAMPAIGN");
    let reply = round_trip(
        Title::Pes2017,
        "p17plan",
        ConnId(0x2017_0000_0001),
        save,
        ask,
    );
    assert_eq!(reply.text("gameplan_data"), Some("QUJD"));
}

/// An avatar is kept, stored and restored, where it used to be refused.
#[test]
fn pes2021_an_avatar_is_kept_rather_than_refused() {
    let config = Pes2021Config::default();
    let conn = ConnId(0x2021_0000_0006);
    let (mut world, service) = login_2021(Title::Pes2021, &config, conn);
    let mut save = with_pid("CMD_SET_AVATAR");
    save.set_num("avatar_data_size", 3)
        .set_text("avatar_data", "QUJD")
        .set_text("avatar_md5", "902fbdd2b1df0c4f70b4a5d23525e932");
    let (_, events) = save_2021(&service, &mut world, conn, &save);
    let restored = through_sqlite("avatar21", &events);
    assert_eq!(
        restored
            .field(PID_2021, "pes2021.avatar", "avatar_data")
            .as_deref(),
        Some("QUJD")
    );
}
