//! Two PES 2021 clients searching are paired by the World and each is told.
//!
//! The pieces are tested alone elsewhere; this runs them together through a
//! real World, which is the only thing that can push to the second connection.

use pes_era_keyvalue::account::AccountStore;
use pes_era_keyvalue::pes2021_world::Pes2021World;
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::KvMessage;
use pes_world::command::{Effect, Message};
use pes_world::ids::LobbyId;
use pes_world::{ConnId, LobbyConfig, World};

fn request(command: &str, pid: Option<i64>) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(pes_era_keyvalue::envelope::MSG, command)
        .set_num(pes_era_keyvalue::envelope::RQID, 1);
    if let Some(pid) = pid {
        if command == "CMD_LOGIN" {
            // The connection's own id, as `player` filed the name under it.
            m.set_text("username", &format!("{pid:x}"));
        } else {
            m.set_num("pid", pid);
        }
    }
    m
}

/// A Steam id whose low 32 bits, the client's `pid`, are `pid`.
fn steam_id(pid: i64) -> u64 {
    0x0110_0001_0000_0000 | pid as u64
}

fn player(name: &str, pid: &str, title: pes_proto::Title) -> Pes2021World {
    let accounts = AccountStore::default();
    // `create` files the name under whichever platform id is remembered at
    // the time it is called, so the id has to be known first or the name is
    // filed under "no id" and `CMD_LOGIN`'s own id never finds it.
    accounts.remember_steam_id(pid);
    accounts.create(name);
    Pes2021World::new(title, accounts)
}

#[test]
fn two_searching_clients_are_both_sent_the_pairing() {
    let mut world = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Lobby 1".into(),
        capacity: 100,
        max_rooms: 40,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes2021,
    }]);
    // One store, as in the server, and each connection's player known only
    // from its own login: `CMD_SET_CURRENTPLAYER` names a slot, not a player
    // (observed), and the store's Steam id is whoever authenticated last.
    let store = AccountStore::default();
    store.create("one");
    let clients = [
        (
            ConnId(1),
            Pes2021World::new(pes_proto::Title::Pes2021, store.clone()),
            111,
        ),
        (
            ConnId(2),
            Pes2021World::new(pes_proto::Title::Pes2021, store.clone()),
            222,
        ),
    ];
    for (_, _, pid) in &clients {
        store.remember_steam_id(&steam_id(*pid).to_string());
    }
    let mut last = None;
    for (conn, link, pid) in &clients {
        world.apply(pes_world::Command::Connected {
            conn: *conn,
            title: pes_proto::Title::Pes2021,
        });
        let mut login = request("CMD_LOGIN", None);
        login.set_text("username", &format!("{:x}", steam_id(*pid)));
        let mut select = request("CMD_SET_CURRENTPLAYER", None);
        select.set_num("player_id", 1);
        for (command, message) in [
            ("CMD_LOGIN", login),
            ("CMD_SET_CURRENTPLAYER", select),
            (
                "CMD_START_MATCHING",
                request("CMD_START_MATCHING", Some(*pid)),
            ),
        ] {
            let effect = link.world_side_effect(*conn, &message).expect(command);
            last = Some(world.apply(effect));
        }
    }
    let outcome = last.expect("the second search happened");
    for (conn, link, _) in &clients {
        let paired: Vec<&Message> = outcome
            .effects
            .iter()
            .filter_map(|e| match e {
                Effect::Send { conn: c, message } if c == conn => Some(message),
                Effect::Broadcast { conns, message } if conns.contains(conn) => Some(message),
                _ => None,
            })
            .filter(|m| matches!(m, Message::QuickMatchPaired { .. }))
            .collect();
        assert_eq!(
            paired.len(),
            1,
            "{conn:?} was not told it was paired: {:?}",
            outcome.effects
        );
        let rendered = link.render_world_for(*conn, paired[0]);
        assert_eq!(rendered.len(), 1);
        assert_eq!(rendered[0].command(), Some("CMD_WATCH_MATCHING"));
        let members = rendered[0].list("member").expect("members");
        let pids: Vec<_> = members.iter().filter_map(|m| m.num("pid")).collect();
        assert_eq!(
            pids,
            vec![111, 222],
            "the first to search is listed first and owns the session"
        );
    }
}

/// A failed attempt ends with CMD_LEAVE_ROOM and the client searches again at
/// once (observed). The second search must not be refused as already searching.
#[test]
fn a_client_that_leaves_after_a_failed_attempt_can_search_again() {
    let mut world = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Lobby 1".into(),
        capacity: 100,
        max_rooms: 40,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes2021,
    }]);
    let clients = [
        (
            ConnId(1),
            player("one", "111", pes_proto::Title::Pes2021),
            111,
        ),
        (
            ConnId(2),
            player("two", "222", pes_proto::Title::Pes2021),
            222,
        ),
    ];
    for (conn, link, pid) in &clients {
        world.apply(pes_world::Command::Connected {
            conn: *conn,
            title: pes_proto::Title::Pes2021,
        });
        for (command, with_pid) in [
            ("CMD_LOGIN", Some(*pid)),
            ("CMD_SET_CURRENTPLAYER", None),
            ("CMD_START_MATCHING", Some(*pid)),
        ] {
            world.apply(
                link.world_side_effect(*conn, &request(command, with_pid))
                    .expect(command),
            );
        }
    }
    let (conn, link, pid) = &clients[0];
    world.apply(
        link.world_side_effect(*conn, &request("CMD_LEAVE_ROOM", None))
            .expect("leave"),
    );
    let again = world.apply(
        link.world_side_effect(*conn, &request("CMD_START_MATCHING", Some(*pid)))
            .expect("search"),
    );
    let refused = again.effects.iter().any(|e| {
        matches!(
            e,
            Effect::Send {
                message: Message::Rejected { .. },
                ..
            }
        )
    });
    assert!(
        !refused,
        "the second search was refused: {:?}",
        again.effects
    );
}

