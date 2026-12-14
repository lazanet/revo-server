//! PES 2018 answered from the neighbouring titles' handlers on the shared code,
//! for the commands `docs/pes2018-interpolation.md` once listed at the
//! acknowledgement: events and eFootball League competitions
//! (`pes2021_events`), the player settings read back (`pes2021_settings`), the
//! card catalogue's market (`pes2017_myclub_market`, in its own test file),
//! and the pushes the World renders. Every reply is held to the names PES
//! 2018's decoders read (`corpus/pes2018/reference/command-schema.txt`), after
//! `conform_for`, as the wire carries it.

use std::collections::BTreeSet;

use pes_era_keyvalue::competitions::{self as comp, Schedule, SharedSchedule};
use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2018_reply::conform_for;
use pes_era_keyvalue::pes2021::{profile, Pes2021Config, Pes2021Profile};
use pes_era_keyvalue::player_settings::PlayerSettings;
use pes_era_keyvalue::schema;
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::{KvMessage, KvValue, Title};
use pes_world::command::{Message, NoticeChannel};
use pes_world::ConnId;

const PLATFORM: i64 = 141458799;

fn steam_id() -> u64 {
    0x0110_0001_0000_0000 | PLATFORM as u64
}

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command)
        .set_num(envelope::RQID, 1)
        .set_num("pid", PLATFORM);
    m
}

/// A request with each field the title's encoder writes filled in: ids as 1
/// except the overrides, text as "x".
fn filled(command: &str, overrides: &[(&str, KvValue)]) -> KvMessage {
    let mut m = request(command);
    let sends = schema::for_title(Title::Pes2018)
        .and_then(|s| s.get(command))
        .map(|c| c.sends.clone())
        .unwrap_or_default();
    for field in sends {
        if ["msgid", "rqid", "svrtype", "client", "pid"].contains(&field.as_str()) {
            continue;
        }
        if let Some((_, v)) = overrides.iter().find(|(k, _)| *k == field) {
            match v {
                KvValue::Number(n) => m.set_num(&field, *n),
                KvValue::Text(t) => m.set_text(&field, t),
                _ => &mut m,
            };
        } else if field.ends_with("_id")
            || field.ends_with("_num")
            || field.ends_with("_size")
            || field.ends_with("_level")
            || field.ends_with("_count")
            || field.starts_with("is_")
        {
            m.set_num(&field, 1);
        } else {
            m.set_text(&field, "x");
        }
    }
    m
}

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

fn logged_in(config: &Pes2021Config) -> Pes2021Profile {
    let service = profile(Title::Pes2018, config);
    config.accounts.remember_steam_id(&steam_id().to_string());
    config.accounts.create("Striker");
    let mut login = request("CMD_LOGIN");
    login.set_text("username", &format!("{:x}", steam_id()));
    service.handler().answer(&login);
    let mut select = request("CMD_SET_CURRENTPLAYER");
    select.set_num("player_id", 1);
    service.handler().answer(&select);
    for step in [&login, &select] {
        service.handler().world_side_effect(CONN, step);
    }
    service
}

/// The connection the tests' player is on, so a save finds its player.
const CONN: ConnId = ConnId(7);

fn with_schedule() -> Pes2021Profile {
    logged_in(&Pes2021Config {
        schedule: schedule(),
        settings: PlayerSettings::default(),
        ..Default::default()
    })
}

/// The reply as the wire carries it.
fn wire(service: &Pes2021Profile, request: KvMessage) -> KvMessage {
    let command = request.command().unwrap_or("?").to_string();
    let reply = service
        .handler()
        .answer(&request)
        .unwrap_or_else(|| panic!("{command} answered"));
    conform_for(Title::Pes2018, &reply)
}

/// Send a save the way a connection does: answered, then kept.
fn keep(service: &Pes2021Profile, save: KvMessage) {
    assert_eq!(wire(service, save.clone()).text("result"), Some("NOERR"));
    assert!(
        service.handler().world_side_effect(CONN, &save).is_some(),
        "{:?} was kept",
        save.command()
    );
}

fn names(m: &KvMessage, out: &mut BTreeSet<String>) {
    for (k, v) in m.iter() {
        out.insert(k.to_string());
        match v {
            KvValue::Record(r) => names(r, out),
            KvValue::List(l) => l.iter().for_each(|r| names(r, out)),
            _ => {}
        }
    }
}

