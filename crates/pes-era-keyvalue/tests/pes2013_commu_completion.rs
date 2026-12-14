//! PES 2013 community Group Completion: Ranking Matches played through a real
//! World, the winners' teams kept from the result each connection is sent,
//! stored through SQLite, and the community's completion answered in the
//! shapes the client's readers take.
//!
//! Its own test binary, because the members of each community and the league
//! teams are remembered process-wide and every World here numbers its first
//! community 1.

use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::pes2013_commu_completion::{load_leagues, won};
use pes_era_keyvalue::pes2013_commu_reads::{answer, Asker};
use pes_era_keyvalue::pes2013_commu_stats::VERSUS_KEY;
use pes_era_keyvalue::player_settings::PlayerSettings;
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::kv::KvMessage;
use pes_proto::Title;
use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::{Effect, Event, MatchEndReason, MatchReport, Message};
use pes_world::ids::{ConnId, LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Period, Profile, QuickMatchCriteria, RelayPolicy, Side};
use pes_world::{Command, LobbyConfig, World};

struct Seat {
    pid: i64,
    conn: ConnId,
    chain: LobbyProfile,
}

fn seat(world: &mut World, settings: &PlayerSettings, pid: i64) -> Seat {
    let conn = ConnId(0x0020_13c0_0000 + pid as u64);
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
    world.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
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

/// A community command through the chain to the World; the reply naming it
/// and the events recorded, with any save the chain asks for applied.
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

/// A Ranking Match (a quick match pairing, which the World ranks) between
/// `home` and `away`, home playing `teams.0`; one goal for `scorer`. The
/// result is rendered for both players' connections.
fn ranking_match(world: &mut World, home: &Seat, away: &Seat, teams: (u16, u16), scorer: Side) {
    world.apply(Command::QuickMatch {
        conn: home.conn,
        criteria: QuickMatchCriteria::default(),
    });
    world.apply(Command::QuickMatch {
        conn: away.conn,
        criteria: QuickMatchCriteria::default(),
    });
    world.apply(Command::AcceptQuickMatch { conn: home.conn });
    world.apply(Command::AcceptQuickMatch { conn: away.conn });
    let at = 1_790_000_000;
    for report in [
        MatchReport::Sides {
            home: Some(ProfileId(home.pid as i32)),
            away: Some(ProfileId(away.pid as i32)),
            extras: Vec::new(),
        },
        MatchReport::Teams {
            home: Some(teams.0),
            away: Some(teams.1),
        },
        MatchReport::Period(Period::FirstHalf),
        MatchReport::Goal { side: scorer },
    ] {
        world.apply(Command::ReportMatch {
            conn: home.conn,
            report,
            at,
        });
    }
    let end = world.apply(Command::ReportMatch {
        conn: home.conn,
        report: MatchReport::Ended {
            reason: MatchEndReason::Normal,
        },
        at,
    });
    let result = end
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Broadcast {
                message: m @ Message::MatchResult { .. },
                ..
            } => Some(m.clone()),
            _ => None,
        })
        .expect("a result");
    let Message::MatchResult { lines, .. } = &result else {
        unreachable!()
    };
    assert_eq!(lines.len(), 2, "a ranked result");
    for s in [home, away] {
        s.chain.handler().render_world_for(s.conn, &result);
    }
    for s in [home, away] {
        world.apply(Command::ReportMatch {
            conn: s.conn,
            report: MatchReport::LeftGame,
            at,
        });
        world.apply(Command::LeaveRoom { conn: s.conn });
    }
}

fn ask(store: &PlayerSettings, s: &Seat, payload: &str) -> KvMessage {
    let none = |_| None;
    let asker = Asker {
        conn: Some(s.conn),
        player: Some(s.pid),
        store,
        city_record: &none,
    };
    answer(&KvMessage::parse_payload(payload), &asker).expect("answered")
}

