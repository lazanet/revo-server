//! PES 2013 community versus results: communities made and joined in a real
//! World, results booked from what each player's connection is sent, served
//! over HTTP in the shapes the client's readers take, and kept through SQLite.
//!
//! Its own test binary, because the members of each community are remembered
//! process-wide and every World here numbers its first community 1.

use pes_era_keyvalue::gateinfo::PES2013_URL_KINDS;
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::pes2013_commu_stats::{
    book, http_document, HTTP_PATH, VERSUS_KEY, WIDGET_PATH,
};
use pes_era_keyvalue::player_settings::PlayerSettings;
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::kv::KvMessage;
use pes_proto::Title;
use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::{Effect, Event, MatchEndReason, Message};
use pes_world::ids::{ConnId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy, Score, Side};
use pes_world::{Command, World};

struct Seat {
    pid: i64,
    conn: ConnId,
    chain: LobbyProfile,
}

/// Connect, log in and select `pid` in the World, and tell a chain of its
/// own which player its connection selected, as the runtime does.
fn seat(world: &mut World, settings: &PlayerSettings, pid: i64, conn: u64) -> Seat {
    let conn = ConnId(conn);
    let name = Name::new(format!("p{pid}"));
    world.apply(Command::Connected {
        conn,
        title: Title::Pes2013,
    });
    world.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(pid as u32),
            display_name: name.clone(),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(
            ProfileId(pid as i32),
            UserId(pid as u32),
            name.clone(),
        )],
    });
    world.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(pid as i32),
    });
    let chain = LobbyProfile::menu_and_rooms_with_profiles(
        Title::Pes2013,
        MenuHandler::default().with_player_settings(settings.clone()),
        None,
    );
    let select =
        KvMessage::parse_payload(&format!("rqid=1,pid={pid},msg=\"CMD_SET_CURRENTPLAYER\""));
    chain.handler().world_command(conn, &select);
    chain.handler().render_world_for(
        conn,
        &Message::ProfileSelected {
            profile: ProfileId(pid as i32),
            name,
            detail: None,
        },
    );
    Seat { pid, conn, chain }
}

/// Send a community command through the chain to the World, render what the
/// World sends this connection, and apply any save the chain asks for.
/// Returns the reply naming the command and the events recorded.
fn send(world: &mut World, s: &Seat, payload: &str) -> (KvMessage, Vec<Event>) {
    let request = KvMessage::parse_payload(payload);
    let command = s
        .chain
        .handler()
        .world_command(s.conn, &request)
        .expect("routed to the World");
    let mut outcome = world.apply(command);
    if let Some(save) = s.chain.handler().world_side_effect(s.conn, &request) {
        let more = world.apply(save);
        outcome.events.extend(more.events);
    }
    let mut replies = Vec::new();
    for effect in &outcome.effects {
        if let Effect::Send { conn, message } = effect {
            if *conn == s.conn {
                replies.extend(s.chain.handler().render_world_for(s.conn, message));
            }
        }
    }
    let name = request.command().unwrap().to_string();
    let reply = replies
        .into_iter()
        .find(|r| r.command() == Some(&name))
        .expect("a reply");
    (reply, outcome.events)
}

fn result(home: i64, away: i64, winner: Option<Side>, reason: MatchEndReason) -> Message {
    Message::MatchResult {
        room: RoomId(1),
        winner,
        reason,
        score: Score { home: 2, away: 1 },
        home: Some(ProfileId(home as i32)),
        away: Some(ProfileId(away as i32)),
        lines: Vec::new(),
        session: None,
    }
}

fn fetch(settings: &PlayerSettings, form: &[(&str, String)]) -> KvMessage {
    let form: Vec<(String, String)> = form
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    KvMessage::parse_payload(&http_document(settings, HTTP_PATH, &form).expect("a document"))
}

fn counts(element: &KvMessage) -> (Option<i64>, Option<i64>, Option<i64>) {
    let stats = &element.list("stats").expect("stats as a one-element list")[0];
    (
        stats.num("win_count"),
        stats.num("draw_count"),
        stats.num("lose_count"),
    )
}

fn through_sqlite(events: &[Event]) -> PlayerSettings {
    through_sqlite_as("versus", events)
}