/// Two clients on one server, one shared account store: each connection is the
/// player its own `CMD_LOGIN` names, not whoever authenticated over HTTP last.
#[test]
fn two_clients_on_one_store_are_two_players() {
    use pes_era_keyvalue::account::AccountHandler;
    use pes_era_keyvalue::context::Context;

    let store = AccountStore::default();
    let login = |steam_id: u64| {
        let mut m = request("CMD_LOGIN", None);
        m.set_text("username", &format!("{steam_id:x}"));
        m
    };
    let named = |command: &str, name: &str| {
        let mut m = request(command, None);
        m.set_text("name", name);
        m.set_text("svrtype", Context::Account.svrtype());
        m
    };
    let (alice, bob) = (76561198000000001u64, 76561198000000002u64);
    // The HTTP side last saw bob, which must not decide who alice is.
    store.remember_steam_id(&bob.to_string());

    for (id, name) in [(alice, "alice"), (bob, "bob")] {
        let handler =
            AccountHandler::for_title(pes_proto::Title::Pes2021).with_store(store.clone());
        handler.answer(&login(id)).expect("login answered");
        handler
            .answer(&named("CMD_CREATE_PLAYER", name))
            .expect("created");
    }
    for (id, name) in [(alice, "alice"), (bob, "bob")] {
        let handler =
            AccountHandler::for_title(pes_proto::Title::Pes2021).with_store(store.clone());
        handler.answer(&login(id)).expect("login answered");
        let data = handler
            .answer(&request("CMD_GET_PLAYER_DATA", None))
            .expect("player data");
        assert_eq!(data.text("has_data"), Some("YES"), "{name}");
        let record = data.record("pname").expect("pname");
        assert_eq!(record.text("name"), Some(name));

        let link = Pes2021World::new(pes_proto::Title::Pes2021, store.clone());
        match link.world_side_effect(ConnId(id), &login(id)) {
            Some(pes_world::Command::Authenticated {
                account, profiles, ..
            }) => {
                assert_eq!(account.display_name.as_str(), name);
                assert_eq!(i64::from(profiles[0].id.0), (id & 0xffff_ffff) as i64);
            }
            other => panic!("{other:?}"),
        }
    }
}

fn messages_to(outcome: &pes_world::Outcome, conn: ConnId) -> Vec<Message> {
    outcome
        .effects
        .iter()
        .filter_map(|e| match e {
            Effect::Send { conn: c, message } if *c == conn => Some(message.clone()),
            Effect::Broadcast { conns, message } if conns.contains(&conn) => Some(message.clone()),
            _ => None,
        })
        .collect()
}