/// Every name in `reply` is one PES 2018's decoder for `command` reads.
fn reads_only(command: &str, reply: &KvMessage) {
    let reads: BTreeSet<&str> = schema::for_title(Title::Pes2018)
        .and_then(|s| s.get(command))
        .unwrap_or_else(|| panic!("{command} is in PES 2018's schema"))
        .reads
        .iter()
        .map(|(n, _)| n.as_str())
        .collect();
    let mut sent = BTreeSet::new();
    names(reply, &mut sent);
    for name in sent {
        assert!(
            reads.contains(name.as_str()) || ["msg", "svrtype", "client"].contains(&name.as_str()),
            "{command}: {name} is not read by PES 2018"
        );
    }
}

#[test]
fn events_and_league_competitions_are_answered_from_the_schedule() {
    let s = with_schedule();
    let mut info = filled("CMD_GET_COMPEV_INFO", &[("compe_id", KvValue::Number(11))]);
    info.set_text("compe_mode", "EVENT");
    let reply = wire(&s, info);
    assert_eq!(reply.text("result"), Some("NOERR"));
    let data = reply.record("compe_data").expect("the event's description");
    assert_eq!(data.record("compe_info").unwrap().num("compe_id"), Some(11));
    reads_only("CMD_GET_COMPEV_INFO", &reply);

    for command in [
        "CMD_GET_PESLEAGUE_1VS1_MAINMENU_INFO",
        "CMD_GET_PESLEAGUE_COMPE_INFO",
        "CMD_GET_PESLEAGUE_COMPE_OVERVIEW_INFO",
        "CMD_GET_PESLEAGUE_COMPE_REWARD_INFO",
        "CMD_GET_PESLEAGUE_COMPE_TEAM_LIST",
        "CMD_GET_PESLEAGUE_COMPE_RANKING",
        "CMD_GET_PESLEAGUE_COMPE_RANKING_BYID",
    ] {
        let reply = wire(&s, filled(command, &[("compe_id", KvValue::Number(21))]));
        assert_eq!(reply.text("result"), Some("NOERR"), "{command}");
        assert!(
            reply
                .iter()
                .any(|(k, _)| !["msgid", "rqid", "result", "msg"].contains(&k)),
            "{command}: more than the acknowledgement"
        );
        reads_only(command, &reply);
    }
    // An id the schedule does not hold is the client's own not-found result.
    let missing = wire(
        &s,
        filled("CMD_GET_COMPEV_INFO", &[("compe_id", KvValue::Number(999))]),
    );
    assert_eq!(missing.text("result"), Some("ERR_COMPE_NOTFOUND"));
}

/// PES 2018 reads `division` and `new_result` from the league menu, as PES
/// 2020 and PES 2021 do (PES 2017 reads match counters instead).
#[test]
fn the_league_main_menu_answers_the_flags_pes_2018_reads() {
    let s = with_schedule();
    let reply = wire(
        &s,
        filled(
            "CMD_GET_PESLEAGUE_MAINMENU_INFO",
            &[("mode", KvValue::Text("PESLEAGUE".into()))],
        ),
    );
    assert_eq!(reply.text("result"), Some("NOERR"));
    assert_eq!(reply.text("division"), Some("NONE"));
    assert_eq!(reply.text("new_result"), Some("NO"));
    reads_only("CMD_GET_PESLEAGUE_MAINMENU_INFO", &reply);
}

#[test]
fn saved_settings_are_read_back() {
    let s = with_schedule();
    let mut set = filled(
        "CMD_SET_GAMEPLAN",
        &[("mode", KvValue::Text("NORMAL".into()))],
    );
    set.set_num("gameplan_data_size", 8)
        .set_text("gameplan_data", "QUJDREVGRw==");
    keep(&s, set);
    let got = wire(
        &s,
        filled(
            "CMD_GET_GAMEPLAN",
            &[("mode", KvValue::Text("NORMAL".into()))],
        ),
    );
    assert_eq!(got.text("gameplan_data"), Some("QUJDREVGRw=="));
    assert_eq!(got.num("gameplan_data_size"), Some(8));
    reads_only("CMD_GET_GAMEPLAN", &got);

    let mut set = filled("CMD_SET_COOP_MATCH_DATA", &[]);
    set.set_num("match_data_size", 4)
        .set_text("match_data", "AAAA");
    keep(&s, set);
    let got = wire(&s, filled("CMD_GET_COOP_MATCH_DATA", &[]));
    assert_eq!(got.text("match_data"), Some("AAAA"));
    reads_only("CMD_GET_COOP_MATCH_DATA", &got);

    let mut set = filled("CMD_SET_COOP_QUICKMATCHOPTION", &[]);
    set.set_text("is_vscom", "YES")
        .set_num("cpu_level_min", 2)
        .set_num("cpu_level_max", 5);
    keep(&s, set);
    let got = wire(&s, filled("CMD_GET_COOP_QUICKMATCHOPTION", &[]));
    // PES 2018 reads the levels as text (decoder-types.txt).
    assert_eq!(got.text("cpu_level_max"), Some("5"));
    reads_only("CMD_GET_COOP_QUICKMATCHOPTION", &got);
}

