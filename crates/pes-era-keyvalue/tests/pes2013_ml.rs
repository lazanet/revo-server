//! Master League Online: a club is found only once created, is created with
//! its base team's squad and the starting funds, and trades move funds.

use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::pes2013_ml::{Club, CONTRACT_PRICE, PRICE, START_FUNDS};
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::kv::KvMessage;
use pes_proto::Title;
use pes_world::command::Message;
use pes_world::ids::{ConnId, ProfileId};
use pes_world::model::Name;

/// A PES 2013 lobby chain on `conn`, whose connection has selected `pid`, as
/// the runtime tells it: the request mapped with the connection's id, and the
/// World's answer rendered for that connection.
fn playing_as(pid: i64, conn: u64) -> LobbyProfile {
    let service =
        LobbyProfile::menu_and_rooms_with_profiles(Title::Pes2013, MenuHandler::default(), None);
    let select =
        KvMessage::parse_payload(&format!("rqid=1,pid={pid},msg=\"CMD_SET_CURRENTPLAYER\""));
    service.handler().world_command(ConnId(conn), &select);
    service.handler().render_world_for(
        ConnId(conn),
        &Message::ProfileSelected {
            profile: ProfileId(pid as i32),
            name: Name::new("p"),
            detail: None,
        },
    );
    service
}

fn ask(h: &LobbyProfile, payload: &str) -> KvMessage {
    h.handler()
        .answer(&KvMessage::parse_payload(payload))
        .expect("answered")
}

#[test]
fn a_club_exists_only_after_it_is_created() {
    let pid = 7_000_001;
    let h = playing_as(pid, 0x2013_0000_7001);
    assert_eq!(
        ask(&h, &format!("rqid=1,pid={pid},msg=\"CMD_JOIN_ML_MODE\"")).text("result"),
        Some("NOERR")
    );
    assert_eq!(
        ask(&h, &format!("rqid=2,pid={pid},msg=\"CMD_GET_ML_MYTEAM\"")).text("result"),
        Some("ERR_NOTFOUND")
    );
    ask(&h, &format!("rqid=3,pid={pid},team_name=\"Club\",team_name_short=\"CLB\",base_team_id=101,check_team_name=\"NO\",msg=\"CMD_CREATE_ML_MYTEAM\""));
    let team = ask(&h, &format!("rqid=4,pid={pid},msg=\"CMD_GET_ML_MYTEAM\""));
    let myteam = team.record("myteam").expect("myteam record");
    assert_eq!(myteam.text("team_status"), Some("CREATED"));
    assert_eq!(myteam.num("team_funds"), Some(START_FUNDS));
    assert_eq!(myteam.num("base_team_id"), Some(101));
    // The client refuses a squad under 16 before a match.
    let squad = ask(
        &h,
        &format!("rqid=5,pid={pid},msg=\"CMD_GET_ML_MYTEAM_GAMEPLAYERLIST\""),
    );
    assert_eq!(squad.num("player_list_num"), Some(28), "the default squad");
}

#[test]
fn buying_and_selling_move_funds_and_the_squad() {
    let pid = 7_000_002;
    let h = playing_as(pid, 0x2013_0000_7002);
    ask(&h, &format!("rqid=1,pid={pid},team_name=\"C\",team_name_short=\"C\",base_team_id=101,msg=\"CMD_CREATE_ML_MYTEAM\""));
    let before = ask(
        &h,
        &format!("rqid=2,pid={pid},msg=\"CMD_GET_ML_MYTEAM_GAMEPLAYERLIST\""),
    )
    .num("player_list_num")
    .unwrap();
    let bought = ask(
        &h,
        &format!("rqid=3,pid={pid},gameplayer_id=999999,msg=\"CMD_BUY_ML_MARKET_GAMEPLAYER\""),
    );
    assert_eq!(
        bought.num("team_funds"),
        Some(START_FUNDS - PRICE - CONTRACT_PRICE)
    );
    let after = ask(
        &h,
        &format!("rqid=4,pid={pid},msg=\"CMD_GET_ML_MYTEAM_GAMEPLAYERLIST\""),
    );
    assert_eq!(after.num("player_list_num"), Some(before + 1));
    let entry = after.list("player_list").unwrap().last().unwrap().clone();
    for field in [
        "gameplayer_id",
        "uniform_number",
        "contract_term",
        "market_price",
        "overall",
        "goal",
        "assist",
    ] {
        assert!(entry.num(field).is_some(), "squad entry lacks {field}");
    }
    assert!(entry
        .record("injury")
        .and_then(|i| i.num("mcount_left"))
        .is_some());
    let sold = ask(
        &h,
        &format!("rqid=5,pid={pid},gameplayer_id=999999,msg=\"CMD_SELL_ML_MARKET_GAMEPLAYER\""),
    );
    assert_eq!(sold.num("team_funds"), Some(START_FUNDS - CONTRACT_PRICE));
}