/// Tests run in parallel, so each keeps its own database file.
fn through_sqlite_as(tag: &str, events: &[Event]) -> PlayerSettings {
    let path =
        std::env::temp_dir().join(format!("pes-commu-stats-{tag}-{}.db", std::process::id()));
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
fn versus_results_list_the_members_and_survive_a_restart() {
    let settings = PlayerSettings::default();
    let mut world = World::new([]);
    let a = seat(&mut world, &settings, 4101, 0x0020_13c0_4101);
    let b = seat(&mut world, &settings, 4102, 0x0020_13c0_4102);
    let c = seat(&mut world, &settings, 4103, 0x0020_13c0_4103);
    let outsider = seat(&mut world, &settings, 4104, 0x0020_13c0_4104);

    let (created, _) = send(
        &mut world,
        &a,
        "rqid=2,commu_name=\"Versus\",commu_description=\"\",msg=\"CMD_CREATE_COMMU\"",
    );
    assert_eq!(created.text("result"), Some("NOERR"));
    for s in [&b, &c] {
        let (joined, _) = send(
            &mut world,
            s,
            "rqid=3,commu_id=1,password=\"\",msg=\"CMD_JOIN_COMMU\"",
        );
        assert_eq!(joined.text("result"), Some("NOERR"));
    }
    // The joined list every login asks for describes the community, members
    // and all.
    let (joined, _) = send(&mut world, &a, "rqid=4,msg=\"CMD_GET_JOINEDCOMMULIST\"");
    assert_eq!(joined.num("commu_num"), Some(1));

    // a beats b at home; a and c draw; a loses to the outsider; one match
    // with b ends abnormally and counts for nobody. Each player books what
    // their own connection is sent.
    for s in [&a, &b] {
        s.chain.handler().render_world_for(
            s.conn,
            &result(a.pid, b.pid, Some(Side::Home), MatchEndReason::Normal),
        );
        s.chain.handler().render_world_for(
            s.conn,
            &result(b.pid, a.pid, None, MatchEndReason::Abnormal),
        );
    }
    for s in [&a, &c] {
        s.chain
            .handler()
            .render_world_for(s.conn, &result(c.pid, a.pid, None, MatchEndReason::Normal));
    }
    a.chain.handler().render_world_for(
        a.conn,
        &result(
            outsider.pid,
            a.pid,
            Some(Side::Home),
            MatchEndReason::Normal,
        ),
    );

    let list = |settings: &PlayerSettings, of: i64| {
        fetch(
            settings,
            &[
                ("msg", "CMD_GET_COMMU_MEMBERSRESULTSLIST_VS".into()),
                ("commu_id", "1".into()),
                ("pid", a.pid.to_string()),
                ("stats_pid", of.to_string()),
            ],
        )
    };
    let mine = list(&settings, a.pid);
    assert_eq!(mine.text("result"), Some("NOERR"));
    assert_eq!(
        mine.num("stats_num"),
        Some(2),
        "every other member, the outsider not among them"
    );
    let rows = mine.list("stats_list").expect("stats_list");
    assert_eq!(
        rows.iter()
            .map(|r| r.num("pid").unwrap())
            .collect::<Vec<_>>(),
        vec![b.pid, c.pid]
    );
    assert_eq!(rows[0].text("name"), Some("p4102"));
    assert_eq!(counts(&rows[0]), (Some(1), Some(0), Some(0)));
    assert_eq!(counts(&rows[1]), (Some(0), Some(1), Some(0)));

    // b's own view of the same match.
    let theirs = list(&settings, b.pid);
    let rows = theirs.list("stats_list").expect("stats_list");
    assert_eq!(
        rows.iter()
            .map(|r| r.num("pid").unwrap())
            .collect::<Vec<_>>(),
        vec![a.pid, c.pid]
    );
    assert_eq!(counts(&rows[0]), (Some(0), Some(0), Some(1)));
    assert_eq!(
        counts(&rows[1]),
        (Some(0), Some(0), Some(0)),
        "a member never played"
    );

    // The session scene's head to head, for the asker.
    let one = |settings: &PlayerSettings, oppo: i64| {
        fetch(
            settings,
            &[
                ("msg", "CMD_GET_COMMU_MEMBERSRESULTS_VS".into()),
                ("oppo_pid", oppo.to_string()),
                ("pid", a.pid.to_string()),
            ],
        )
    };
    let head = one(&settings, outsider.pid);
    let row = &head.list("stats").expect("stats as a one-element list")[0];
    assert_eq!(row.num("pid"), Some(outsider.pid));
    assert_eq!(counts(row), (Some(0), Some(0), Some(1)));

    // Stored with a's next community command, and read back after a restart.
    let (_, events) = send(&mut world, &a, "rqid=5,msg=\"CMD_GET_JOINEDCOMMULIST\"");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::ProfileDataSaved { key, .. } if key == VERSUS_KEY)),
        "the versus record is kept: {events:?}",
    );
    let (_, again) = send(&mut world, &a, "rqid=6,msg=\"CMD_GET_JOINEDCOMMULIST\"");
    assert!(
        again
            .iter()
            .all(|e| !matches!(e, Event::ProfileDataSaved { .. })),
        "nothing new to keep"
    );
    let restored = through_sqlite(&events);
    assert_eq!(list(&restored, a.pid), mine);
    assert_eq!(one(&restored, outsider.pid), head);
}

#[test]
fn a_community_nobody_has_described_lists_nobody_and_other_paths_are_not_ours() {
    let settings = PlayerSettings::default();
    let empty = fetch(
        &settings,
        &[
            ("msg", "CMD_GET_COMMU_MEMBERSRESULTSLIST_VS".into()),
            ("commu_id", "777".into()),
            ("stats_pid", "1".into()),
        ],
    );
    assert_eq!(empty.num("stats_num"), Some(0));
    assert!(http_document(
        &settings,
        "/pes2013/ml/ranking",
        &[("msg".into(), "CMD_GET_ML_RANKING".into())]
    )
    .is_none());
    assert!(http_document(
        &settings,
        HTTP_PATH,
        &[("msg".into(), "CMD_GET_ML_RANKING".into())]
    )
    .is_none());
    assert!(PES2013_URL_KINDS
        .iter()
        .any(|(k, p)| *k == "COMMU_STATS" && *p == HTTP_PATH));
}