fn through_sqlite(events: &[Event]) -> PlayerSettings {
    let path = std::env::temp_dir().join(format!("pes-commu-completion-{}.db", std::process::id()));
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
fn a_ranking_match_win_unlocks_its_team_for_the_winners_community() {
    let settings = PlayerSettings::default();
    let mut world = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: Title::Pes2013,
    }]);
    let a = seat(&mut world, &settings, 6201);
    let b = seat(&mut world, &settings, 6202);
    let outsider = seat(&mut world, &settings, 6203);

    // a and b in "Reds"; the outsider in none.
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
    send(&mut world, &a, "rqid=4,msg=\"CMD_GET_JOINEDCOMMULIST\"");

    // a wins with 101 at home; the outsider wins with 303 against b, who
    // played 202; then b wins with 101, which a already unlocked.
    ranking_match(&mut world, &a, &outsider, (101, 202), Side::Home);
    ranking_match(&mut world, &b, &outsider, (202, 303), Side::Away);
    ranking_match(&mut world, &b, &outsider, (101, 404), Side::Home);
    assert_eq!(
        won(&settings, a.pid).keys().copied().collect::<Vec<_>>(),
        [101]
    );
    assert_eq!(
        won(&settings, b.pid).keys().copied().collect::<Vec<_>>(),
        [101],
        "a loss unlocks nothing"
    );
    assert_eq!(
        won(&settings, outsider.pid)
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        [303]
    );

    // Kept with each player's next community command.
    let mut events = Vec::new();
    for s in [&a, &b, &outsider] {
        let (_, saved) = send(&mut world, s, "rqid=5,msg=\"CMD_GET_JOINEDCOMMULIST\"");
        assert!(saved
            .iter()
            .any(|e| matches!(e, Event::ProfileDataSaved { key, .. } if key == VERSUS_KEY)));
        events.extend(saved);
    }
    let store = through_sqlite(&events);
    assert_eq!(won(&store, a.pid), won(&settings, a.pid));

    // The community record counts one team.
    let (joined, _) = send(&mut world, &a, "rqid=6,msg=\"CMD_GET_JOINEDCOMMULIST\"");
    assert_eq!(
        joined.list("clist").unwrap()[0].num("complete_num"),
        Some(1)
    );

    // Each member's contribution: a unlocked it, b did not.
    for (s, want) in [(&a, 1), (&b, 0)] {
        let reply = ask(
            &store,
            s,
            "rqid=7,commu_id=1,season=1,msg=\"CMD_GET_COMMU_CONTRIBUTIONRESULT\"",
        );
        assert_eq!(
            reply.list("contribution_data").unwrap()[0].num("complete_num"),
            Some(want),
            "{}",
            s.pid
        );
    }

    // Group Completion for the current community. A league whose teams are
    // not known is empty, as before; one that is lists every team, the
    // unlocked one with the member who unlocked it.
    ask(
        &store,
        &b,
        "rqid=8,commu_id=1,msg=\"CMD_SET_CURRENT_COMMU\"",
    );
    let unknown = ask(
        &store,
        &b,
        "rqid=9,league_category=\"LIGUE1\",msg=\"CMD_GET_COMMU_TEAMCOMPLETEINFO\"",
    );
    assert_eq!(unknown.num("team_list_num"), Some(0));
    assert_eq!(unknown.text("league_name"), Some("LIGUE1"));
    // The install's team groups as `pes_gamedata::pes2013` reads them, from
    // a synthetic archive: group 7 is the English league (PREMIER), and the
    // Americas category joins groups 2 and 3.
    let mut groups: Vec<Vec<u16>> = (0..23u16).map(|g| vec![1000 + g]).collect();
    groups[7] = vec![101, 202, 303];
    let dir = std::env::temp_dir().join(format!("pes2013-completion-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("img")).unwrap();
    let mut entries = vec![Vec::new(); pes_gamedata::pes2013::GROUP_ENTRY + 1];
    entries[pes_gamedata::pes2013::GROUP_ENTRY] =
        pes_gamedata::esys::wrap(&pes_gamedata::pes2013::fixture::container(&groups));
    std::fs::write(
        dir.join(pes_gamedata::pes2013::DATABASE_IMG),
        pes_gamedata::pes2013::fixture::afs(&entries),
    )
    .unwrap();
    let read = pes_gamedata::pes2013::team_groups(&dir).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        load_leagues(&read),
        15,
        "every category with a group in the base install"
    );
    let americas = ask(
        &store,
        &b,
        "rqid=11,league_category=\"AMERICA\",msg=\"CMD_GET_COMMU_TEAMCOMPLETEINFO\"",
    );
    let ids: Vec<i64> = americas
        .list("team_list")
        .unwrap()
        .iter()
        .filter_map(|r| r.num("team_id"))
        .collect();
    assert_eq!(ids, [1002, 1003]);
    let dlc = ask(
        &store,
        &b,
        "rqid=12,league_category=\"DLC_A\",msg=\"CMD_GET_COMMU_TEAMCOMPLETEINFO\"",
    );
    assert_eq!(
        dlc.num("team_list_num"),
        Some(0),
        "no group in the base install"
    );
    let page = ask(
        &store,
        &b,
        "rqid=10,league_category=\"PREMIER\",msg=\"CMD_GET_COMMU_TEAMCOMPLETEINFO\"",
    );
    assert_eq!(page.text("result"), Some("NOERR"));
    assert_eq!(page.num("league_num"), Some(20));
    assert_eq!(page.num("team_list_num"), Some(3));
    let rows: Vec<(i64, String, i64)> = page
        .list("team_list")
        .unwrap()
        .iter()
        .map(|r| {
            (
                r.num("pid").unwrap(),
                r.text("name").unwrap().to_string(),
                r.num("team_id").unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (a.pid, "p6201".to_string(), 101),
            (0, String::new(), 202),
            (0, String::new(), 303)
        ],
        "the outsider's 303 is not the community's"
    );

    // The rate in hundredths of a percent: one of the 18 known teams.
    let total = ask(
        &store,
        &b,
        "rqid=13,commu_id=1,season=1,msg=\"CMD_GET_COMMU_TOTALRESULT\"",
    );
    assert_eq!(
        total.list("commu_data").unwrap()[0].num("team_complete_rate"),
        Some(10_000 / 18)
    );
}