/// A club belongs to the player who created it: a request naming another
/// player's `pid` still acts on the asker's own, and a connection that has
/// selected nobody acts on no club at all.
#[test]
fn a_request_cannot_reach_another_player_s_club() {
    let (owner, intruder) = (7_000_003, 7_000_004);
    let h = playing_as(owner, 0x2013_0000_7003);
    ask(&h, &format!("rqid=1,pid={owner},team_name=\"Mine\",team_name_short=\"M\",base_team_id=101,msg=\"CMD_CREATE_ML_MYTEAM\""));

    let other = playing_as(intruder, 0x2013_0000_7004);
    let sell = ask(
        &other,
        &format!("rqid=2,pid={owner},gameplayer_id=999999,msg=\"CMD_SELL_ML_MARKET_GAMEPLAYER\""),
    );
    assert_ne!(
        sell.num("team_funds"),
        Some(START_FUNDS + PRICE),
        "sold from the owner's club"
    );
    let looked = ask(
        &other,
        &format!("rqid=3,pid={owner},msg=\"CMD_GET_ML_MYTEAM\""),
    );
    assert_eq!(
        looked.text("result"),
        Some("ERR_NOTFOUND"),
        "the intruder has no club of its own"
    );

    let nobody =
        LobbyProfile::menu_and_rooms_with_profiles(Title::Pes2013, MenuHandler::default(), None);
    let refused = ask(
        &nobody,
        &format!("rqid=4,pid={owner},msg=\"CMD_GET_ML_MYTEAM\""),
    );
    assert_eq!(refused.text("result"), Some("ERR_REFUSED"));

    let mine = ask(&h, "rqid=5,msg=\"CMD_GET_ML_MYTEAM\"");
    assert_eq!(
        mine.record("myteam").and_then(|t| t.num("team_funds")),
        Some(START_FUNDS)
    );
}

// Persistence, the secondary reads, and a match booked to the club.

use pes_era_keyvalue::pes2013_ml::{CLUB_KEY, DRAW_INCOME, NEWS_KEY, WAGE, WIN_INCOME};
use pes_era_keyvalue::player_settings::PlayerSettings;
use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::{Event, MatchEndReason};
use pes_world::ids::UserId;
use pes_world::model::{Account, Profile, RelayPolicy, Score, Side};
use pes_world::{Command, World};

/// A World with `pid` selected on `conn`, so a save the chain hands it
/// becomes that player's event.
fn world_with(pid: i64, conn: u64) -> World {
    let mut world = World::new([]);
    world.apply(Command::Connected {
        conn: ConnId(conn),
        title: Title::Pes2013,
    });
    world.apply(Command::Authenticated {
        conn: ConnId(conn),
        account: Account {
            id: UserId(pid as u32),
            display_name: Name::new("p"),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(
            ProfileId(pid as i32),
            UserId(pid as u32),
            Name::new("p"),
        )],
    });
    world.apply(Command::SelectProfile {
        conn: ConnId(conn),
        profile: ProfileId(pid as i32),
    });
    world
}

fn chain_with(settings: PlayerSettings, pid: i64, conn: u64) -> LobbyProfile {
    let service = LobbyProfile::menu_and_rooms_with_profiles(
        Title::Pes2013,
        MenuHandler::default().with_player_settings(settings),
        None,
    );
    let select =
        KvMessage::parse_payload(&format!("rqid=1,pid={pid},msg=\"CMD_SET_CURRENTPLAYER\""));
    service.handler().world_command(ConnId(conn), &select);
    service.handler().render_world_for(
        ConnId(conn),
        &Message::ProfileSelected {
            profile: ProfileId(pid as i32),
            name: Name::new("p"),
            detail: None,
        },
    );
    service
}

/// Answer a request as the runtime does, and hand the World whatever it
/// asks to keep. Returns the reply and the events the World recorded.
fn exchange(
    h: &LobbyProfile,
    world: &mut World,
    conn: u64,
    payload: &str,
) -> (KvMessage, Vec<Event>) {
    let request = KvMessage::parse_payload(payload);
    let reply = h.handler().answer(&request).expect("answered");
    let events = match h.handler().world_side_effect(ConnId(conn), &request) {
        Some(command) => world.apply(command).events,
        None => Vec::new(),
    };
    (reply, events)
}

