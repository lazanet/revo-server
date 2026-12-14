//! A request's own `pid` never decides whose state it touches.
//!
//! Every 2017/2021 request carries the player id the client derived for
//! itself, and a PES 2013 quick-match or Master League request carries one
//! too. A client can set it to anyone, so the queue, the filters, the saved
//! records and the Master League club all act for the connection's own
//! player: the one its login was admitted under, or the one it selected.

use pes_era_keyvalue::account::AccountStore;
use pes_era_keyvalue::matchmaking::{MatchQueue, MAX_PAIRED, MAX_PLAYER_RECORDS, MAX_TICKETS};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config, Pes2021Profile};
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::{KvMessage, Title};
use pes_world::command::Message;
use pes_world::ids::{ConnId, ProfileId};
use pes_world::model::Name;

const ALICE: u64 = 76561198101724527;
const BOB: u64 = 76561198000000001;

fn pid(steam_id: u64) -> i64 {
    (steam_id & 0xffff_ffff) as i64
}

fn request(command: &str, pid: i64) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("msg", command)
        .set_num("rqid", 5)
        .set_num("pid", pid);
    m
}

/// A 2021 connection whose login was admitted as `steam_id`.
fn logged_in(config: &Pes2021Config, steam_id: u64) -> Pes2021Profile {
    let p = profile(Title::Pes2021, config);
    let mut login = KvMessage::new();
    login
        .set_text("msg", "CMD_LOGIN")
        .set_num("rqid", 1)
        .set_text("username", &format!("{steam_id:x}"));
    assert_eq!(
        p.handler()
            .answer(&login)
            .and_then(|r| r.text("result").map(str::to_string))
            .as_deref(),
        Some("NOERR")
    );
    p
}

fn config() -> Pes2021Config {
    Pes2021Config {
        accounts: AccountStore::default(),
        queue: MatchQueue::default(),
        ..Default::default()
    }
}

#[test]
fn a_search_is_queued_for_the_searcher_whatever_pid_it_names() {
    let config = config();
    let alice = logged_in(&config, ALICE);
    alice
        .handler()
        .answer(&request("CMD_START_MATCHING", pid(BOB)));
    assert!(
        !config.queue.leave(pid(BOB)),
        "queued under the pid the request named"
    );
    assert!(
        config.queue.leave(pid(ALICE)),
        "not queued under the searcher's own"
    );
}

#[test]
fn one_player_cannot_cancel_another_s_search() {
    let config = config();
    let bob = logged_in(&config, BOB);
    bob.handler()
        .answer(&request("CMD_START_MATCHING", pid(BOB)));
    let alice = logged_in(&config, ALICE);
    alice
        .handler()
        .answer(&request("CMD_CANCEL_MATCHING", pid(BOB)));
    assert_eq!(config.queue.waiting(), 1, "Bob is still searching");
    bob.handler()
        .answer(&request("CMD_CANCEL_MATCHING", pid(BOB)));
    assert!(config.queue.is_empty(), "Bob can cancel his own");
}

#[test]
fn one_player_cannot_collect_another_s_pairing() {
    let config = config();
    let (alice, bob) = (logged_in(&config, ALICE), logged_in(&config, BOB));
    alice
        .handler()
        .answer(&request("CMD_START_MATCHING", pid(ALICE)));
    bob.handler()
        .answer(&request("CMD_START_MATCHING", pid(BOB)));
    let third = logged_in(&config, 76561198000000002);
    let polled = third
        .handler()
        .answer(&request("CMD_WATCH_MATCHING", pid(ALICE)))
        .unwrap();
    assert!(
        polled.get("member_list").is_none() && polled.len() <= 3,
        "{}",
        polled.to_payload()
    );
    let own = alice
        .handler()
        .answer(&request("CMD_WATCH_MATCHING", pid(ALICE)))
        .unwrap();
    assert!(
        own.len() > 3,
        "Alice collects her own pairing: {}",
        own.to_payload()
    );
}

#[test]
fn a_connection_that_has_not_logged_in_is_nobody() {
    let config = config();
    let p = profile(Title::Pes2021, &config);
    p.handler().answer(&request("CMD_START_MATCHING", pid(BOB)));
    assert!(config.queue.is_empty());
}