/// The pushes the World renders reach PES 2018 with the names its decoders
/// read, from the same code PES 2019 and PES 2021 run.
#[test]
fn rendered_pushes_carry_the_names_pes_2018_reads() {
    let s = with_schedule();
    let render = |message: Message| -> Vec<KvMessage> {
        s.handler()
            .render_world_for(ConnId(1), &message)
            .iter()
            .map(|m| conform_for(Title::Pes2018, m))
            .collect()
    };
    for (channel, command) in [
        (NoticeChannel::Room, "CMD_WATCH_NOTICE"),
        (NoticeChannel::System, "CMD_WATCH_SYSTEM_NOTICE"),
    ] {
        let out = render(Message::NoticeReceived {
            from: pes_world::ProfileId(2),
            data: "ROOM_SHARE_INFO".into(),
            channel,
        });
        assert_eq!(out.len(), 1, "{command}");
        assert_eq!(out[0].command(), Some(command));
        assert_eq!(out[0].text("data"), Some("ROOM_SHARE_INFO"));
        reads_only(command, &out[0]);
    }
    let out = render(Message::MatchCheckVerdict { ok: true });
    assert_eq!(out[0].command(), Some("CMD_WATCH_GAMERELAY_CHECK_RES"));
    assert_eq!(out[0].text("error_code"), Some("NOERR"));
    reads_only("CMD_WATCH_GAMERELAY_CHECK_RES", &out[0]);

    let result = pes_era_keyvalue::pairing::watch_gameaddpoint(
        None,
        None,
        None,
        pes_world::command::MatchEndReason::Normal,
        &[],
        &[],
    );
    let result = conform_for(Title::Pes2018, &result);
    assert_eq!(result.command(), Some("CMD_WATCH_GAMEADDPOINT"));
    reads_only("CMD_WATCH_GAMEADDPOINT", &result);
}

/// Co-op pushes, rendered with plain names for PES 2018.
#[test]
fn co_op_pushes_carry_the_names_pes_2018_reads() {
    use pes_world::coop::{CoopGroupView, CoopMessage, CoopRoomId, CoopRoomView};
    let s = with_schedule();
    let leader = pes_world::ProfileId(5);
    let group = |id| CoopGroupView {
        id,
        leader,
        side: pes_world::model::Side::Home,
        team: None,
        members: Vec::new(),
    };
    let room = CoopRoomView {
        id: CoopRoomId(3),
        name: "room".into(),
        password: None,
        owner: leader,
        owner_name: pes_world::model::Name::new("owner"),
        clan_name: String::new(),
        basic: Vec::new(),
        matching: Vec::new(),
        entries: Vec::new(),
    };
    let render = |m: CoopMessage| -> Vec<KvMessage> {
        s.handler()
            .render_world_for(ConnId(1), &Message::Coop(m))
            .iter()
            .map(|m| conform_for(Title::Pes2018, m))
            .collect()
    };
    let cases = [
        (
            "CMD_WATCH_COOP_GROUP_MATCHING",
            render(CoopMessage::GroupFormed(group(1))),
        ),
        (
            "CMD_WATCH_COOP_MATCHING",
            render(CoopMessage::Matched {
                room: pes_world::ids::RoomId(1),
                host: leader,
                groups: vec![group(1), group(2)],
            }),
        ),
        (
            "CMD_WATCH_COOP_ROOM_OPTION",
            render(CoopMessage::RoomOptions { room, reply: false }),
        ),
    ];
    for (command, out) in cases {
        assert_eq!(out.len(), 1, "{command}");
        assert_eq!(out[0].command(), Some(command));
        reads_only(command, &out[0]);
    }
}