/// From the pairing to the verdict: one match id for both players, exactly one
/// uploader, the sync notice relayed, and the verdict only once both reported.
#[test]
fn paired_clients_share_a_match_and_are_told_the_verdict_together() {
    let mut world = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Lobby 1".into(),
        capacity: 100,
        max_rooms: 40,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes2021,
    }]);
    let clients = [
        (
            ConnId(31),
            player("one", "311", pes_proto::Title::Pes2021),
            311i64,
        ),
        (
            ConnId(32),
            player("two", "322", pes_proto::Title::Pes2021),
            322,
        ),
    ];
    let mut paired = None;
    for (conn, link, pid) in &clients {
        world.apply(pes_world::Command::Connected {
            conn: *conn,
            title: pes_proto::Title::Pes2021,
        });
        for (command, with_pid) in [
            ("CMD_LOGIN", Some(*pid)),
            ("CMD_SET_CURRENTPLAYER", None),
            ("CMD_START_MATCHING", Some(*pid)),
        ] {
            let out = world.apply(
                link.world_side_effect(*conn, &request(command, with_pid))
                    .expect(command),
            );
            if command == "CMD_START_MATCHING" {
                paired = Some(out);
            }
        }
    }
    let paired = paired.expect("searched");
    let mut ids = Vec::new();
    let mut uploads = 0;
    for (conn, link, _) in &clients {
        let message = messages_to(&paired, *conn)
            .into_iter()
            .find(|m| matches!(m, Message::QuickMatchPaired { .. }))
            .expect("paired");
        link.render_world_for(*conn, &message);
        let reply = link
            .answer(&request("CMD_GET_MATCHID", None))
            .expect("the link answers the match id");
        ids.push(reply.text("match_id").expect("match_id").to_string());
        uploads += (reply.text("upload") == Some("YES")) as usize;
    }
    assert_eq!(ids[0], ids[1], "one match, one id");
    assert_eq!(uploads, 1, "exactly one player uploads");

    // The sync notice reaches the player it names.
    let (a, link_a, _) = &clients[0];
    let (b, link_b, pid_b) = &clients[1];
    let mut notice = request("CMD_SEND_SYNC_NOTICE", None);
    notice.set_array("pid_list", vec![pes_proto::kv::KvValue::Number(*pid_b)]);
    notice.set_text("data", &format!("{pid_b},"));
    let out = world.apply(link_a.world_side_effect(*a, &notice).expect("notice"));
    let to_b = messages_to(&out, *b);
    assert!(
        matches!(to_b.first(), Some(Message::NoticeReceived { .. })),
        "{to_b:?}"
    );
    assert_eq!(
        link_b.render_world_for(*b, &to_b[0])[0].command(),
        Some("CMD_WATCH_SYNC_NOTICE")
    );

    // No verdict until both have reported; then both hear NOERR.
    let mut report = request("CMD_SET_GAMERELAY_CHECK_RES", None);
    report.set_text("error_code", "NOERR");
    let first = world.apply(link_a.world_side_effect(*a, &report).expect("report"));
    assert!(
        first.effects.is_empty(),
        "a verdict before both reported: {:?}",
        first.effects
    );
    let second = world.apply(link_b.world_side_effect(*b, &report).expect("report"));
    for (conn, link, _) in &clients {
        let verdict = messages_to(&second, *conn);
        assert_eq!(verdict, vec![Message::MatchCheckVerdict { ok: true }]);
        let rendered = link.render_world_for(*conn, &verdict[0]);
        assert_eq!(rendered[0].command(), Some("CMD_WATCH_GAMERELAY_CHECK_RES"));
        assert_eq!(rendered[0].text("error_code"), Some("NOERR"));
    }

    // Both accept with an empty error code and sit down; the reports then
    // reach the World, which scores the match and tells both at full time.
    let mut accepted = request("CMD_SEND_MATCHING_RESULT", None);
    accepted.set_text("error_code", "");
    for (conn, link, _) in &clients {
        world.apply(link.world_side_effect(*conn, &accepted).expect("accepted"));
    }
    let entry = |pid: i64, side: &str| {
        let mut e = KvMessage::new();
        e.set_num("pid", pid)
            .set_text("side", side)
            .set_text("sideLeader", "NO");
        e
    };
    let mut env = request("CMD_SET_GAMEMEMBERENV", None);
    env.set_list("envlist", vec![entry(311, "HOME"), entry(322, "AWAY")]);
    let mut first_half = request("CMD_CHANGE_GAMEPHASE", None);
    first_half.set_text("phase", "1ST");
    let mut goal = request("CMD_ADD_SCORE", None);
    goal.set_text("goal_side", "AWAY");
    let mut end = request("CMD_CHANGE_GAMEPHASE", None);
    end.set_text("phase", "END");
    let mut last = None;
    for message in [env, first_half, goal, end] {
        let command = link_a.world_side_effect(*a, &message).expect("a report");
        let out = world.apply(command);
        assert!(
            !out.effects.iter().any(|e| matches!(
                e,
                Effect::Send {
                    message: Message::Rejected { .. },
                    ..
                }
            )),
            "{:?}",
            out.effects
        );
        last = Some(out);
    }
    let last = last.unwrap();
    for (conn, link, _) in &clients {
        let result = messages_to(&last, *conn);
        let pushed = link.render_world_for(*conn, &result[0]);
        assert_eq!(pushed[0].command(), Some("CMD_WATCH_GAMEADDPOINT"));
        assert_eq!(pushed[0].text("winner_side"), Some("WINNER_AWAY"));
        let pids: Vec<_> = pushed[0]
            .list("player_list")
            .unwrap()
            .iter()
            .filter_map(|p| p.num("pid"))
            .collect();
        assert_eq!(pids, vec![311, 322]);
        // Both ratings moved by the World's rule, where the decoder reads them.
        let ratings: Vec<_> = pushed[0]
            .list("player_list")
            .unwrap()
            .iter()
            .map(|p| (p.num("oldrating"), p.num("rating")))
            .collect();
        assert_eq!(
            ratings,
            vec![(Some(500), Some(484)), (Some(500), Some(516))]
        );
        assert!(
            matches!(
                result.as_slice(),
                [Message::MatchResult {
                    winner: Some(pes_world::model::Side::Away),
                    ..
                }]
            ),
            "{conn:?}: {result:?}"
        );
    }

    // Leaving the seat afterwards lets each search again.
    for (conn, link, pid) in &clients {
        world.apply(
            link.world_side_effect(*conn, &request("CMD_LEAVE_ROOM", None))
                .expect("leave"),
        );
        let again = world.apply(
            link.world_side_effect(*conn, &request("CMD_START_MATCHING", Some(*pid)))
                .expect("search"),
        );
        assert!(
            !again.effects.iter().any(|e| matches!(
                e,
                Effect::Send {
                    message: Message::Rejected { .. },
                    ..
                }
            )),
            "{conn:?}: {:?}",
            again.effects
        );
    }
}