fn through_sqlite(name: &str, events: &[Event]) -> PlayerSettings {
    let path = std::env::temp_dir().join(format!("pes-ml-{name}-{}.db", std::process::id()));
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

#[test]
fn a_club_and_its_comments_survive_a_restart() {
    let (pid, conn) = (7_000_010, 0x2013_0000_7010);
    let h = chain_with(PlayerSettings::default(), pid, conn);
    let mut world = world_with(pid, conn);
    let mut events = Vec::new();
    for payload in [
        format!("rqid=1,pid={pid},team_name=\"Kept FC\",team_name_short=\"KFC\",base_team_id=101,check_team_name=\"NO\",msg=\"CMD_CREATE_ML_MYTEAM\""),
        format!("rqid=2,pid={pid},comment=\"hello\",msg=\"CMD_SET_ML_NEWS_COMMENT_TEAM_CREATE\""),
        format!("rqid=3,pid={pid},gameplayer_id=999998,msg=\"CMD_BUY_ML_MARKET_GAMEPLAYER\""),
        format!("rqid=4,pid={pid},gameplayer_id=999998,comment=\"signed\",msg=\"CMD_SET_ML_NEWS_COMMENT_BUY\""),
        format!("rqid=5,pid={pid},gameplayer_id=12,msg=\"CMD_ADD_ML_MARKET_CHECKLIST\""),
    ] {
        let (reply, e) = exchange(&h, &mut world, conn, &payload);
        assert_eq!(reply.text("result"), Some("NOERR"), "{payload}");
        assert!(!e.is_empty(), "nothing kept for {payload}");
        events.extend(e);
    }
    let keys: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            Event::ProfileDataSaved { key, .. } => Some(key.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        keys.contains(&CLUB_KEY) && keys.contains(&NEWS_KEY),
        "{keys:?}"
    );

    let reads = [
        format!("rqid=6,pid={pid},msg=\"CMD_GET_ML_MYTEAM\""),
        format!("rqid=7,pid={pid},msg=\"CMD_GET_ML_MYTEAM_GAMEPLAYERLIST\""),
        format!("rqid=8,pid={pid},msg=\"CMD_GET_ML_MARKET_CHECKLIST\""),
        format!("rqid=9,pid={pid},lang=\"EN\",news_type=\"COMMENT\",msg=\"CMD_GET_ML_NEWS_LIST\""),
        format!("rqid=10,pid={pid},lang=\"EN\",msg=\"CMD_GET_ML_EVENTLIST\""),
    ];
    let before: Vec<KvMessage> = reads.iter().map(|r| ask(&h, r)).collect();
    let news = &before[3];
    assert_eq!(news.num("news_list_num"), Some(2));
    let newest = &news.list("news_list").unwrap()[0];
    assert_eq!(newest.text("news_kind"), Some("COMMENT_NEWS_BUY"));
    assert_eq!(newest.text("comment"), Some("signed"));
    assert_eq!(newest.text("name"), Some("Kept FC"));
    assert_eq!(newest.num("pid"), Some(pid));
    let history = &before[4];
    assert_eq!(history.num("event_num"), Some(2), "created, then bought");
    assert_eq!(
        history.list("event_list").unwrap()[0].text("event_type"),
        Some("BUY")
    );

    let restarted = chain_with(through_sqlite("club", &events), pid, 0x2013_0000_7011);
    let after: Vec<KvMessage> = reads.iter().map(|r| ask(&restarted, r)).collect();
    assert_eq!(
        after, before,
        "a new process answers every read the same way"
    );
}

#[test]
fn a_master_league_match_is_booked_to_the_club_and_kept() {
    let (pid, conn) = (7_000_020, 0x2013_0000_7020);
    let settings = PlayerSettings::default();
    let h = chain_with(settings.clone(), pid, conn);
    let mut world = world_with(pid, conn);
    let (_, mut events) = exchange(&h, &mut world, conn, &format!(
        "rqid=1,pid={pid},team_name=\"Played\",team_name_short=\"P\",base_team_id=101,msg=\"CMD_CREATE_ML_MYTEAM\""
    ));
    let squad = ask(
        &h,
        &format!("rqid=2,pid={pid},msg=\"CMD_GET_ML_MYTEAM_GAMEPLAYERLIST\""),
    )
    .num("player_list_num")
    .unwrap();
    let (reply, e) = exchange(&h, &mut world, conn, &format!(
        "rqid=3,pid={pid},gameplayer_id_list_num=0,gameplayer_id_list=[],msg=\"CMD_SEND_ML_GAMEPLAYERS\""
    ));
    assert_eq!(reply.text("result"), Some("NOERR"));
    assert!(e.is_empty(), "nothing changed yet");

    // The result the World sends both players, as rendered for this one.
    let result = Message::MatchResult {
        room: pes_world::ids::RoomId(1),
        winner: Some(Side::Away),
        reason: MatchEndReason::Normal,
        score: Score { home: 0, away: 2 },
        home: Some(ProfileId(9)),
        away: Some(ProfileId(pid as i32)),
        lines: Vec::new(),
        session: None,
    };
    h.handler().render_world_for(ConnId(conn), &result);
    // Rendered twice, booked once.
    h.handler().render_world_for(ConnId(conn), &result);

    let (income, e) = exchange(
        &h,
        &mut world,
        conn,
        &format!("rqid=4,pid={pid},msg=\"CMD_GET_ML_MATCHINCOME_INFO\""),
    );
    assert!(
        matches!(&e[..], [Event::ProfileDataSaved { key, .. }] if key == CLUB_KEY),
        "the booked club is kept: {e:?}"
    );
    events.extend(e);
    let funds = START_FUNDS + WIN_INCOME - WAGE * squad;
    assert_eq!(income.num("income"), Some(WIN_INCOME));
    assert_eq!(income.num("team_funds"), Some(funds));
    let expense = ask(
        &h,
        &format!("rqid=5,pid={pid},msg=\"CMD_GET_ML_MATCHEXPENSE\""),
    );
    assert_eq!(expense.num("expense"), Some(WAGE * squad));

    let record = ask(
        &h,
        &format!("rqid=6,pid={pid},msg=\"CMD_GET_ML_MATCHRECORD\""),
    );
    let m = record.record("match_record").expect("match_record");
    assert_eq!(
        (m.num("win_num"), m.num("draw_num"), m.num("lose_num")),
        (Some(1), Some(0), Some(0))
    );
    assert_eq!(
        record.num("avr_get_goal"),
        Some(200),
        "goals per match, times 100"
    );
    assert_eq!(record.num("consecutive_win"), Some(1));

    let team = ask(&h, &format!("rqid=7,pid={pid},msg=\"CMD_GET_ML_MYTEAM\""));
    assert_eq!(team.record("myteam").and_then(|t| t.num("point")), Some(3));

    // A second club, drawn, ranks behind on points.
    let (other, other_conn) = (7_000_021, 0x2013_0000_7021);
    let o = chain_with(settings.clone(), other, other_conn);
    ask(&o, &format!("rqid=1,pid={other},team_name=\"Second\",team_name_short=\"S\",base_team_id=102,msg=\"CMD_CREATE_ML_MYTEAM\""));
    ask(
        &o,
        &format!("rqid=2,pid={other},msg=\"CMD_SEND_ML_GAMEPLAYERS\""),
    );
    o.handler().render_world_for(
        ConnId(other_conn),
        &Message::MatchResult {
            room: pes_world::ids::RoomId(2),
            winner: None,
            reason: MatchEndReason::Normal,
            score: Score { home: 1, away: 1 },
            home: Some(ProfileId(other as i32)),
            away: Some(ProfileId(8)),
            lines: Vec::new(),
            session: None,
        },
    );
    let theirs = ask(
        &o,
        &format!("rqid=3,pid={other},msg=\"CMD_GET_ML_MATCHINCOME_INFO\""),
    );
    assert_eq!(theirs.num("income"), Some(DRAW_INCOME));
    let mine = ask(
        &h,
        &format!("rqid=8,pid={pid},msg=\"CMD_GET_ML_MYRANKING\""),
    );
    let theirs = ask(
        &o,
        &format!("rqid=4,pid={other},msg=\"CMD_GET_ML_MYRANKING\""),
    );
    assert_eq!(mine.num("rating_rank"), Some(1));
    assert_eq!(theirs.num("rating_rank"), Some(2));
    assert_eq!(
        mine.num("rating_total_rank_num"),
        theirs.num("rating_total_rank_num")
    );

    let restarted = chain_with(through_sqlite("match", &events), pid, 0x2013_0000_7022);
    assert_eq!(
        ask(
            &restarted,
            &format!("rqid=6,pid={pid},msg=\"CMD_GET_ML_MATCHRECORD\"")
        ),
        record
    );
}

/// A retail client posts `CMD_SEND_ML_GAMEPLAYERS` about two seconds after
/// the result push (observed, two clients, 2026-10-02); the result is held
/// for the player and booked when the report arrives, and stored by the next
/// Master League request.
#[test]
fn a_result_that_arrives_before_the_report_is_still_booked() {
    let (pid, conn) = (7_000_030, 0x2013_0000_7030);
    let h = chain_with(PlayerSettings::default(), pid, conn);
    let mut world = world_with(pid, conn);
    exchange(&h, &mut world, conn, &format!(
        "rqid=1,pid={pid},team_name=\"Late\",team_name_short=\"L\",base_team_id=101,msg=\"CMD_CREATE_ML_MYTEAM\""
    ));
    let squad = ask(
        &h,
        &format!("rqid=2,pid={pid},msg=\"CMD_GET_ML_MYTEAM_GAMEPLAYERLIST\""),
    )
    .num("player_list_num")
    .unwrap();
    let result = Message::MatchResult {
        room: pes_world::ids::RoomId(3),
        winner: None,
        reason: MatchEndReason::Normal,
        score: Score { home: 0, away: 0 },
        home: Some(ProfileId(pid as i32)),
        away: Some(ProfileId(9)),
        lines: Vec::new(),
        session: None,
    };
    h.handler().render_world_for(ConnId(conn), &result);
    let (_, mut e) = exchange(&h, &mut world, conn, &format!(
        "rqid=3,pid={pid},gameplayer_id_list_num=0,gameplayer_id_list=[],msg=\"CMD_SEND_ML_GAMEPLAYERS\""
    ));
    let (income, later) = exchange(
        &h,
        &mut world,
        conn,
        &format!("rqid=4,pid={pid},msg=\"CMD_GET_ML_MATCHINCOME_INFO\""),
    );
    e.extend(later);
    assert_eq!(income.num("income"), Some(DRAW_INCOME));
    assert_eq!(
        income.num("team_funds"),
        Some(START_FUNDS + DRAW_INCOME - WAGE * squad)
    );
    assert!(
        e.iter()
            .any(|e| matches!(e, Event::ProfileDataSaved { key, .. } if key == CLUB_KEY)),
        "stored: {e:?}"
    );
    // A second report for the same match books nothing more.
    ask(
        &h,
        &format!("rqid=5,pid={pid},msg=\"CMD_SEND_ML_GAMEPLAYERS\""),
    );
    let again = ask(
        &h,
        &format!("rqid=6,pid={pid},msg=\"CMD_GET_ML_MATCHINCOME_INFO\""),
    );
    assert_eq!(again.num("team_funds"), income.num("team_funds"));
}

/// The HTTP rankings list the clubs the lobby keeps, ordered by the kind
/// asked for, each with its owner's name, and a url kind points the client
/// at each one.
/// `pid` plays a Master League match against player 8 and wins or loses it.
fn play(h: &LobbyProfile, pid: i64, conn: u64, won: bool) {
    ask(
        h,
        &format!("rqid=90,pid={pid},gameplayer_id_list_num=0,gameplayer_id_list=[],msg=\"CMD_SEND_ML_GAMEPLAYERS\""),
    );
    h.handler().render_world_for(
        ConnId(conn),
        &Message::MatchResult {
            room: pes_world::ids::RoomId(9),
            winner: Some(if won { Side::Home } else { Side::Away }),
            reason: MatchEndReason::Normal,
            score: Score {
                home: u32::from(won),
                away: u32::from(!won),
            },
            home: Some(ProfileId(pid as i32)),
            away: Some(ProfileId(8)),
            lines: Vec::new(),
            session: None,
        },
    );
}

#[test]
fn the_http_rankings_list_the_lobbys_clubs() {
    use pes_era_keyvalue::pes2013_ml::http_document;
    let settings = PlayerSettings::default();
    let (rich, poor) = (7_000_040, 7_000_041);
    for (pid, conn, team) in [
        (rich, 0x2013_0000_7040u64, "Rich"),
        (poor, 0x2013_0000_7041, "Poor"),
    ] {
        let h = chain_with(settings.clone(), pid, conn);
        ask(&h, &format!("rqid=1,pid={pid},team_name=\"{team}\",team_name_short=\"T\",base_team_id=101,msg=\"CMD_CREATE_ML_MYTEAM\""));
        if pid == poor {
            ask(
                &h,
                &format!(
                    "rqid=2,pid={pid},gameplayer_id=999997,msg=\"CMD_BUY_ML_MARKET_GAMEPLAYER\""
                ),
            );
        }
    }
    let form = |pairs: &[(&str, &str)]| {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect::<Vec<_>>()
    };
    let ranking = || {
        let body = http_document(
            &settings,
            "/pes2013/ml/ranking",
            &form(&[
                ("start_index", "1"),
                ("order", "ASC"),
                ("rankall_kind", "TEAM_FUNDS"),
                ("msg", "CMD_GET_ML_RANKING"),
            ]),
        )
        .expect("served");
        KvMessage::parse_payload(&body)
    };
    // Two new clubs have played nothing, so neither takes a place: no row of
    // zero points tied for first.
    let empty = ranking();
    assert_eq!(empty.num("total_rank_num"), Some(0));
    assert_eq!(empty.num("rank_list_num"), Some(0));
    for (pid, conn, won) in [
        (rich, 0x2013_0000_7040u64, true),
        (poor, 0x2013_0000_7041, false),
    ] {
        let h = chain_with(settings.clone(), pid, conn);
        play(&h, pid, conn, won);
    }
    let reply = ranking();
    assert_eq!(reply.text("result"), Some("NOERR"));
    assert_eq!(reply.num("total_rank_num"), Some(2));
    let list = reply.list("rank_list").expect("rank_list");
    assert_eq!(list[0].text("team_name"), Some("Rich"));
    assert_eq!(list[0].num("rank"), Some(1));
    assert_eq!(
        list[0].text("name"),
        Some("p"),
        "the owner's name, from the selection"
    );
    assert_eq!(list[1].num("pid"), Some(poor));
    assert_eq!(
        list[1].record("match_rec").and_then(|m| m.num("win_num")),
        Some(0)
    );

    let popular = KvMessage::parse_payload(
        &http_document(
            &settings,
            "/pes2013/ml/popularranking",
            &form(&[("msg", "CMD_GET_ML_MARKET_POPULARRANKING")]),
        )
        .expect("served"),
    );
    let top = &popular.list("rank_list").unwrap()[0];
    assert_eq!(
        top.num("owner_num"),
        Some(2),
        "every club holds the default squad"
    );
    let history = KvMessage::parse_payload(
        &http_document(
            &settings,
            "/pes2013/ml/gameplayerhistory",
            &form(&[
                ("gameplayer_id", "999997"),
                ("msg", "CMD_GET_ML_MARKET_GAMEPLAYERHISTORY"),
            ]),
        )
        .expect("served"),
    );
    assert_eq!(history.num("owner_num"), Some(1));
    assert!(http_document(&settings, "/pes2013/topmenu", &[]).is_none());

    let kinds: Vec<&str> = pes_era_keyvalue::gateinfo::PES2013_URL_KINDS
        .iter()
        .map(|(k, _)| *k)
        .collect();
    for kind in [
        "ML_RANKING",
        "ML_POPULARRANKING",
        "ML_PRICERANKING",
        "ML_GAINRANKING",
        "ML_GAMEPLAYERHISTORY",
    ] {
        assert!(kinds.contains(&kind), "{kind}");
    }
}

/// Held results and in-match flags are process-wide, keyed by pid, and tests
/// in this file share the process: every test must use its own pid, or one
/// test's held result is booked by another's `CMD_SEND_ML_GAMEPLAYERS`.
/// Two tests sharing a pid made `a_result_that_arrives_before_the_report_is_still_booked`
/// fail depending on thread interleaving.
#[test]
fn every_test_in_this_file_uses_its_own_pid() {
    let src = include_str!("pes2013_ml.rs");
    let mut seen = std::collections::HashMap::new();
    for (n, line) in src.lines().enumerate() {
        let Some(rest) = line.trim_start().strip_prefix("let (pid, conn) = (7_") else {
            continue;
        };
        let pid = rest.split(',').next().unwrap_or("").to_string();
        if let Some(prev) = seen.insert(pid.clone(), n + 1) {
            panic!("pid {pid} is used at lines {prev} and {}", n + 1);
        }
    }
    assert!(seen.len() > 3, "the scan found {seen:?}");
}

/// A result for a player who was not in a Master League match leaves the
/// club alone.
#[test]
fn an_ordinary_match_is_not_booked() {
    let (pid, conn) = (7_000_031, 0x2013_0000_7031);
    let h = chain_with(PlayerSettings::default(), pid, conn);
    ask(&h, &format!("rqid=1,pid={pid},team_name=\"Idle\",team_name_short=\"I\",base_team_id=101,msg=\"CMD_CREATE_ML_MYTEAM\""));
    h.handler().render_world_for(
        ConnId(conn),
        &Message::MatchResult {
            room: pes_world::ids::RoomId(3),
            winner: Some(Side::Home),
            reason: MatchEndReason::Normal,
            score: Score { home: 1, away: 0 },
            home: Some(ProfileId(pid as i32)),
            away: Some(ProfileId(8)),
            lines: Vec::new(),
            session: None,
        },
    );
    let record = ask(
        &h,
        &format!("rqid=2,pid={pid},msg=\"CMD_GET_ML_MATCHRECORD\""),
    );
    assert_eq!(
        record.record("match_record").and_then(|m| m.num("win_num")),
        Some(0)
    );
}

fn club_with(pid: i64, conn: u64, name: &str) -> LobbyProfile {
    let h = playing_as(pid, conn);
    ask(&h, &format!("rqid=1,pid={pid},team_name=\"{name}\",team_name_short=\"T\",base_team_id=101,msg=\"CMD_CREATE_ML_MYTEAM\""));
    h
}

fn buy(h: &LobbyProfile, pid: i64, id: i64) -> KvMessage {
    ask(
        h,
        &format!("rqid=7,pid={pid},gameplayer_id={id},msg=\"CMD_BUY_ML_MARKET_GAMEPLAYER\""),
    )
}

fn sell(h: &LobbyProfile, pid: i64, id: i64) -> KvMessage {
    ask(
        h,
        &format!("rqid=8,pid={pid},gameplayer_id={id},msg=\"CMD_SELL_ML_MARKET_GAMEPLAYER\""),
    )
}

/// Opening Master League again, and leaving it, answers each time and leaves
/// the club as it was.
#[test]
fn opening_master_league_twice_changes_nothing() {
    let (pid, conn) = (7_000_050, 0x2013_0000_7050u64);
    let h = club_with(pid, conn, "Twice");
    let team = |h: &LobbyProfile| ask(h, &format!("rqid=2,pid={pid},msg=\"CMD_GET_ML_MYTEAM\""));
    let before = team(&h);
    for command in [
        "CMD_JOIN_ML_MODE",
        "CMD_JOIN_ML_MODE",
        "CMD_LEAVE_ML_MODE",
        "CMD_JOIN_ML_MODE",
    ] {
        let r = ask(&h, &format!("rqid=3,pid={pid},msg=\"{command}\""));
        assert_eq!(r.text("result"), Some("NOERR"), "{command}");
    }
    assert_eq!(team(&h), before);
}

/// Every refusal is a name from the command's own error list, not the
/// generic refusal.
#[test]
fn buying_selling_and_extending_refuse_under_the_clients_own_names() {
    let (pid, conn) = (7_000_051, 0x2013_0000_7051u64);
    let nobody = playing_as(pid + 100, conn + 100);
    assert_eq!(
        buy(&nobody, pid + 100, 5).text("result"),
        Some("ERR_NOTFOUND")
    );
    assert_eq!(
        sell(&nobody, pid + 100, 5).text("result"),
        Some("ERR_DATANOTFOUND")
    );
    let extend = |h: &LobbyProfile, p: i64, id: i64| {
        ask(h, &format!("rqid=9,pid={p},gameplayer_id={id},extend_contract_term=\"YEAR_1\",msg=\"CMD_EXTEND_ML_MARKET_GAMEPLAYER\""))
    };
    assert_eq!(
        extend(&nobody, pid + 100, 5).text("result"),
        Some("ERR_NOTFOUND")
    );

    let h = club_with(pid, conn, "Errors");
    // Not in the squad: nothing to sell or extend.
    assert_eq!(
        sell(&h, pid, 999_001).text("result"),
        Some("ERR_DATANOTFOUND")
    );
    assert_eq!(
        extend(&h, pid, 999_001).text("result"),
        Some("ERR_NOTFOUND")
    );
    // Down to the least a club may be left with, then one more.
    let squad = ask(
        &h,
        &format!("rqid=2,pid={pid},msg=\"CMD_GET_ML_MYTEAM_GAMEPLAYERLIST\""),
    );
    let ids: Vec<i64> = squad
        .list("player_list")
        .unwrap()
        .iter()
        .map(|p| p.num("gameplayer_id").unwrap())
        .collect();
    let spare = ids.len() - pes_era_keyvalue::pes2013_ml::SQUAD_MIN;
    for id in &ids[..spare] {
        assert_eq!(sell(&h, pid, *id).text("result"), Some("NOERR"));
    }
    assert_eq!(
        sell(&h, pid, ids[spare]).text("result"),
        Some("ERR_TEAM_MEMBER_LACK")
    );
}

#[test]
fn a_club_short_of_funds_is_refused_by_name() {
    let (pid, conn) = (7_000_052, 0x2013_0000_7052u64);
    let h = club_with(pid, conn, "Broke");
    // The starting funds pay for four signings and not a fifth.
    let results: Vec<_> = (0..5)
        .map(|n| buy(&h, pid, 800_000 + n).text("result").map(String::from))
        .collect();
    assert_eq!(
        results.last().cloned().flatten().as_deref(),
        Some("ERR_INSUFFICIENT_FUNDS"),
        "{results:?}"
    );
    assert!(results[..4].iter().all(|r| r.as_deref() == Some("NOERR")));
}

/// Ten signings a week; a sale of a player signed this week gives the
/// signing back, a sale of anyone else does not.
#[test]
fn ten_signings_a_week_and_a_sale_refunds_one() {
    let (pid, conn) = (7_000_053, 0x2013_0000_7053u64);
    let settings = PlayerSettings::default();
    let h = chain_with(settings.clone(), pid, conn);
    ask(&h, &format!("rqid=1,pid={pid},team_name=\"Weekly\",team_name_short=\"T\",base_team_id=101,msg=\"CMD_CREATE_ML_MYTEAM\""));
    // Funds for every signing of the week; the starting funds pay for four.
    let mut club = Club::from_fields(&settings.get(pid, CLUB_KEY).unwrap());
    club.funds = 10_000_000;
    settings.save(pid, CLUB_KEY, club.to_fields());
    let limit = pes_era_keyvalue::pes2013_ml::WEEKLY_SIGNINGS;
    let team = |h: &LobbyProfile| {
        ask(h, &format!("rqid=2,pid={pid},msg=\"CMD_GET_ML_MYTEAM\""))
            .record("myteam")
            .and_then(|m| m.num("enable_buy_num"))
    };
    assert_eq!(team(&h), Some(limit));
    for n in 0..limit {
        let r = buy(&h, pid, 810_000 + n);
        assert_eq!(r.text("result"), Some("NOERR"), "signing {n}");
        assert_eq!(r.num("enable_buy_num"), Some(limit - n - 1));
    }
    assert_eq!(team(&h), Some(0));
    assert_eq!(
        buy(&h, pid, 810_100).text("result"),
        Some("ERR_ENABLE_BUY_NUM")
    );
    // A player who was there all along does not give a signing back.
    let old = ask(
        &h,
        &format!("rqid=3,pid={pid},msg=\"CMD_GET_ML_MYTEAM_GAMEPLAYERLIST\""),
    )
    .list("player_list")
    .unwrap()[0]
        .num("gameplayer_id")
        .unwrap();
    let r = sell(&h, pid, old);
    assert_eq!(r.num("enable_buy_num"), Some(0));
    assert_eq!(
        buy(&h, pid, 810_100).text("result"),
        Some("ERR_ENABLE_BUY_NUM")
    );
    // One signed this week does.
    let r = sell(&h, pid, 810_003);
    assert_eq!(r.num("enable_buy_num"), Some(1));
    assert_eq!(team(&h), Some(1));
    assert_eq!(buy(&h, pid, 810_100).text("result"), Some("NOERR"));
}

/// A club that has not played has no rank to report, and takes no place in
/// the ranking another club reads.
#[test]
fn a_new_club_has_no_rank_and_takes_no_place() {
    let (veteran, new) = (7_000_054, 7_000_055);
    let h = club_with(veteran, 0x2013_0000_7054, "Vet");
    let fresh = club_with(new, 0x2013_0000_7055, "Fresh");
    play(&h, veteran, 0x2013_0000_7054, true);
    let mine = |h: &LobbyProfile, pid: i64| {
        ask(h, &format!("rqid=4,pid={pid},msg=\"CMD_GET_ML_MYRANKING\""))
    };
    let fresh_rank = mine(&fresh, new);
    assert_eq!(fresh_rank.text("result"), Some("NOERR"));
    assert!(fresh_rank.num("rating_rank").is_none(), "{fresh_rank:?}");
    assert!(mine(&h, veteran).num("rating_rank").is_some());
}
