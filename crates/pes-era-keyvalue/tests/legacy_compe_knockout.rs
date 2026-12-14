//! A whole eight-player cup on PES 2011 and PES 2012, from entry through the
//! qualifying round, two semi-finals and the final to the title holder, with
//! every reply the handler renders checked against what that client's own
//! reply parsers require.
//!
//! The requirements below are READ from the clients, not from a captured
//! server: `corpus/pes2011/reference/compe-tables.txt` and
//! `corpus/pes2012/reference/compe-tables.txt` hold the key tables (a key in
//! one is required and a missing one drops the reply), and
//! `corpus/*/reference/enums.txt` the enumerations a text value is looked up
//! in. What the test cannot say is whether a client's scenes do the right thing
//! with an accepted reply; that needs a retail client.

use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2013_compe::Pes2013Compe;
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::{KvMessage, Title};
use pes_world::command::{Effect, MatchEndReason, MatchReport, Message};
use pes_world::competition::QUALIFYING_SEARCH;
use pes_world::model::{
    Account, Name, PeerAddresses, Period, Profile, QuickMatchCriteria, RelayPolicy, Side,
    SocketAddrPair,
};
use pes_world::{Command, ConnId, LobbyConfig, LobbyId, ProfileId, UserId, World};

/// What a reply's field must be.
enum Kind {
    Text,
    Num,
    /// Text that is a value of the enumeration with this index.
    Enum(u32),
    List(Vec<(&'static str, Kind)>),
    Rec(Vec<(&'static str, Kind)>),
}
use Kind::*;

/// The enumeration indexes this test reads, per title.
struct Enums {
    truth: u32,
    no_yes: u32,
    division: u32,
    trophy: u32,
    match_count: u32,
    end_kind: u32,
    end_match_kind: u32,
    my_result: u32,
    game_phase: u32,
    table: Vec<(u32, Vec<String>)>,
}

fn enums(title: Title) -> Enums {
    let text = match title {
        Title::Pes2011 => include_str!("../../../corpus/pes2011/reference/enums.txt"),
        _ => include_str!("../../../corpus/pes2012/reference/enums.txt"),
    };
    let table = text
        .lines()
        .filter(|l| l.starts_with("0x"))
        .map(|l| {
            let (head, values) = l.split_once(": ").unwrap();
            let index =
                u32::from_str_radix(head.split(' ').next().unwrap().trim_start_matches("0x"), 16)
                    .unwrap();
            (index, values.split(' ').map(str::to_string).collect())
        })
        .collect();
    // Indexes read from the lookup calls in each parser: the tournament's
    // `division` (2011 `0x565252`, 2012 `0x5b66cc`), the trophy and round
    // name by value, `NO YES` at the guest flag, `FALSE TRUE` at `is_end`.
    if title == Title::Pes2011 {
        Enums {
            truth: 0x01,
            no_yes: 0x4c,
            division: 0x16,
            trophy: 0x12,
            match_count: 0x0c,
            end_kind: 0x0f,
            end_match_kind: 0x13,
            my_result: 0x11,
            game_phase: 0x1a,
            table,
        }
    } else {
        Enums {
            truth: 0x02,
            no_yes: 0x5a,
            division: 0x19,
            trophy: 0x15,
            match_count: 0x0f,
            end_kind: 0x12,
            end_match_kind: 0x16,
            my_result: 0x14,
            game_phase: 0x1d,
            table,
        }
    }
}

impl Enums {
    fn has(&self, index: u32, value: &str) -> bool {
        self.table
            .iter()
            .find(|(i, _)| *i == index)
            .is_some_and(|(_, v)| v.iter().any(|x| x == value))
    }
}

fn check(e: &Enums, m: &KvMessage, spec: &[(&'static str, Kind)], path: &str) {
    for (key, kind) in spec {
        let here = format!("{path}.{key}");
        match kind {
            Text => assert!(m.text(key).is_some(), "{here} missing or not text in {m:?}"),
            Num => assert!(
                m.num(key).is_some(),
                "{here} missing or not a number in {m:?}"
            ),
            Enum(i) => {
                let v = m
                    .text(key)
                    .unwrap_or_else(|| panic!("{here} missing or not text in {m:?}"));
                assert!(e.has(*i, v), "{here} = {v:?} is not in enumeration {i:#x}");
            }
            List(inner) => {
                let list = m
                    .list(key)
                    .unwrap_or_else(|| panic!("{here} missing or not a list in {m:?}"));
                for (n, item) in list.iter().enumerate() {
                    check(e, item, inner, &format!("{here}[{n}]"));
                }
            }
            Rec(inner) => {
                let r = m
                    .record(key)
                    .unwrap_or_else(|| panic!("{here} missing or not a record in {m:?}"));
                check(e, r, inner, &here);
            }
        }
    }
}

fn scores() -> Vec<(&'static str, Kind)> {
    [
        "score_1st",
        "score_2nd",
        "score_ex1st",
        "score_ex2nd",
        "score_pk",
    ]
    .into_iter()
    .map(|k| (k, Num))
    .collect()
}

/// A tournament's player (PES 2011 `0x565124`, PES 2012 `0x5b66e1`).
fn tournament_player(e: &Enums, title: Title) -> Vec<(&'static str, Kind)> {
    let mut v = vec![
        ("name", Text),
        ("pid", Num),
        ("team_id", Num),
        ("rating", Num),
        ("division", Enum(e.division)),
        ("last_result", Num),
        ("npid", Text),
        ("team_name", Text),
    ];
    v.push(if title == Title::Pes2011 {
        ("manner", Num)
    } else {
        ("is_restricted", Enum(e.no_yes))
    });
    v
}

/// A qualifying or tie player (PES 2011 `0x564cb3`, PES 2012 `0x5b615a`).
fn result_player(e: &Enums, title: Title) -> Vec<(&'static str, Kind)> {
    let mut v = vec![
        ("pid", Num),
        ("rating", Num),
        ("team_id", Num),
        ("name", Text),
        ("division", Enum(e.division)),
        ("is_guest_player", Enum(e.no_yes)),
        ("npid", Text),
        ("team_name", Text),
        ("score", List(scores())),
    ];
    v.push(if title == Title::Pes2011 {
        ("manner", Num)
    } else {
        ("is_restricted", Enum(e.no_yes))
    });
    v
}

fn game_results(e: &Enums, rounds: usize) -> Vec<(&'static str, Kind)> {
    [
        "game_result_1",
        "game_result_2",
        "game_result_3",
        "game_result_4",
    ]
    .into_iter()
    .take(rounds)
    .map(|k| {
        (
            k,
            List(vec![
                ("is_end", Enum(e.truth)),
                ("home_pid", Num),
                ("away_pid", Num),
                ("win_pid", Num),
                ("home_score", Rec(scores())),
                ("away_score", Rec(scores())),
            ]),
        )
    })
    .collect()
}

fn side() -> Vec<(&'static str, Kind)> {
    vec![
        ("name", Text),
        ("pid", Num),
        ("team_id", Num),
        ("ex_ip", Text),
        ("ex_port", Num),
        ("in_ip", Text),
        ("in_port", Num),
        ("has_guestplayer", Text),
        ("team_name", Text),
    ]
}

struct Cup {
    e: Enums,
    w: World,
    h: Pes2013Compe,
    c: Vec<ConnId>,
}

impl Cup {
    fn new(title: Title) -> Self {
        let mut w = World::new([LobbyConfig {
            id: LobbyId(1),
            name: "Lobby".into(),
            capacity: 40,
            max_rooms: 16,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title,
        }]);
        let c = (1..=8u32)
            .map(|n| {
                let conn = ConnId(u64::from(n));
                w.apply(Command::Connected { conn, title });
                w.apply(Command::Authenticated {
                    conn,
                    account: Account {
                        id: UserId(n),
                        display_name: Name::new(format!("u{n}")),
                        external_id: None,
                        relay: RelayPolicy::Direct,
                    },
                    profiles: vec![Profile::new(
                        ProfileId(n as i32),
                        UserId(n),
                        Name::new(format!("p{n}")),
                    )],
                });
                w.apply(Command::SelectProfile {
                    conn,
                    profile: ProfileId(n as i32),
                });
                // What CMD_SEND_IPANDPORT reports: an external and an
                // internal pair.
                w.apply(Command::ReportAddresses {
                    conn,
                    addresses: PeerAddresses {
                        primary: SocketAddrPair {
                            addr: format!("203.0.113.{n}"),
                            port: 5730,
                        },
                        secondary: SocketAddrPair {
                            addr: format!("192.168.0.{n}"),
                            port: 5730,
                        },
                        ntl: None,
                    },
                });
                conn
            })
            .collect();
        Self {
            e: enums(title),
            w,
            h: Pes2013Compe::enabled_for(title),
            c,
        }
    }

    fn request(command: &str, fields: &[(&str, i64)]) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, command);
        for (k, v) in fields {
            m.set_num(k, *v);
        }
        m
    }

    /// What the handler renders of the competition messages `conn` is sent.
    fn rendered(&self, out: &pes_world::Outcome, conn: ConnId) -> Vec<KvMessage> {
        out.effects
            .iter()
            .flat_map(|e| match e {
                Effect::Send { conn: c, message } if *c == conn => vec![message.clone()],
                Effect::Broadcast { conns, message } if conns.contains(&conn) => {
                    vec![message.clone()]
                }
                _ => Vec::new(),
            })
            .filter(|m| matches!(m, Message::Competition(_)))
            .flat_map(|m| self.h.render_world(&m))
            .collect()
    }

    /// Send a request the way the client does: through the handler, into the
    /// World, and back through the handler.
    fn ask(&mut self, conn: ConnId, request: &KvMessage) -> KvMessage {
        let command = self
            .h
            .world_command(conn, request)
            .unwrap_or_else(|| panic!("{:?} is not taken by the handler", request.command()));
        let out = self.w.apply(command);
        let mut replies = self.rendered(&out, conn);
        assert_eq!(replies.len(), 1, "{:?}: {replies:?}", request.command());
        let reply = replies.remove(0);
        assert_eq!(reply.command(), request.command(), "{reply:?}");
        reply
    }

    fn expect(
        &mut self,
        conn: ConnId,
        request: &KvMessage,
        spec: &[(&'static str, Kind)],
    ) -> KvMessage {
        let reply = self.ask(conn, request);
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"), "{reply:?}");
        check(&self.e, &reply, spec, request.command().unwrap());
        reply
    }

    fn qualifier(&mut self, home: ConnId, away: ConnId) -> pes_world::Outcome {
        let search = |w: &mut World, conn| {
            w.apply(Command::QuickMatch {
                conn,
                criteria: QuickMatchCriteria {
                    minutes: 5,
                    mode: QUALIFYING_SEARCH,
                    ..Default::default()
                },
            })
        };
        search(&mut self.w, home);
        search(&mut self.w, away);
        self.w.apply(Command::AcceptQuickMatch { conn: home });
        self.w.apply(Command::AcceptQuickMatch { conn: away });
        self.report_match(
            home,
            ProfileId(home.0 as i32),
            ProfileId(away.0 as i32),
            Side::Home,
        )
    }

    /// The sides, one goal for `scorer` and the whistle, as `home` reports it.
    fn report_match(
        &mut self,
        home: ConnId,
        home_pid: ProfileId,
        away_pid: ProfileId,
        scorer: Side,
    ) -> pes_world::Outcome {
        let report = |w: &mut World, report| {
            w.apply(Command::ReportMatch {
                conn: home,
                report,
                at: 0,
            })
        };
        report(
            &mut self.w,
            MatchReport::Sides {
                home: Some(home_pid),
                away: Some(away_pid),
                extras: Vec::new(),
            },
        );
        report(&mut self.w, MatchReport::Period(Period::FirstHalf));
        report(&mut self.w, MatchReport::Goal { side: scorer });
        report(
            &mut self.w,
            MatchReport::Ended {
                reason: MatchEndReason::Normal,
            },
        )
    }

    /// A playoff tie: `home` reports, the side `winner` scoring once.
    fn play(&mut self, home: ConnId, winner: Side) -> pes_world::Outcome {
        let report = |w: &mut World, report| {
            w.apply(Command::ReportMatch {
                conn: home,
                report,
                at: 0,
            })
        };
        report(&mut self.w, MatchReport::Period(Period::FirstHalf));
        report(&mut self.w, MatchReport::Goal { side: winner });
        report(
            &mut self.w,
            MatchReport::Ended {
                reason: MatchEndReason::Normal,
            },
        )
    }
}

fn cup(title: Title) {
    let mut cup = Cup::new(title);
    let c = cup.c.clone();

    // Entry: the Eight-Player Cup, then a team each.
    for conn in &c {
        let join = Cup::request("CMD_JOIN_COMPLG", &[("compe_id", 3)]);
        let reply = cup.ask(*conn, &join);
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
        let mut team = Cup::request("CMD_SET_COMPLG_TEAM", &[("team_id", conn.0 as i64)]);
        team.set_text("team_name", "Team");
        team.set_num("member_num", 0);
        team.set_list("member", Vec::new());
        let reply = cup.ask(*conn, &team);
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
    }

    // Qualifying: neighbours play three times, the first of each pair winning.
    let mut last = pes_world::Outcome::default();
    for pair in c.chunks(2) {
        for _ in 0..3 {
            last = cup.qualifier(pair[0], pair[1]);
        }
    }
    for (i, conn) in c.iter().enumerate() {
        let pushes = cup.rendered(&last, *conn);
        let end = pushes
            .iter()
            .find(|m| m.command() == Some("CMD_WATCH_COMPLG_END"))
            .unwrap_or_else(|| panic!("no end of qualifying for {i}: {pushes:?}"));
        check(
            &cup.e,
            end,
            &[
                ("end_kind", Enum(cup.e.end_kind)),
                ("is_disqualified", Enum(cup.e.no_yes)),
            ],
            "CMD_WATCH_COMPLG_END",
        );
        let through = i % 2 == 0;
        assert_eq!(
            end.text("end_kind"),
            Some(if through {
                "FINAL_ADVANCEMENT"
            } else {
                "SECOND_ROUND_EXIT"
            })
        );
        let start = pushes
            .iter()
            .any(|m| m.command() == Some("CMD_WATCH_COMPLG_MATCH_START"));
        assert_eq!(start, through, "{i}");
    }

    // The qualifying views.
    let me = c[0];
    let table = Cup::request(
        "CMD_GET_COMPLG_PRE_RESULTS",
        &[
            ("compe_id", 3),
            ("start_rank", 1),
            ("get_count", 100),
            ("get_pid", 0),
            ("get_cl_pid", 0),
        ],
    );
    let r = cup.expect(
        me,
        &table,
        &[
            ("rank_num", Num),
            ("start_rank", Num),
            ("rank_count", Num),
            ("date", Num),
            ("compe_name", Text),
            (
                "rank_list",
                List(vec![
                    ("rank", Num),
                    ("rank_by_team", Num),
                    ("team_id", Num),
                    ("pid", Num),
                    ("win_count", Num),
                    ("lose_count", Num),
                    ("draw_count", Num),
                    ("point", Num),
                    ("score", Num),
                    ("loss", Num),
                    ("scorediff", Num),
                    ("update_date", Num),
                    ("rating", Num),
                    ("ml_point", Num),
                    ("continuous_win", Num),
                    ("npid", Text),
                    ("is_qualifier", Enum(cup.e.no_yes)),
                    ("name", Text),
                    ("team_name", Text),
                ]),
            ),
        ],
    );
    assert_eq!(r.num("rank_count"), Some(8));
    let mine = Cup::request("CMD_GET_COMPLG_MYRESULTS", &[]);
    let rp = result_player(&cup.e, title);
    let r = cup.expect(
        me,
        &mine,
        &[
            ("match_result_num", Num),
            ("team_id", Num),
            ("team_name", Text),
            ("my_rank", Num),
            (
                "match_result_list",
                List(vec![
                    ("date", Num),
                    ("home", Rec(rp)),
                    ("away", Rec(result_player(&cup.e, title))),
                ]),
            ),
        ],
    );
    assert_eq!(r.num("match_result_num"), Some(3));

    // The first knockout round: the bracket, the pairing, the match list.
    let tournament = Cup::request("CMD_GET_COMPLG_TOURNAMENT", &[("compe_id", 3)]);
    let mut spec = vec![
        ("trophy", Enum(cup.e.trophy)),
        ("match_count", Enum(cup.e.match_count)),
        ("player_list_num", Num),
        ("player_list", List(tournament_player(&cup.e, title))),
    ];
    spec.extend(game_results(&cup.e, 3));
    let r = cup.expect(me, &tournament, &spec);
    assert_eq!(r.num("player_list_num"), Some(4));
    assert_eq!(r.text("match_count"), Some("MATCH_3"));

    let pairing = Cup::request("CMD_GET_COMPLG_PLAYOFF_MATCH", &[]);
    let r = cup.expect(
        me,
        &pairing,
        &[
            ("match_table_num", Num),
            ("match_count", Enum(cup.e.match_count)),
            (
                "match_table",
                List(vec![("home", Rec(side())), ("away", Rec(side()))]),
            ),
        ],
    );
    assert_eq!(r.num("match_table_num"), Some(2));
    let ties = r.list("match_table").unwrap().to_vec();
    let home_of = |t: &KvMessage| t.record("home").unwrap().num("pid").unwrap();
    let away_of = |t: &KvMessage| t.record("away").unwrap().num("pid").unwrap();
    let first = &ties[0];
    let home = first.record("home").unwrap();
    assert_eq!(
        home.text("ex_ip"),
        Some(format!("203.0.113.{}", home.num("pid").unwrap()).as_str()),
        "the address the player reported"
    );
    assert_eq!(
        home.text("in_ip"),
        Some(format!("192.168.0.{}", home.num("pid").unwrap()).as_str())
    );
    assert_eq!(home.num("ex_port"), Some(5730));

    let list = Cup::request("CMD_REQWATCHL_COMPLG_MATCHLIST", &[]);
    let r = cup.expect(
        me,
        &list,
        &[
            ("match_count", Enum(cup.e.match_count)),
            ("match_list_num", Num),
            (
                "match_list",
                List(vec![
                    ("match_id", Num),
                    ("game_phase", Enum(cup.e.game_phase)),
                    ("home", Rec(result_player(&cup.e, title))),
                    ("away", Rec(result_player(&cup.e, title))),
                ]),
            ),
        ],
    );
    assert_eq!(r.num("match_list_num"), Some(2));

    // Semi-finals: the home player of each tie wins.
    let mut last = pes_world::Outcome::default();
    let homes: Vec<i64> = ties.iter().map(home_of).collect();
    let aways: Vec<i64> = ties.iter().map(away_of).collect();
    for h in &homes {
        last = cup.play(c[(*h - 1) as usize], Side::Home);
    }
    for p in homes.iter().chain(&aways) {
        let pushes = cup.rendered(&last, c[(*p - 1) as usize]);
        let ended = pushes
            .iter()
            .find(|m| m.command() == Some("CMD_WATCH_COMPLG_END_MATCH"));
        if let Some(m) = ended {
            check(
                &cup.e,
                m,
                &[
                    ("end_kind", Enum(cup.e.end_match_kind)),
                    ("is_pk", Enum(cup.e.truth)),
                    ("is_draw", Enum(cup.e.truth)),
                    ("win_pid", Num),
                ],
                "CMD_WATCH_COMPLG_END_MATCH",
            );
        }
    }
    // The final is told to both winners, and the beaten are told their end.
    for h in &homes {
        let pushes = cup.rendered(&last, c[(*h - 1) as usize]);
        assert!(
            pushes
                .iter()
                .any(|m| m.command() == Some("CMD_WATCH_COMPLG_MATCH_START")),
            "{h}: {pushes:?}"
        );
    }
    let r = cup.expect(me, &pairing, &[("match_table_num", Num)]);
    assert_eq!(r.num("match_table_num"), Some(1));
    assert_eq!(r.text("match_count"), Some("MATCH_4"));

    // The final: the away player wins.
    let final_tie = r.list("match_table").unwrap()[0].clone();
    let (fh, fa) = (home_of(&final_tie), away_of(&final_tie));
    let ended = cup.play(c[(fh - 1) as usize], Side::Away);
    let champion = c[(fa - 1) as usize];
    let pushes = cup.rendered(&ended, champion);
    let end = pushes
        .iter()
        .find(|m| m.command() == Some("CMD_WATCH_COMPLG_END"))
        .expect("the champion is told the cup is over");
    check(
        &cup.e,
        end,
        &[
            ("end_kind", Enum(cup.e.end_kind)),
            ("is_disqualified", Enum(cup.e.no_yes)),
        ],
        "CMD_WATCH_COMPLG_END",
    );
    assert_eq!(end.text("end_kind"), Some("END_PLAYOFF"));

    // After the final: the finished bracket, the results, the champion.
    let mut spec = vec![
        ("trophy", Enum(cup.e.trophy)),
        ("match_count", Enum(cup.e.match_count)),
        ("player_list", List(tournament_player(&cup.e, title))),
    ];
    spec.extend(game_results(&cup.e, 3));
    let r = cup.expect(champion, &tournament, &spec);
    assert_eq!(r.text("match_count"), Some("MATCH_4"));
    let last_round = &r.list("game_result_3").unwrap()[1];
    assert_eq!(last_round.num("win_pid"), Some(fa));

    let results = Cup::request("CMD_GET_COMPLG_PLAYOFF_RESULTS", &[("compe_id", 3)]);
    let mut spec = vec![
        ("compe_name", Text),
        ("trophy", Enum(cup.e.trophy)),
        ("entry_count", Num),
        ("my_result", Enum(cup.e.my_result)),
        ("my_pre_rank", Num),
        ("my_team_id", Num),
        ("team_name", Text),
        ("player_list_num", Num),
        (
            "player_list",
            List(vec![
                ("pid", Num),
                ("last_result", Num),
                ("team_id", Num),
                ("npid", Text),
                ("name", Text),
                ("team_name", Text),
            ]),
        ),
    ];
    spec.extend(game_results(&cup.e, 4));
    let r = cup.expect(champion, &results, &spec);
    assert_eq!(r.text("my_result"), Some("VICTORY"));
    // The player beaten in the final sees the same table with its own
    // place; the closing screens do not depend on who asks.
    let beaten = c[(fh - 1) as usize];
    let r = cup.ask(beaten, &results);
    assert_eq!(r.text("result"), Some("NOERR"));
    assert_eq!(r.text("my_result"), Some("SECOND_PLACE"));

    // PES 2011 names no cup in this request; PES 2012 does.
    let honours = Cup::request(
        "CMD_GET_COMPLG_COMMENDATION_DATA",
        if title == Title::Pes2011 {
            &[]
        } else {
            &[("compe_id", 3)]
        },
    );
    let r = cup.expect(
        champion,
        &honours,
        &[
            ("compe_name", Text),
            ("trophy", Enum(cup.e.trophy)),
            ("name", Text),
            ("team_id", Num),
            ("pid", Num),
            ("npid", Text),
            ("team_name", Text),
        ],
    );
    assert_eq!(r.num("pid"), Some(fa));

    let holders = Cup::request("CMD_GET_COMPLG_TITLEHOLDER", &[]);
    let r = cup.expect(
        me,
        &holders,
        &[
            ("titleholder_num", Num),
            (
                "titleholder_list",
                List(vec![
                    ("start_time", Num),
                    ("team_id", Num),
                    ("pid", Num),
                    ("compe_name", Text),
                    ("name", Text),
                    ("trophy", Enum(cup.e.trophy)),
                    ("npid", Text),
                    ("team_name", Text),
                ]),
            ),
        ],
    );
    assert_eq!(r.num("titleholder_num"), Some(1));
    assert_eq!(r.list("titleholder_list").unwrap()[0].num("pid"), Some(fa));

    // A restart keeps only what storage has of a finished cup. The same
    // list is served by a World that has restored it, to a different asker.
    let kept = cup.w.finished_competitions().to_vec();
    assert_eq!(kept.len(), 1);
    let mut again = Cup::new(title);
    again.w.restore_finished_competitions(kept);
    let other = again.c[0];
    let r = again.ask(other, &holders);
    assert_eq!(r.text("result"), Some("NOERR"));
    assert_eq!(r.num("titleholder_num"), Some(1));
    assert_eq!(r.list("titleholder_list").unwrap()[0].num("pid"), Some(fa));
}

#[test]
fn pes2011_plays_an_eight_player_cup_to_its_title_holder() {
    cup(Title::Pes2011);
}

#[test]
fn pes2012_plays_an_eight_player_cup_to_its_title_holder() {
    cup(Title::Pes2012);
}