/// A match played to full time is recorded by the World and read back through
/// the whole PES 2021 chain: the results list, and the statistics on each
/// player's card, each reply carrying the requester's own request number.
#[test]
fn a_played_match_is_listed_and_counted_for_both_players() {
    use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
    use pes_runtime::parked::Parked;
    use pes_world::command::Event;

    let mut world = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Lobby 1".into(),
        capacity: 100,
        max_rooms: 40,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes2021,
    }]);
    let clients = [
        (
            ConnId(41),
            player("one", "411", pes_proto::Title::Pes2021),
            411i64,
        ),
        (
            ConnId(42),
            player("two", "422", pes_proto::Title::Pes2021),
            422,
        ),
    ];
    for (conn, link, pid) in &clients {
        world.apply(pes_world::Command::Connected {
            conn: *conn,
            title: pes_proto::Title::Pes2021,
        });
        for (command, with_pid) in [
            ("CMD_LOGIN", Some(*pid)),
            ("CMD_SET_CURRENTPLAYER", None),
            ("CMD_START_MATCHING", Some(*pid)),
        ] {
            world.apply(
                link.world_side_effect(*conn, &request(command, with_pid))
                    .expect(command),
            );
        }
    }
    let mut accepted = request("CMD_SEND_MATCHING_RESULT", None);
    accepted.set_text("error_code", "");
    for (conn, link, _) in &clients {
        world.apply(link.world_side_effect(*conn, &accepted).expect("accepted"));
    }
    let (a, link_a, _) = &clients[0];
    let (b, link_b, _) = &clients[1];
    let entry = |pid: i64, side: &str| {
        let mut e = KvMessage::new();
        e.set_num("pid", pid)
            .set_text("side", side)
            .set_text("sideLeader", "NO");
        e
    };
    let mut env = request("CMD_SET_GAMEMEMBERENV", None);
    env.set_list("envlist", vec![entry(411, "HOME"), entry(422, "AWAY")]);
    let phase = |p: &str| {
        let mut m = request("CMD_CHANGE_GAMEPHASE", None);
        m.set_text("phase", p);
        m
    };
    let mut goal = request("CMD_ADD_SCORE", None);
    goal.set_text("goal_side", "HOME");
    let mut events = Vec::new();
    for message in [
        env,
        phase("1ST"),
        goal.clone(),
        phase("2ND"),
        goal,
        phase("END"),
    ] {
        events.extend(
            world
                .apply(link_a.world_side_effect(*a, &message).expect("a report"))
                .events,
        );
    }
    let match_id = match events.as_slice() {
        [Event::MatchCompleted {
            match_id,
            score: (2, 0),
            record: Some(r),
            ..
        }] => {
            assert_eq!(
                (r.home.profile.0, r.away.profile.0, r.winner),
                (411, 422, Some(pes_world::model::Side::Home))
            );
            *match_id
        }
        other => panic!("one recorded match, 2-0: {other:?}"),
    };

    // Full time is followed by each client's own account of the match, which
    // brings the team ids the pre-match report never gave here.
    let mut result = request("CMD_SEND_GAME_RESULT", Some(422));
    result
        .set_num("home_team_id", 174)
        .set_num("away_team_id", 175)
        .set_num("home_score", 2)
        .set_num("away_score", 0);
    let teams = world.apply(
        link_b
            .world_side_effect(*b, &result)
            .expect("the result is kept"),
    );
    assert_eq!(
        teams.events,
        vec![Event::MatchTeamsRecorded {
            match_id,
            home: Some(174),
            away: Some(175)
        }]
    );

    // The results list, as the client asks for it, through the whole chain.
    let chain = profile(pes_proto::Title::Pes2021, &Pes2021Config::default());
    let handler = chain.handler();
    let mut ask = request("CMD_GET_GAMERESULTS", Some(422));
    ask.set_text("game_res_type", "RANK");
    let command = handler
        .world_command(*b, &ask)
        .expect("routed to the World");
    let out = world.apply(command);
    let reply = messages_to(&out, *b);
    let rendered = handler.render_world_for(*b, &reply[0]);
    assert_eq!(rendered.len(), 1, "one reply: {rendered:?}");
    let list = &rendered[0];
    assert_eq!(list.command(), Some("CMD_GET_GAMERESULTS"));
    assert_eq!(list.num("rlist_num"), Some(1));
    let row = &list.list("rlist").unwrap()[0];
    let score = row.list("score").unwrap();
    assert_eq!(
        (
            score[0].num("score_1st"),
            score[0].num("score_2nd"),
            score[1].num("score_1st")
        ),
        (Some(1), Some(1), Some(0))
    );
    assert_eq!(
        row.array("team")
            .unwrap()
            .iter()
            .filter_map(|v| v.as_i64())
            .collect::<Vec<_>>(),
        vec![174, 175]
    );
    assert_eq!(row.text("gameend_reason"), Some("NORMAL_END"));
    let mut parked = Parked::new();
    parked.park("CMD_GET_GAMERESULTS", 77);
    assert_eq!(handler.correlation(&parked, &reply[0]), 77);

    // A results type this server has no matches of is not claimed.
    ask.set_text("game_res_type", "MYCLUB");
    assert!(handler.world_command(*b, &ask).is_none());

    // Each player's card carries the match, and the rating it moved.
    for (conn, pid, won, lost, rating) in [(*a, 411, 1, 0, 516), (*b, 422, 0, 1, 484)] {
        let info = request("CMD_GET_PLAYERINFO", Some(pid));
        let out = world.apply(handler.world_command(conn, &info).expect("routed"));
        let card = handler.render_world_for(conn, &messages_to(&out, conn)[0]);
        let stats = card[0].record("rankmatch_stats").expect("rankmatch_stats");
        assert_eq!(
            (
                stats.num("match_num"),
                stats.num("win_num"),
                stats.num("lose_num")
            ),
            (Some(1), Some(won), Some(lost))
        );
        assert_eq!(stats.num("rating"), Some(rating));
    }

    // And each player's Online Division: the start division, one match into
    // the season, with that match listed.
    let start = pes_world::standings::DivisionRules::default().start_division;
    for (conn, pid, points, enemy_side) in [(*a, 411, 3, "AWAY"), (*b, 422, 0, "HOME")] {
        let ask = request("CMD_GET_DIVISION_INFO", Some(pid));
        let out = world.apply(handler.world_command(conn, &ask).expect("routed"));
        let reply = handler.render_world_for(conn, &messages_to(&out, conn)[0]);
        assert_eq!(reply[0].command(), Some("CMD_GET_DIVISION_INFO"));
        let info = reply[0].record("division_info").expect("division_info");
        assert_eq!(info.text("division"), Some(format!("D{start}").as_str()));
        let history = info.list("match_history_list").expect("the season's match");
        assert_eq!(
            (
                history[0].num("division_point"),
                history[0].num("home_score"),
                history[0].text("enemy_side")
            ),
            (Some(points), Some(2), Some(enemy_side))
        );
        let points_ask = request("CMD_GET_DIVISION_POINT_INFO", Some(pid));
        let out = world.apply(handler.world_command(conn, &points_ask).expect("routed"));
        let reply = handler.render_world_for(conn, &messages_to(&out, conn)[0]);
        let entry = &reply[0].list("division_list").expect("division_list")[0];
        assert_eq!(entry.num("point"), Some(points));
    }
}