/// The session overlay's first fetch: the players this one has played, as
/// `0x559640` reads them (`play_num`, then `play_list[i]`).
#[test]
fn the_played_user_list_names_every_opponent_with_a_result() {
    let settings = PlayerSettings::default();
    book(
        &settings,
        7,
        &result(7, 9, Some(Side::Home), MatchEndReason::Normal),
    );
    book(&settings, 7, &result(3, 7, None, MatchEndReason::Normal));
    book(
        &settings,
        7,
        &result(7, 5, Some(Side::Away), MatchEndReason::Abnormal),
    );
    let played = |pid: i64| {
        let form = vec![
            (
                "msg".to_string(),
                "CMD_GET_WIDGET_PLAYEDUSERLIST".to_string(),
            ),
            ("pid".to_string(), pid.to_string()),
        ];
        KvMessage::parse_payload(&http_document(&settings, WIDGET_PATH, &form).expect("a document"))
    };
    let mine = played(7);
    assert_eq!(mine.text("result"), Some("NOERR"));
    assert_eq!(
        mine.num("play_num"),
        Some(2),
        "an abnormal end is not a match played"
    );
    let Some(pes_proto::kv::KvValue::Array(list)) = mine.get("play_list") else {
        panic!("play_list: {mine:?}")
    };
    assert_eq!(
        list.iter().filter_map(|v| v.as_i64()).collect::<Vec<_>>(),
        vec![3, 9]
    );
    assert_eq!(played(1).num("play_num"), Some(0));
    let other = vec![(
        "msg".to_string(),
        "CMD_GET_COMMU_MEMBERSRESULTS_VS".to_string(),
    )];
    assert!(http_document(&settings, WIDGET_PATH, &other).is_none());
    assert!(PES2013_URL_KINDS
        .iter()
        .any(|(k, p)| *k == "WIDGET" && *p == WIDGET_PATH));
}

/// A 1 VS 1 session's match is a head-to-head; a multi-player free match's
/// is not, even between its two side leaders, and it is kept for the
/// community instead, surviving the store.
#[test]
fn only_a_one_on_one_sessions_match_is_a_head_to_head() {
    use pes_era_keyvalue::pes2013_commu_stats::{tally, team_free_matches, total_tally};
    use pes_world::ids::MatchId;
    use pes_world::session_room::{SessionKey, SessionKind, SessionMatch};
    let settings = PlayerSettings::default();
    let in_session = |kind: SessionKind, id: u64| {
        let mut m = result(8101, 8102, Some(Side::Home), MatchEndReason::Normal);
        if let Message::MatchResult { session, .. } = &mut m {
            *session = Some(SessionMatch {
                key: SessionKey {
                    kind,
                    friends: false,
                    community: 31,
                },
                recorded: Some(MatchId(id)),
                sides: vec![
                    (ProfileId(8101), Side::Home),
                    (ProfileId(8102), Side::Away),
                    (ProfileId(8103), Side::Away),
                ],
                opponent: None,
            });
        }
        m
    };
    for pid in [8101, 8102, 8103] {
        book(&settings, pid, &in_session(SessionKind::FreeMatch1v1, 1));
        book(&settings, pid, &in_session(SessionKind::TeamFreeMatch, 2));
        // The same result told again counts once.
        book(&settings, pid, &in_session(SessionKind::TeamFreeMatch, 2));
        book(&settings, pid, &in_session(SessionKind::TeamFreeMatch, 3));
    }
    assert_eq!(
        tally(&settings, 8101, 8102).win,
        1,
        "the 1 VS 1 session's win only"
    );
    assert_eq!(total_tally(&settings, 8102).lose, 1);
    assert_eq!(tally(&settings, 8103, 8101), Default::default());
    assert_eq!(team_free_matches(&settings, 31), 2);
    assert_eq!(team_free_matches(&settings, 32), 0);
    // An abnormal end completes nothing.
    let mut broken = in_session(SessionKind::TeamFreeMatch, 4);
    if let Message::MatchResult { reason, .. } = &mut broken {
        *reason = MatchEndReason::Abnormal;
    }
    book(&settings, 8101, &broken);
    assert_eq!(team_free_matches(&settings, 31), 2);

    // Kept with the player's record, and read back the same.
    let events: Vec<Event> = [8101i64, 8102, 8103]
        .iter()
        .map(|pid| Event::ProfileDataSaved {
            profile: ProfileId(*pid as i32),
            key: VERSUS_KEY.to_string(),
            fields: settings.get(*pid, VERSUS_KEY).expect("a record"),
        })
        .collect();
    let restored = through_sqlite_as("teamfree", &events);
    assert_eq!(team_free_matches(&restored, 31), 2);
    assert_eq!(tally(&restored, 8101, 8102).win, 1);
}