/// A saved record is kept for the selected player only, and a read answers
/// from the asker's own records whatever `pid` it names.
#[test]
fn saved_records_belong_to_the_connection_s_own_player() {
    let config = config();
    let alice = logged_in(&config, ALICE);
    let mut save = request("CMD_SET_GAMEPLAN", pid(BOB));
    save.set_text("mode", "CAMPAIGN")
        .set_num("gameplan_data_size", 4)
        .set_text("gameplan_data", "AAAA");
    alice.handler().answer(&save);
    // Not selected yet: nothing to keep it for, and certainly not Bob.
    assert!(alice
        .handler()
        .world_side_effect(ConnId(0x2021_0001), &save)
        .is_none());
    assert!(config
        .settings
        .get(
            pid(BOB),
            &pes_era_keyvalue::pes2021_settings::gameplan_key("CAMPAIGN")
        )
        .is_none());

    config.settings.save(
        pid(BOB),
        &pes_era_keyvalue::pes2021_settings::gameplan_key("CAMPAIGN"),
        vec![
            ("gameplan_data".into(), "BOBS".into()),
            ("gameplan_data_size".into(), "4".into()),
        ],
    );
    let mut read = request("CMD_GET_GAMEPLAN", pid(BOB));
    read.set_text("mode", "CAMPAIGN");
    let reply = alice.handler().answer(&read).unwrap();
    assert_ne!(
        reply.text("gameplan_data"),
        Some("BOBS"),
        "{}",
        reply.to_payload()
    );
}

/// PES 2013's own quick-match door acts for the selected profile too.
#[test]
fn a_pes2013_search_is_queued_for_the_selected_player() {
    let queue = MatchQueue::default();
    let service = LobbyProfile::menu_and_rooms_with_profiles(
        Title::Pes2013,
        MenuHandler::default().with_match_queue(queue.clone()),
        None,
    );
    let conn = ConnId(0x2013_0000_0101);
    service
        .handler()
        .world_command(conn, &request("CMD_SET_CURRENTPLAYER", 41));
    service.handler().render_world_for(
        conn,
        &Message::ProfileSelected {
            profile: ProfileId(41),
            name: Name::new("p"),
            detail: None,
        },
    );
    service
        .handler()
        .answer(&request("CMD_START_QUICKMATCH_NTL", 99));
    assert!(!queue.leave(99));
    assert!(queue.leave(41));
}

#[test]
fn the_queue_stays_bounded() {
    let queue = MatchQueue::default();
    for p in 0..(MAX_TICKETS as i64 + 5) {
        // Constraints no two searches share, so nobody is paired.
        let constraints = pes_era_keyvalue::matchmaking::Constraints {
            build: p.to_string(),
            ..Default::default()
        };
        queue.join(p, constraints);
    }
    assert_eq!(queue.waiting(), MAX_TICKETS);
    for p in 0..(MAX_PLAYER_RECORDS as i64 + 5) {
        queue.note_nat_type(p, 1);
    }
    let (nat_types, _, _) = queue.held();
    assert_eq!(nat_types, MAX_PLAYER_RECORDS);
    let pairs = MatchQueue::default();
    for p in 0..(MAX_PAIRED as i64 + 5) {
        pairs.join(2 * p, Default::default());
        pairs.join(2 * p + 1, Default::default());
    }
    assert!(pairs.held().2 <= MAX_PAIRED);
}

/// One queue serves every listener, so two players of different titles who
/// search with the same filters are not paired: each connection's title is
/// part of what it is matched on.
#[test]
fn two_titles_searching_on_one_queue_are_not_paired() {
    let config = config();
    let on = |title: Title, steam_id: u64| {
        let p = profile(title, &config);
        let mut login = KvMessage::new();
        login
            .set_text("msg", "CMD_LOGIN")
            .set_num("rqid", 1)
            .set_text("username", &format!("{steam_id:x}"));
        p.handler().answer(&login);
        p
    };
    let pes2016 = on(Title::Pes2016, ALICE);
    let pes2017 = on(Title::Pes2017, BOB);
    pes2016.handler().answer(&request("CMD_START_MATCHING", 0));
    pes2017.handler().answer(&request("CMD_START_MATCHING", 0));
    assert_eq!(config.queue.waiting(), 2, "both still searching, unpaired");

    let second_2017 = on(Title::Pes2017, 76561198000000002);
    second_2017
        .handler()
        .answer(&request("CMD_START_MATCHING", 0));
    assert_eq!(config.queue.waiting(), 1, "the two PES 2017 players paired");
}