/// The same run as [`a_played_match_is_listed_and_counted_for_both_players`],
/// for PES 2017: pairing, a played match, the results list in its own flat
/// shape (`crate::match_records::game_results_2017`), and the card each
/// title already shares (`crate::playerinfo::write_player_info_2017`).
#[test]
fn a_played_2017_match_is_listed_and_counted_for_both_players() {
    use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
    use pes_world::command::Event;

    let title = pes_proto::Title::Pes2017;
    let mut world = World::new([
        LobbyConfig {
            id: LobbyId(1),
            name: "Lobby 1".into(),
            capacity: 100,
            max_rooms: 40,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title,
        },
        LobbyConfig {
            id: LobbyId(2),
            name: "Lobby 2".into(),
            capacity: 100,
            max_rooms: 40,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: pes_proto::Title::Pes2019,
        },
    ]);
    // The pid a PES 2017 client names itself by is its per-title id, not the
    // low bits of its Steam id.
    let (p1, p2) = (
        pes_era_keyvalue::account::title_pid(title, "511").unwrap(),
        pes_era_keyvalue::account::title_pid(title, "522").unwrap(),
    );
    let clients = [
        (ConnId(51), player("one", "511", title), p1),
        (ConnId(52), player("two", "522", title), p2),
    ];
    for (conn, link, pid) in &clients {
        world.apply(pes_world::Command::Connected { conn: *conn, title });
        // The login names the platform id the player was filed under, not
        // the per-title pid the client names itself by afterwards.
        let platform = if conn.0 == 51 { 511 } else { 522 };
        for (command, with_pid) in [
            ("CMD_LOGIN", Some(platform)),
            ("CMD_SET_CURRENTPLAYER", None),
            ("CMD_START_MATCHING", Some(*pid)),
        ] {
            world.apply(
                link.world_side_effect(*conn, &request(command, with_pid))
                    .expect(command),
            );
        }
    }
    let mut accepted = request("CMD_SEND_MATCHING_RESULT", None);
    accepted.set_text("error_code", "");
    for (conn, link, _) in &clients {
        world.apply(link.world_side_effect(*conn, &accepted).expect("accepted"));
    }
    let (a, link_a, _) = &clients[0];
    let (b, link_b, _) = &clients[1];
    let entry = |pid: i64, side: &str| {
        let mut e = KvMessage::new();
        e.set_num("pid", pid)
            .set_text("side", side)
            .set_text("sideLeader", "NO");
        e
    };
    let mut env = request("CMD_SET_GAMEMEMBERENV", None);
    env.set_list("envlist", vec![entry(p1, "HOME"), entry(p2, "AWAY")]);
    let phase = |p: &str| {
        let mut m = request("CMD_CHANGE_GAMEPHASE", None);
        m.set_text("phase", p);
        m
    };
    let mut goal = request("CMD_ADD_SCORE", None);
    goal.set_text("goal_side", "HOME");
    let mut events = Vec::new();
    for message in [
        env,
        phase("1ST"),
        goal.clone(),
        phase("2ND"),
        goal,
        phase("END"),
    ] {
        events.extend(
            world
                .apply(link_a.world_side_effect(*a, &message).expect("a report"))
                .events,
        );
    }
    let match_id = match events.as_slice() {
        [Event::MatchCompleted {
            match_id,
            score: (2, 0),
            record: Some(r),
            ..
        }] => {
            assert_eq!(
                (r.home.profile.0, r.away.profile.0, r.winner),
                (p1 as i32, p2 as i32, Some(pes_world::model::Side::Home))
            );
            *match_id
        }
        other => panic!("one recorded match, 2-0: {other:?}"),
    };

    let mut result = request("CMD_SEND_GAME_RESULT", Some(p2));
    result
        .set_num("home_team_id", 174)
        .set_num("away_team_id", 175)
        .set_num("home_score", 2)
        .set_num("away_score", 0);
    let teams = world.apply(
        link_b
            .world_side_effect(*b, &result)
            .expect("the result is kept"),
    );
    assert_eq!(
        teams.events,
        vec![Event::MatchTeamsRecorded {
            match_id,
            home: Some(174),
            away: Some(175)
        }]
    );

    // The results list, in PES 2017's own flat shape: a `player` entry with
    // `name` and `side` directly on it, no `pname` record and no `rating`.
    let chain = profile(title, &Pes2021Config::default());
    let handler = chain.handler();
    let mut ask = request("CMD_GET_GAMERESULTS", Some(p2));
    ask.set_text("game_res_type", "RANK");
    let command = handler
        .world_command(*b, &ask)
        .expect("routed to the World");
    let out = world.apply(command);
    let reply = messages_to(&out, *b);
    let rendered = handler.render_world_for(*b, &reply[0]);
    assert_eq!(rendered.len(), 1, "one reply: {rendered:?}");
    let list = &rendered[0];
    assert_eq!(list.command(), Some("CMD_GET_GAMERESULTS"));
    assert_eq!(list.num("rlist_num"), Some(1));
    let row = &list.list("rlist").unwrap()[0];
    let score = row.list("score").unwrap();
    assert_eq!(
        (
            score[0].num("score_1st"),
            score[0].num("score_2nd"),
            score[1].num("score_1st")
        ),
        (Some(1), Some(1), Some(0))
    );
    assert_eq!(
        row.array("team")
            .unwrap()
            .iter()
            .filter_map(|v| v.as_i64())
            .collect::<Vec<_>>(),
        vec![174, 175]
    );
    assert_eq!(row.text("gameend_reason"), Some("NORMAL_END"));
    let away = row
        .list("player")
        .unwrap()
        .iter()
        .find(|p| p.num("pid") == Some(p2))
        .expect("away player");
    assert_eq!(away.text("side"), Some("AWAY"));
    assert_eq!(away.text("name"), Some("two"));
    assert!(
        away.record("pname").is_none(),
        "PES 2017 has no pname record"
    );

    // Each player's card, in the nested shape PES 2017 already has for
    // `CMD_GET_PLAYERINFO`, carries the match too.
    for (conn, pid, won, lost, rating) in [(*a, p1, 1, 0, 516), (*b, p2, 0, 1, 484)] {
        let info = request("CMD_GET_PLAYERINFO", Some(pid));
        let out = world.apply(handler.world_command(conn, &info).expect("routed"));
        let card = handler.render_world_for(conn, &messages_to(&out, conn)[0]);
        let stats = card[0].record("rankmatch_stats").expect("rankmatch_stats");
        assert_eq!(
            (
                stats.num("match_num"),
                stats.num("win_num"),
                stats.num("lose_num")
            ),
            (Some(1), Some(won), Some(lost))
        );
        assert_eq!(stats.num("rating"), Some(rating));
    }

    // The Online Division, with the player named plainly as PES 2017 reads.
    let ask = request("CMD_GET_DIVISION_INFO", Some(p1));
    let out = world.apply(handler.world_command(*a, &ask).expect("routed"));
    let reply = handler.render_world_for(*a, &messages_to(&out, *a)[0]);
    assert_eq!(reply[0].text("name"), Some("one"));
    let info = reply[0].record("division_info").expect("division_info");
    let record = info.record("match_record").expect("match_record");
    assert_eq!(
        (record.num("win_count"), record.num("rating")),
        (Some(1), Some(516))
    );

    // The same Steam account on PES 2019 is another player: it starts with no
    // wins and the starting rating, and the PES 2017 record is untouched.
    let other_title = pes_proto::Title::Pes2019;
    let other = ConnId(53);
    let other_link = player("one", "511", other_title);
    world.apply(pes_world::Command::Connected {
        conn: other,
        title: other_title,
    });
    for command in ["CMD_LOGIN", "CMD_SET_CURRENTPLAYER"] {
        world.apply(
            other_link
                .world_side_effect(
                    other,
                    &request(command, (command == "CMD_LOGIN").then_some(511)),
                )
                .expect(command),
        );
    }
    let other_pid = pes_era_keyvalue::account::title_pid(other_title, "511").unwrap();
    assert_ne!(other_pid, p1, "one Steam id, two titles, two player ids");
    let chain = profile(other_title, &Pes2021Config::default());
    let handler = chain.handler();
    let ask = request("CMD_GET_DIVISION_INFO", Some(other_pid));
    let out = world.apply(handler.world_command(other, &ask).expect("routed"));
    let reply = handler.render_world_for(other, &messages_to(&out, other)[0]);
    let record = reply[0]
        .record("division_info")
        .and_then(|info| info.record("match_record").cloned());
    assert_eq!(
        record
            .as_ref()
            .and_then(|r| r.num("win_count"))
            .unwrap_or(0),
        0,
        "the PES 2017 win must not show on PES 2019: {reply:?}"
    );
    assert_ne!(record.and_then(|r| r.num("rating")), Some(516));
}

