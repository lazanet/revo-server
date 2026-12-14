//! Settings a player saves and reads back, kept across a restart.
//!
//! Each is held twice: in memory, where the reply is read from, and through
//! the World as `Command::SaveProfileData`, whose event storage keeps. A new
//! process reads storage back into memory. These tests check both halves
//! meet: every save produces the command, and a store seeded the way a new
//! process seeds it answers the read with what was saved.

use pes_era_keyvalue::bridge::WorldBridge;
use pes_era_keyvalue::envelope;
use pes_era_keyvalue::matchmaking::{
    MatchQueue, QuickMatchOption, PES2013_QUICKMATCH_KEY, PES2021_QUICKMATCH_KEY,
};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::pes2021_menu::Pes2021MenuHandler;
use pes_era_keyvalue::pes2021_world::Pes2021World;
use pes_era_keyvalue::player_profile::{PlayerProfiles, PES2013_PLAYER_PROFILE_KEY};
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::{KvMessage, Title};
use pes_world::command::Message;
use pes_world::ids::ProfileId;
use pes_world::model::Name;
use pes_world::{Command, ConnId};

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command)
        .set_num(envelope::RQID, 1);
    m
}

fn pairs(p: &[(&str, &str)]) -> Vec<(String, String)> {
    p.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

// --- PES 2021 ---------------------------------------------------------------

fn pes2021_save() -> KvMessage {
    let mut save = request("CMD_SET_QUICKMATCHOPTION");
    save.set_num("pid", 141458799)
        .set_text("is_pass_level", "1")
        .set_num("rating_level", 2)
        .set_text("ping_level", "3")
        .set_text("team_class", "4")
        .set_text("is_league", "5")
        .set_text("is_team_power_lv", "6");
    save
}

#[test]
fn a_pes2021_quickmatch_save_reaches_the_world_with_all_six_fields() {
    let link = Pes2021World::default();
    assert_eq!(
        link.world_side_effect(ConnId(1), &pes2021_save()),
        Some(Command::SaveProfileData {
            conn: ConnId(1),
            key: PES2021_QUICKMATCH_KEY.into(),
            fields: pairs(&[
                ("is_pass_level", "1"),
                ("rating_level", "2"),
                ("ping_level", "3"),
                ("team_class", "4"),
                ("is_league", "5"),
                ("is_team_power_lv", "6"),
            ]),
        }),
    );
}

/// What was saved, stored and read back into a fresh queue is what the next
/// process's option screen shows.
#[test]
fn a_restored_pes2021_quickmatch_option_is_what_the_reply_carries() {
    let Some(Command::SaveProfileData { fields, .. }) =
        Pes2021World::default().world_side_effect(ConnId(1), &pes2021_save())
    else {
        panic!("no save");
    };

    let queue = MatchQueue::default();
    queue.restore_quickmatch_options([(141458799, QuickMatchOption::new(fields))]);
    let handler = Pes2021MenuHandler {
        queue,
        ..Default::default()
    };
    let mut ask = request("CMD_GET_QUICKMATCHOPTION");
    ask.set_num("pid", 141458799);
    let reply = handler.answer(&ask).expect("answered");
    for (field, value) in [
        ("is_pass_level", "1"),
        ("rating_level", "2"),
        ("ping_level", "3"),
        ("team_class", "4"),
        ("is_league", "5"),
        ("is_team_power_lv", "6"),
    ] {
        assert_eq!(reply.text(field), Some(value), "{field}");
    }
}

// --- PES 2013 ---------------------------------------------------------------

fn pes2013_save(is_rating: &str) -> KvMessage {
    let mut save = request("CMD_SET_QUICKMATCHOPTION");
    save.set_text("is_pass_level", "1")
        .set_text("is_rating", is_rating)
        .set_text("is_team_power", "0");
    save
}

fn pes2013_profile() -> KvMessage {
    let mut profile = KvMessage::new();
    profile
        .set_num("birthmonth", 4)
        .set_num("birthday", 12)
        .set_num("favorite_team", 101)
        .set_text("intro", "hello");
    let mut save = request("CMD_SET_PLAYERPROFILE");
    save.set_record("profile", profile);
    save
}

#[test]
fn both_pes2013_saves_reach_the_world() {
    let bridge = WorldBridge::default().with_list_watches();
    assert_eq!(
        bridge.world_side_effect(ConnId(1), &pes2013_save("1")),
        Some(Command::SaveProfileData {
            conn: ConnId(1),
            key: PES2013_QUICKMATCH_KEY.into(),
            fields: pairs(&[
                ("is_pass_level", "1"),
                ("is_rating", "1"),
                ("is_team_power", "0")
            ]),
        }),
    );
    assert_eq!(
        bridge.world_side_effect(ConnId(1), &pes2013_profile()),
        Some(Command::SaveProfileData {
            conn: ConnId(1),
            key: PES2013_PLAYER_PROFILE_KEY.into(),
            fields: pairs(&[
                ("birthday", "12"),
                ("birthmonth", "4"),
                ("favorite_team", "101"),
                ("intro", "hello"),
            ]),
        }),
    );
}

/// The whole PES 2013 chain, as a connection sees it: the player is whoever the
/// World said this connection selected, the save is kept against them, and the
/// next request reads it back.
#[test]
fn a_pes2013_quickmatch_option_is_kept_for_the_player_the_connection_selected() {
    let queue = MatchQueue::default();
    let service = LobbyProfile::menu_and_rooms_with_profiles(
        Title::Pes2013,
        MenuHandler::default().with_match_queue(queue.clone()),
        None,
    );
    let chain = service.handler();
    let conn = ConnId(0x1234_0000_0001);

    // Nobody selected yet: the defaults, and nothing kept.
    let before = chain
        .answer(&request("CMD_GET_QUICKMATCHOPTION"))
        .expect("answered");
    assert_eq!(before.text("is_rating"), Some("0"));

    // The selection, as the runtime delivers it: the request mapped with the
    // connection's id, the World's reply rendered for that connection.
    let mut select = request("CMD_SET_CURRENTPLAYER");
    select.set_num("pid", 77);
    assert!(chain.world_command(conn, &select).is_some());
    chain.render_world_for(
        conn,
        &Message::ProfileSelected {
            profile: ProfileId(77),
            name: Name::new("p"),
            detail: None,
        },
    );

    chain.answer(&pes2013_save("1")).expect("answered");
    assert!(matches!(
        chain.world_side_effect(conn, &pes2013_save("1")),
        Some(Command::SaveProfileData { .. })
    ));
    let after = chain
        .answer(&request("CMD_GET_QUICKMATCHOPTION"))
        .expect("answered");
    assert_eq!(after.text("is_rating"), Some("1"));
    assert_eq!(after.text("is_pass_level"), Some("1"));
    assert_eq!(after.text("is_team_power"), Some("0"));
    assert_eq!(
        queue
            .quickmatch_option(77)
            .and_then(|o| o.get("is_rating").map(str::to_string)),
        Some("1".into()),
    );

    // A new process: the stored record restored into a fresh queue answers the
    // same, for the same player.
    let fresh = MatchQueue::default();
    fresh.restore_quickmatch_options([(
        77,
        QuickMatchOption::new(pairs(&[
            ("is_pass_level", "1"),
            ("is_rating", "1"),
            ("is_team_power", "0"),
        ])),
    )]);
    let restarted = LobbyProfile::menu_and_rooms_with_profiles(
        Title::Pes2013,
        MenuHandler::default().with_match_queue(fresh),
        None,
    );
    let conn = ConnId(0x1234_0000_0002);
    restarted.handler().world_command(conn, &select);
    restarted.handler().render_world_for(
        conn,
        &Message::ProfileSelected {
            profile: ProfileId(77),
            name: Name::new("p"),
            detail: None,
        },
    );
    let reply = restarted
        .handler()
        .answer(&request("CMD_GET_QUICKMATCHOPTION"))
        .expect("answered");
    assert_eq!(reply.text("is_rating"), Some("1"));
}

/// The saved profile comes back in the player's own record, whether it was
/// saved on this run or restored from storage.
#[test]
fn a_pes2013_player_profile_comes_back_in_player_info() {
    let store = PlayerProfiles::default();
    let service = LobbyProfile::menu_and_rooms_with_profiles(
        Title::Pes2013,
        MenuHandler::default().with_player_profiles(store.clone()),
        None,
    );
    let chain = service.handler();
    let conn = ConnId(0x1234_0000_0003);
    let mut select = request("CMD_SET_CURRENTPLAYER");
    select.set_num("pid", 88);
    chain.world_command(conn, &select);
    chain.render_world_for(
        conn,
        &Message::ProfileSelected {
            profile: ProfileId(88),
            name: Name::new("p"),
            detail: None,
        },
    );
    chain.answer(&pes2013_profile()).expect("answered");

    let profile =
        pes_world::model::Profile::new(ProfileId(88), pes_world::ids::UserId(1), Name::new("p"));
    let rendered = chain.render_world(&Message::ProfileDetail(profile.clone()));
    let info = rendered.first().expect("player info");
    assert_eq!(info.text("intro"), Some("hello"));
    assert_eq!(info.num("birthmonth"), Some(4));
    assert_eq!(info.num("birthday"), Some(12));
    assert_eq!(info.num("favoriteTeam"), Some(101));

    // A new process, seeded from storage.
    let restored = PlayerProfiles::default();
    restored.restore([(88, pairs(&[("intro", "from storage")]))]);
    let bridge = WorldBridge::default()
        .with_list_watches()
        .with_player_profiles(restored);
    let info = bridge.render(&Message::ProfileDetail(profile));
    assert_eq!(info[0].text("intro"), Some("from storage"));
}

/// PES 2011 and 2012 read the player's competition record as `compe_list`
/// after `list_num` (READ, PES 2012 0x602750); the other titles do not.
#[test]
fn player_info_carries_the_competition_counts_for_pes2011_and_2012_only() {
    use pes_world::competition::CompetitionCounts;

    let mut profile =
        pes_world::model::Profile::new(ProfileId(33), pes_world::ids::UserId(1), Name::new("x"));
    profile.competitions = CompetitionCounts {
        entered: 1,
        won: 0,
        knockout: 1,
    };
    let msg = Message::ProfileDetail(profile);

    let info = WorldBridge::default().with_pes2012().render(&msg);
    let info = &info[0];
    assert_eq!(info.num("list_num"), Some(1));
    let list = info.list("compe_list").expect("compe_list");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].num("join_num"), Some(1));
    assert_eq!(list[0].num("prize_num"), Some(0));
    assert_eq!(list[0].num("playoff_num"), Some(1));
    assert_eq!(list[0].text("compe_kind"), Some("KONAMI_CHAMPIONSHIP"));
    assert_eq!(list[0].text("mode"), Some("NORMAL"));

    let info = WorldBridge::default().with_pes2011().render(&msg);
    assert!(info[0].list("compe_list").is_some());

    let info = WorldBridge::default().with_list_watches().render(&msg);
    assert!(info[0].list("compe_list").is_none());
    assert_eq!(info[0].num("list_num"), Some(0));
}
