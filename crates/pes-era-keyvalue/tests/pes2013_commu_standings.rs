//! PES 2013 community standings: communities made and joined in a real World,
//! results booked from what each player's connection is sent, kept through
//! SQLite, and the season ranking boards, results and contributions answered
//! from them in the shapes the client's readers take.
//!
//! Its own test binary, because the members of each community are remembered
//! process-wide and every World here numbers its first community 1.

use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::pes2013_commu_reads::{answer, Asker};
use pes_era_keyvalue::pes2013_commu_stats::VERSUS_KEY;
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

/// Send a command through the chain to the World and render what the World
/// sends this connection. Returns the reply naming the command and the
/// events recorded.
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

fn result(home: i64, away: i64, winner: Option<Side>) -> Message {
    Message::MatchResult {
        room: RoomId(1),
        winner,
        reason: MatchEndReason::Normal,
        score: Score { home: 1, away: 0 },
        home: Some(ProfileId(home as i32)),
        away: Some(ProfileId(away as i32)),
        lines: Vec::new(),
        session: None,
    }
}

fn through_sqlite(events: &[Event]) -> PlayerSettings {
    let path = std::env::temp_dir().join(format!("pes-commu-standings-{}.db", std::process::id()));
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

fn ask(store: &PlayerSettings, conn: u64, player: i64, payload: &str) -> KvMessage {
    let none = |_| None;
    let asker = Asker {
        conn: Some(ConnId(conn)),
        player: Some(player),
        store,
        city_record: &none,
    };
    answer(&KvMessage::parse_payload(payload), &asker).expect("answered")
}

#[test]
fn season_boards_rank_communities_by_the_results_their_members_booked() {
    let settings = PlayerSettings::default();
    let mut world = World::new([]);
    let a = seat(&mut world, &settings, 5101, 0x0020_13c5_5101);
    let b = seat(&mut world, &settings, 5102, 0x0020_13c5_5102);
    let c = seat(&mut world, &settings, 5103, 0x0020_13c5_5103);
    let d = seat(&mut world, &settings, 5104, 0x0020_13c5_5104);

    // Two communities: a and b in "Reds", c and d in "Blues".
    let (created, _) = send(
        &mut world,
        &a,
        "rqid=2,commu_name=\"Reds\",commu_description=\"\",msg=\"CMD_CREATE_COMMU\"",
    );
    assert_eq!(created.text("result"), Some("NOERR"));
    send(
        &mut world,
        &b,
        "rqid=3,commu_id=1,password=\"\",msg=\"CMD_JOIN_COMMU\"",
    );
    let (created, _) = send(
        &mut world,
        &c,
        "rqid=2,commu_name=\"Blues\",commu_description=\"\",msg=\"CMD_CREATE_COMMU\"",
    );
    assert_eq!(created.text("result"), Some("NOERR"));
    send(
        &mut world,
        &d,
        "rqid=3,commu_id=2,password=\"\",msg=\"CMD_JOIN_COMMU\"",
    );
    for s in [&a, &c] {
        let (joined, _) = send(&mut world, s, "rqid=4,msg=\"CMD_GET_JOINEDCOMMULIST\"");
        assert_eq!(joined.num("commu_num"), Some(1));
    }

    // a beats c twice and draws with d; b loses to d. Reds: a 2W 1D, b 1L =
    // 7 points. Blues: c 2L, d 1D 1W = 4 points.
    for s in [&a, &c] {
        for _ in 0..2 {
            s.chain
                .handler()
                .render_world_for(s.conn, &result(a.pid, c.pid, Some(Side::Home)));
        }
    }
    for s in [&a, &d] {
        s.chain
            .handler()
            .render_world_for(s.conn, &result(d.pid, a.pid, None));
    }
    for s in [&b, &d] {
        s.chain
            .handler()
            .render_world_for(s.conn, &result(b.pid, d.pid, Some(Side::Away)));
    }

    // Each record is kept with its player's next community command.
    let mut events = Vec::new();
    for s in [&a, &b, &c, &d] {
        let (_, saved) = send(&mut world, s, "rqid=5,msg=\"CMD_GET_JOINEDCOMMULIST\"");
        assert!(saved
            .iter()
            .any(|e| matches!(e, Event::ProfileDataSaved { key, .. } if key == VERSUS_KEY)));
        events.extend(saved);
    }
    // The joined list's record carries the community's standing.
    let (joined, _) = send(&mut world, &a, "rqid=6,msg=\"CMD_GET_JOINEDCOMMULIST\"");
    let record = &joined.list("clist").unwrap()[0];
    assert_eq!(record.text("commu_division"), Some("DIVISION_5"));
    assert_eq!(record.num("commu_total_rank"), Some(1));
    assert_eq!(record.num("one_free_match_num"), Some(4));
    // 1 VS 1 games are not Inter Community Matches, whose win rate
    // `win_average` is (hundredths of a percent, shown divided by 100).
    assert_eq!(record.num("team_rank_match_num"), Some(0));
    assert_eq!(record.num("win_average"), Some(0));

    let store = through_sqlite(&events);
    let names = |reply: &KvMessage| -> Vec<(String, i64)> {
        reply
            .list("rank_list")
            .unwrap_or_default()
            .iter()
            .map(|r| {
                (
                    r.text("commu_name").unwrap().to_string(),
                    r.num("rank").or(r.num("win_average")).unwrap(),
                )
            })
            .collect()
    };

    // Season Points Total: every owner community, by points.
    let total = ask(
        &store,
        1,
        a.pid,
        "rqid=7,commu_type=\"OWNER_COMMU\",msg=\"CMD_GET_COMMU_TOTALOVERALLRANKING\"",
    );
    assert_eq!(total.text("result"), Some("NOERR"));
    assert_eq!(total.num("rank_list_num"), Some(2));
    assert_eq!(
        names(&total),
        [("Reds".to_string(), 1), ("Blues".to_string(), 2)]
    );
    assert_eq!(
        total.list("rank_list").unwrap()[0].num("total_point"),
        Some(7)
    );
    // One division, paged.
    let overall = ask(
        &store,
        1,
        a.pid,
        "rqid=8,commu_type=\"OWNER_COMMU\",commu_division=\"DIVISION_5\",start_index=1,msg=\"CMD_GET_COMMU_OVERALLRANKING\"",
    );
    assert_eq!(overall.num("total_rank_num"), Some(2));
    assert_eq!(names(&overall), [("Blues".to_string(), 2)]);
    for key in ["rank_up", "rank_down"] {
        assert_eq!(overall.num(key), Some(0), "{key}");
    }
    let empty = ask(
        &store,
        1,
        a.pid,
        "rqid=9,commu_type=\"OWNER_COMMU\",commu_division=\"DIVISION_1\",start_index=0,msg=\"CMD_GET_COMMU_OVERALLRANKING\"",
    );
    assert_eq!(
        empty.num("rank_list_num"),
        Some(0),
        "nobody has the points for division 1"
    );
    // The top 100 board's `win_average` is the Inter Community Match win
    // rate, and none were played: both 0, ordered by 1 VS 1 wins (Reds 2,
    // Blues 1).
    let top = ask(&store, 1, a.pid, "rqid=10,commu_type=\"OWNER_COMMU\",commu_division=\"DIVISION_5\",msg=\"CMD_GET_COMMU_TEAMRANK_TOP100\"");
    assert_eq!(
        names(&top),
        [("Reds".to_string(), 0), ("Blues".to_string(), 0)]
    );
    assert_eq!(top.list("season_info").map(<[KvMessage]>::len), Some(1));
    // Every member of those communities, by evaluation.
    let evaluations =
        ask(&store, 1, a.pid, "rqid=11,commu_type=\"OWNER_COMMU\",commu_division=\"DIVISION_5\",msg=\"CMD_GET_COMMU_PLAYEREVALUATIONRANKING\"");
    assert_eq!(evaluations.num("rank_list_num"), Some(4));
    assert!(evaluations
        .list("rank_list")
        .unwrap()
        .iter()
        .all(|r| r.num("evalution_average") == Some(0)));
    // A home-city board lists no owner community.
    let cities = ask(
        &store,
        1,
        a.pid,
        "rqid=12,commu_type=\"DEFAULT_COMMU\",msg=\"CMD_GET_COMMU_TOTALOVERALLRANKING\"",
    );
    assert_eq!(cities.num("rank_list_num"), Some(0));

    // The community's season result.
    let season = ask(
        &store,
        1,
        a.pid,
        "rqid=13,commu_id=1,season=1,msg=\"CMD_GET_COMMU_TOTALRESULT\"",
    );
    let data = &season.list("commu_data").unwrap()[0];
    assert_eq!(data.text("commu_name"), Some("Reds"));
    assert_eq!(data.num("season_rank"), Some(1));
    assert_eq!(data.num("season_point"), Some(7));
    assert_eq!(data.text("commu_division"), Some("DIVISION_5"));
    let one = &data.list("one_match_stats").unwrap()[0];
    assert_eq!(
        (
            one.num("win_count"),
            one.num("draw_count"),
            one.num("lose_count")
        ),
        (Some(2), Some(1), Some(1))
    );

    // Contributions in the current community: a 7 of 7 points, b none.
    ask(
        &store,
        2,
        b.pid,
        "rqid=14,commu_id=1,msg=\"CMD_SET_CURRENT_COMMU\"",
    );
    let ranking = ask(
        &store,
        2,
        b.pid,
        "rqid=15,start_index=0,msg=\"CMD_GET_COMMU_CONTRIBUTIONRANKING\"",
    );
    assert_eq!(ranking.num("total_rank_num"), Some(2));
    let rows = ranking.list("rank_list").unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| (
                r.num("rank").unwrap(),
                r.num("pid").unwrap(),
                r.num("contribution_rate").unwrap()
            ))
            .collect::<Vec<_>>(),
        [(1, a.pid, 100), (2, b.pid, 0)],
    );
    let mine = ask(
        &store,
        2,
        b.pid,
        "rqid=16,commu_id=1,season=1,msg=\"CMD_GET_COMMU_CONTRIBUTIONRESULT\"",
    );
    let own = &mine.list("contribution_data").unwrap()[0]
        .list("one_match_stats")
        .unwrap()[0];
    assert_eq!(own.num("lose_count"), Some(1));
    let info = ask(&store, 2, b.pid, "rqid=17,msg=\"CMD_GET_MYCOMMUINFO\"");
    assert_eq!(info.num("contribution_rank"), Some(2));
    assert_eq!(
        info.list("commu_info").unwrap()[0].num("commu_total_rank"),
        Some(1)
    );
}