/// PES 2021 keeps the id every record written before the titles were
/// separated is stored under: the low 32 bits of the Steam id.
#[test]
fn pes2021_keeps_the_low_bits_and_the_others_do_not() {
    use pes_era_keyvalue::account::{title_pid, KEY_VALUE_2017_TITLES};
    let steam = "76561198101724527";
    assert_eq!(title_pid(pes_proto::Title::Pes2021, steam), Some(141458799));
    let ids: std::collections::HashSet<i64> = KEY_VALUE_2017_TITLES
        .iter()
        .map(|t| title_pid(*t, steam).unwrap())
        .collect();
    assert_eq!(ids.len(), KEY_VALUE_2017_TITLES.len(), "one id per title");
}

/// A player whose own log holds a code still sits down: the client goes on to
/// the match on the server's NOERR verdict alone.
#[test]
fn a_matching_result_with_a_logged_code_still_takes_the_seat() {
    let link = player("one", "111", pes_proto::Title::Pes2021);
    let mut result = request("CMD_SEND_MATCHING_RESULT", None);
    result.set_text("error_code", "MXNV_0013");
    assert!(matches!(
        link.world_side_effect(ConnId(1), &result),
        Some(pes_world::Command::AcceptQuickMatch { .. })
    ));
}

/// PES 2015 pairs through the connection check and never sends
/// `CMD_SEND_MATCHING_RESULT` (OBSERVED, 2026-10-24). Its full-time reports
/// must still close the match out and reach both players as
/// `CMD_WATCH_GAMEADDPOINT`; seated by nothing, they were refused and the
/// clients abandoned the match.
#[test]
fn two_pes_2015_quick_match_clients_are_both_sent_the_result_at_end() {
    quick_match_clients_are_both_sent_the_result_at_end(pes_proto::Title::Pes2015);
}

/// PES 2014 ends its pairing with the same connection check and sends no
/// `CMD_SEND_MATCHING_RESULT` either (OBSERVED, 2026-10-23 and its schema), so
/// its Ranking Match reports needed the same seat to be counted.
#[test]
fn two_pes_2014_ranking_match_clients_are_both_sent_the_result_at_end() {
    quick_match_clients_are_both_sent_the_result_at_end(pes_proto::Title::Pes2014);
}

fn quick_match_clients_are_both_sent_the_result_at_end(wire: pes_proto::Title) {
    let chain = wire.chain_title();
    let mut world = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Lobby 1".into(),
        capacity: 100,
        max_rooms: 40,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: wire,
    }]);
    let (p1, p2) = (
        pes_era_keyvalue::account::title_pid(wire, "811").unwrap(),
        pes_era_keyvalue::account::title_pid(wire, "822").unwrap(),
    );
    let clients = [
        (ConnId(81), player("one", "811", chain).for_wire(wire), p1),
        (ConnId(82), player("two", "822", chain).for_wire(wire), p2),
    ];
    for (conn, link, pid) in &clients {
        world.apply(pes_world::Command::Connected {
            conn: *conn,
            title: wire,
        });
        for (command, with_pid) in [
            ("CMD_LOGIN", Some(*pid)),
            ("CMD_SET_CURRENTPLAYER", None),
            ("CMD_START_MATCHING", Some(*pid)),
        ] {
            world.apply(
                link.world_side_effect(*conn, &request(command, with_pid))
                    .expect(command),
            );
        }
    }
    let mut check = request("CMD_SEND_MATCHING_CHECK_RES", None);
    check.set_text("is_passed", "YES");
    for (conn, link, _) in &clients {
        world.apply(link.world_side_effect(*conn, &check).expect("check"));
    }
    let entry = |pid: i64, side: &str| {
        let mut e = KvMessage::new();
        e.set_num("pid", pid)
            .set_text("side", side)
            .set_text("sideLeader", "NO");
        e
    };
    let mut env = request("CMD_SET_GAMEMEMBERENV", None);
    env.set_list("envlist", vec![entry(p1, "HOME"), entry(p2, "AWAY")]);
    let phase = |p: &str| {
        let mut m = request("CMD_CHANGE_GAMEPHASE", None);
        m.set_text("phase", p);
        m
    };
    let (a, link_a, _) = &clients[0];
    let (b, link_b, _) = &clients[1];
    for message in [env, phase("1ST")] {
        world.apply(link_a.world_side_effect(*a, &message).expect("a report"));
    }
    // Each client reports END; the first closes the match out for both.
    let first = world.apply(link_a.world_side_effect(*a, &phase("END")).expect("end"));
    for (conn, link, _) in &clients {
        let result = messages_to(&first, *conn);
        assert!(
            matches!(result.as_slice(), [Message::MatchResult { .. }]),
            "{conn:?}: {result:?}"
        );
        let pushed = link.render_world_for(*conn, &result[0]);
        assert!(
            pushed
                .iter()
                .any(|m| m.command() == Some("CMD_WATCH_GAMEADDPOINT")),
            "{conn:?}: {pushed:?}"
        );
    }
    // The second END finds the result already sent and changes nothing.
    let second = world.apply(link_b.world_side_effect(*b, &phase("END")).expect("end"));
    assert!(messages_to(&second, *a).is_empty());
}

/// One Steam account is a separate profile on PES 2015 and on PES 2016, each
/// tagged for its own title, so each title's boards list its own players. Both
/// titles share PES 2017's handlers, and keyed on that chain title they shared
/// one profile and so one board (OBSERVED 2026-10-24, PES 2016 board empty for
/// players first seen on PES 2015).
#[test]
fn the_same_steam_account_is_one_profile_per_wire_title() {
    use pes_proto::Title::{Pes2015, Pes2016};
    let mut tagged = std::collections::HashMap::new();
    for (i, wire) in [Pes2015, Pes2016].into_iter().enumerate() {
        let mut world = World::new([LobbyConfig {
            id: LobbyId(1),
            name: "Lobby 1".into(),
            capacity: 100,
            max_rooms: 40,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: wire,
        }]);
        let link = player("one", "811", wire.chain_title()).for_wire(wire);
        let conn = ConnId(90 + i as u64);
        world.apply(pes_world::Command::Connected { conn, title: wire });
        let mut events = Vec::new();
        for command in ["CMD_LOGIN", "CMD_SET_CURRENTPLAYER"] {
            events.extend(
                world
                    .apply(
                        link.world_side_effect(
                            conn,
                            &request(command, (command == "CMD_LOGIN").then_some(811)),
                        )
                        .expect(command),
                    )
                    .events,
            );
        }
        let titled: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                pes_world::Event::ProfileTitled { profile, title } => {
                    Some((profile.0, title.clone()))
                }
                _ => None,
            })
            .collect();
        assert!(!titled.is_empty(), "{wire:?} tagged no profile");
        for (profile, title) in titled {
            assert_eq!(title, wire.as_str());
            assert_eq!(
                Some(i64::from(profile as u32)),
                pes_era_keyvalue::account::title_pid(wire, "811")
            );
            tagged.insert(wire, profile);
        }
    }
    assert_ne!(tagged[&Pes2015], tagged[&Pes2016]);
}

/// A search made with a local guest (`has_guestplayer` `YES`) is a 2 vs 2 of
/// two consoles and pairs only with another such search; the pairing tells
/// each member it has a guest. READ: PES 2014, 2015 and 2016 send the flag in
/// `CMD_START_MATCHING` and list it per member of the pairing push.
#[test]
fn guest_searches_pair_only_with_guest_searches() {
    for (i, wire) in [
        pes_proto::Title::Pes2014,
        pes_proto::Title::Pes2015,
        pes_proto::Title::Pes2016,
    ]
    .into_iter()
    .enumerate()
    {
        guest_searches(wire, 200 + 10 * i as u64);
    }
}

fn guest_searches(wire: pes_proto::Title, base: u64) {
    let chain = wire.chain_title();
    let mut world = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Lobby 1".into(),
        capacity: 100,
        max_rooms: 40,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: wire,
    }]);
    let ids = ["811", "822", "833", "844"];
    let clients: Vec<(ConnId, Pes2021World, i64)> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            (
                ConnId(base + i as u64),
                player(&format!("p{i}"), id, chain).for_wire(wire),
                pes_era_keyvalue::account::title_pid(wire, id).unwrap(),
            )
        })
        .collect();
    for (conn, link, pid) in &clients {
        world.apply(pes_world::Command::Connected {
            conn: *conn,
            title: wire,
        });
        for command in ["CMD_LOGIN", "CMD_SET_CURRENTPLAYER"] {
            world.apply(
                link.world_side_effect(
                    *conn,
                    &request(command, (command == "CMD_LOGIN").then_some(*pid)),
                )
                .expect(command),
            );
        }
    }
    let mut apply = |at: usize, guest: bool| {
        let (conn, link, pid) = &clients[at];
        let mut start = request("CMD_START_MATCHING", Some(*pid));
        start.set_text("matching_type", "OC_RANK");
        if guest {
            start.set_text("has_guestplayer", "YES");
        }
        world.apply(link.world_side_effect(*conn, &start).expect("search"))
    };
    let paired = |outcome: &pes_world::Outcome, at: usize| -> Option<Message> {
        messages_to(outcome, clients[at].0)
            .into_iter()
            .find(|m| matches!(m, Message::QuickMatchPaired { .. }))
    };
    // A guest search waits, and a plain search beside it does not pair with it.
    let first = apply(0, true);
    assert!(paired(&first, 0).is_none());
    let plain = apply(1, false);
    assert!(
        paired(&plain, 0).is_none() && paired(&plain, 1).is_none(),
        "{wire:?}: a search with a guest paired with one without"
    );
    // A second guest search pairs with the first, and each is told of the guest.
    let second = apply(2, true);
    for at in [0, 2] {
        let message = paired(&second, at).unwrap_or_else(|| panic!("{wire:?}: {at} not paired"));
        let rendered = clients[at].1.render_world_for(clients[at].0, &message);
        let members = rendered[0].list("member").expect("members");
        assert_eq!(members.len(), 2);
        for member in members {
            assert_eq!(member.text("has_guestplayer"), Some("YES"), "{wire:?}");
        }
    }
    assert!(paired(&second, 1).is_none());
    // The plain search pairs with the next plain one, with no guest listed.
    let last = apply(3, false);
    let message = paired(&last, 1).expect("the plain searches paired");
    let rendered = clients[1].1.render_world_for(clients[1].0, &message);
    for member in rendered[0].list("member").expect("members") {
        assert_eq!(member.text("has_guestplayer"), Some("NO"), "{wire:?}");
    }
}
