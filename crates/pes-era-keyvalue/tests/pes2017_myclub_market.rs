//! The GP economy of PES 2017's, PES 2018's and PES 2019's card catalogues through the
//! profile a real client of the title runs: the balance, vs COM rewards, the
//! manager market, selling and renewing, and agents. The catalogue is built
//! from a synthetic database; nothing from the game is in the tree. Prices
//! are the defaults of `[myclub.card_economy]`, and every reply is checked
//! against the asking title's own schema names.

use std::sync::Arc;

use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2017_myclub::{Catalogue, Gen, SQUAD_SIZE};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config, Pes2021Profile};
use pes_era_keyvalue::pes2021_myclub::TEAM_KEY;
use pes_era_keyvalue::pes2021_myclub_config::CardEconomy;
use pes_era_keyvalue::player_settings::{self, PlayerSettings};
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::{KvMessage, Title};

const PLATFORM: i64 = 141458799;

fn steam_id() -> u64 {
    0x0110_0001_0000_0000 | PLATFORM as u64
}

fn pid_of(title: Title) -> i64 {
    pes_era_keyvalue::account::title_pid(title, &steam_id().to_string()).expect("a platform id")
}

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command)
        .set_num(envelope::RQID, 1);
    m
}

fn catalogue(gen: Gen, terms: CardEconomy) -> Arc<Catalogue> {
    let db = match gen {
        Gen::Pes2017 => {
            pes_gamedata::pes2017::Database::parse(&pes_gamedata::pes2017::fixture::files(4, 22))
        }
        // PES 2018's install holds PES 2017's four files at PES 2017's sizes.
        Gen::Pes2018 => pes_gamedata::pes2018::parse(&pes_gamedata::pes2017::fixture::files(4, 22)),
        _ => pes_gamedata::pes2019::parse(&pes_gamedata::pes2019::fixture::files(4, 22)),
    }
    .expect("parses");
    Arc::new(
        Catalogue::build_for(gen, &db)
            .expect("builds")
            .with_terms(terms),
    )
}

fn service(gen: Gen, terms: CardEconomy) -> (Pes2021Profile, PlayerSettings) {
    let (service, store, _) = tunable_service(gen, terms);
    (service, store)
}

/// [`service`], with the source whose `tuning()` the panel would change.
fn tunable_service(
    gen: Gen,
    terms: CardEconomy,
) -> (
    Pes2021Profile,
    PlayerSettings,
    Arc<pes_era_keyvalue::pes2017_myclub::CardSource>,
) {
    let title = gen.title();
    let store = PlayerSettings::default();
    store.save(
        pid_of(title),
        TEAM_KEY,
        player_settings::fields(&[
            ("team_name", "ANDERLECHT".into()),
            ("base_team_id", "174".into()),
        ]),
    );
    let source = pes_era_keyvalue::pes2017_myclub::CardSource::ready(catalogue(gen, terms));
    let config = Pes2021Config {
        settings: store.clone(),
        myclub_cards: Some(source.clone()),
        ..Default::default()
    };
    let service = profile(title, &config);
    config.accounts.remember_steam_id(&steam_id().to_string());
    let mut login = request("CMD_LOGIN");
    login.set_text("username", &format!("{:x}", steam_id()));
    service.handler().answer(&login);
    (service, store, source)
}

fn send(service: &Pes2021Profile, m: KvMessage) -> KvMessage {
    let command = m.text(envelope::MSG).unwrap_or("").to_string();
    service
        .handler()
        .answer(&m)
        .unwrap_or_else(|| panic!("{command} answered"))
}

fn ask(service: &Pes2021Profile, command: &str) -> KvMessage {
    send(service, request(command))
}

fn gp(service: &Pes2021Profile) -> i64 {
    ask(service, "CMD_GET_MYCLUB_USER_INFO")
        .num("gp")
        .expect("gp")
}

fn card_ids(service: &Pes2021Profile) -> Vec<i64> {
    ask(service, "CMD_GET_MYCLUB_GAMEPLAYERLIST")
        .list("gameplayer_list")
        .expect("cards")
        .iter()
        .filter_map(|c| c.num("gameplayer_id"))
        .collect()
}

fn coach_ids(service: &Pes2021Profile) -> Vec<i64> {
    ask(service, "CMD_GET_MYCLUB_COACHLIST")
        .list("coach_list")
        .expect("managers")
        .iter()
        .filter_map(|c| c.num("coach_id"))
        .collect()
}

/// The request key a title names a manager by.
fn coach_key(gen: Gen) -> &'static str {
    if gen == Gen::Pes2017 {
        "coach_id"
    } else {
        "coach_unique_id"
    }
}

/// A list of card ids as the title's request names it.
fn cards_request(gen: Gen, command: &str, ids: &[i64]) -> KvMessage {
    let mut m = request(command);
    let key = if !gen.unique_ids() {
        "gameplayer_id_list"
    } else {
        "gameplayer_unique_id_list"
    };
    m.set_num_array(key, ids);
    m
}

const GENS: [Gen; 3] = [Gen::Pes2017, Gen::Pes2018, Gen::Pes2019];

#[test]
fn a_club_starts_with_the_configured_balance() {
    for gen in GENS {
        let (s, _) = service(
            gen,
            CardEconomy {
                start_gp: 1234,
                ..Default::default()
            },
        );
        assert_eq!(gp(&s), 1234, "{gen:?}");
    }
}

#[test]
fn a_vs_com_result_pays_its_reward_once() {
    for gen in GENS {
        let (s, store) = service(gen, CardEconomy::default());
        let start = gp(&s);
        let opponent = ask(&s, "CMD_GET_MYCLUB_VSCOM_OPPONENT");
        let com = opponent.num("base_team_id").expect("a club");
        let mut report = request("CMD_SET_MYCLUB_VSCOM_GAMERESULT");
        report
            .set_text("winner_side", "WINNER_AWAY")
            .set_num_array("team", &[com, 174]);
        let goals = |n: i64| {
            let mut m = KvMessage::new();
            m.set_num("score_1st", n);
            m
        };
        report.set_list("score", vec![goals(0), goals(3)]);
        let reply = send(&s, report.clone());
        assert_eq!(reply.text("result"), Some("NOERR"));
        let win = CardEconomy::default().reward_win;
        assert_eq!(gp(&s), start + win, "{gen:?}");
        // The client resends its last result on entering myClub; no second pay.
        send(&s, report);
        assert_eq!(gp(&s), start + win, "{gen:?}");
        assert!(store
            .field(pid_of(gen.title()), gen.cards_key(), "gp")
            .is_some());
    }
}

/// A vs COM result of PES 2015 to PES 2020's card economy counts for the
/// `COM` event the connection is playing (OBSERVED on PES 2020: it was kept
/// as a club loss and the event stayed at 0 of 1).
#[test]
fn a_vs_com_result_credits_the_com_event_being_played() {
    use pes_era_keyvalue::competitions::{self as comp, Schedule, SharedSchedule};
    let gen = Gen::Pes2019;
    let title = gen.title();
    let store = PlayerSettings::default();
    let pid = pid_of(title);
    store.save(
        pid,
        TEAM_KEY,
        player_settings::fields(&[
            ("team_name", "ANDERLECHT".into()),
            ("base_team_id", "174".into()),
        ]),
    );
    let now = comp::now();
    let config = Pes2021Config {
        settings: store.clone(),
        schedule: SharedSchedule::new(Schedule {
            events: vec![comp::Event {
                id: 41,
                mode: "COM".into(),
                kind: "COMEVENT".into(),
                name: "COM Cup".into(),
                start: now - 3_600,
                end: now + 86_400,
                entry_type: "NOTYPE".into(),
                clear_match_num: 1,
                clear_win_point: 1,
                ..Default::default()
            }],
            ..Default::default()
        }),
        myclub_cards: Some(pes_era_keyvalue::pes2017_myclub::CardSource::ready(
            catalogue(gen, CardEconomy::default()),
        )),
        ..Default::default()
    };
    let s = profile(title, &config);
    config.accounts.remember_steam_id(&steam_id().to_string());
    let mut login = request("CMD_LOGIN");
    login.set_text("username", &format!("{:x}", steam_id()));
    s.handler().answer(&login);
    store.save(
        pid,
        &comp::event_entry_key("COM"),
        player_settings::fields(&[
            ("compe_id", "41".into()),
            ("compe_cpu_level", "NORMAL".into()),
        ]),
    );
    store.save(
        pid,
        &comp::event_progress_key(41),
        player_settings::fields(&[
            ("status", "PROGRESS".into()),
            ("compe_result", "NORESULT".into()),
            ("win_point", "0".into()),
            ("progress_game_count", "0".into()),
            ("clear_count", "0".into()),
        ]),
    );
    let mut mode = request("CMD_JOIN_COMPEV_MODE");
    mode.set_text("compe_mode", "COM");
    s.handler()
        .world_side_effect(pes_world::ConnId(0x2019_0000_0001), &mode);

    let opponent = ask(&s, "CMD_GET_MYCLUB_VSCOM_OPPONENT");
    let com = opponent.num("base_team_id").expect("a club");
    let mut report = request("CMD_SET_MYCLUB_VSCOM_GAMERESULT");
    report
        .set_text("winner_side", "WINNER_AWAY")
        .set_num_array("team", &[com, 174]);
    let goals = |n: i64| {
        let mut m = KvMessage::new();
        m.set_num("score_1st", n);
        m
    };
    report.set_list("score", vec![goals(0), goals(3)]);
    send(&s, report);
    assert_eq!(
        store.field(pid, &comp::event_progress_key(41), "progress_game_count"),
        Some("1".to_string())
    );
    assert_eq!(
        store.field(pid, &comp::event_progress_key(41), "win_point"),
        Some("3".to_string())
    );
}

#[test]
fn the_manager_market_lists_and_sells_a_manager() {
    for gen in GENS {
        let (s, _) = service(gen, CardEconomy::default());
        let held = coach_ids(&s);
        let list = ask(&s, "CMD_GET_MYCLUB_MARKET_COACHLIST");
        let offers = list.list("market_coach_list").expect("managers");
        assert_eq!(list.num("market_coach_list_num"), Some(offers.len() as i64));
        assert!(list.num("end_time") > list.num("now_time"));
        let offer = offers
            .iter()
            .find(|o| !held.contains(&o.num("coach_id").unwrap()))
            .expect("a manager not held");
        let id = offer.num("coach_id").unwrap();
        let price = offer.num("gp").unwrap();
        let before = gp(&s);

        let mut buy = request("CMD_BUY_MYCLUB_MARKET_COACH");
        buy.set_num("coach_id", id).set_text("use_pes_point", "NO");
        let bought = send(&s, buy.clone());
        assert_eq!(bought.text("result"), Some("NOERR"), "{gen:?}");
        assert_eq!(bought.num("gp"), Some(before - price));
        assert_eq!(bought.record("coach").unwrap().num("coach_id"), Some(id));
        assert!(coach_ids(&s).contains(&id));
        assert_eq!(gp(&s), before - price);

        let again = send(&s, buy);
        assert_eq!(again.text("result"), Some("ERR_TEAM_COACH_DUPLICATE"));
        assert_eq!(gp(&s), before - price);

        let mut sell = request("CMD_SELL_MYCLUB_COACH");
        sell.set_num(coach_key(gen), id);
        let sold = send(&s, sell);
        assert_eq!(sold.text("result"), Some("NOERR"), "{gen:?}");
        assert_eq!(sold.num("gain_gp"), Some(price / 2));
        assert_eq!(sold.num("gp"), Some(before - price + price / 2));
        assert!(!coach_ids(&s).contains(&id));
    }
}

#[test]
fn a_manager_is_refused_when_gp_is_short_or_coins_are_used() {
    for gen in GENS {
        let (s, _) = service(
            gen,
            CardEconomy {
                start_gp: 10,
                ..Default::default()
            },
        );
        let held = coach_ids(&s);
        let id = ask(&s, "CMD_GET_MYCLUB_MARKET_COACHLIST")
            .list("market_coach_list")
            .unwrap()
            .iter()
            .filter_map(|o| o.num("coach_id"))
            .find(|c| !held.contains(c))
            .expect("a manager not held");
        let mut buy = request("CMD_BUY_MYCLUB_MARKET_COACH");
        buy.set_num("coach_id", id).set_text("use_pes_point", "NO");
        assert_eq!(
            send(&s, buy.clone()).text("result"),
            Some("ERR_INSUFFICIENT_GP")
        );
        buy.set_text("use_pes_point", "YES");
        assert_eq!(
            send(&s, buy).text("result"),
            Some("ERR_INSUFFICIENT_PES_POINT")
        );
        assert!(!coach_ids(&s).contains(&id));
        assert_eq!(gp(&s), 10);
    }
}

#[test]
fn the_only_manager_is_not_sold() {
    for gen in GENS {
        let (s, _) = service(gen, CardEconomy::default());
        let held = coach_ids(&s);
        assert_eq!(held.len(), 1);
        let mut sell = request("CMD_SELL_MYCLUB_COACH");
        sell.set_num(coach_key(gen), held[0]);
        assert_eq!(send(&s, sell).text("result"), Some("ERR_REFUSED"));
        assert_eq!(coach_ids(&s), held);
    }
}

#[test]
fn a_manager_contract_is_renewed_for_gp_and_free() {
    for gen in GENS {
        let (s, _) = service(gen, CardEconomy::default());
        let id = coach_ids(&s)[0];
        let term = |s: &Pes2021Profile| {
            ask(s, "CMD_GET_MYCLUB_COACHLIST")
                .list("coach_list")
                .unwrap()[0]
                .num("contract_term")
                .unwrap()
        };
        let t0 = term(&s);
        let before = gp(&s);
        let t = CardEconomy::default();

        let mut extend = request("CMD_EXTEND_MYCLUB_COACH");
        extend
            .set_num(coach_key(gen), id)
            .set_text("use_pes_point", "NO");
        let reply = send(&s, extend);
        assert_eq!(reply.text("result"), Some("NOERR"));
        assert_eq!(
            reply.num("contract_term"),
            Some(t0 + t.coach_extend_matches)
        );
        assert_eq!(reply.num("gp"), Some(before - t.coach_extend_gp));
        assert_eq!(term(&s), t0 + t.coach_extend_matches);

        let mut update = request("CMD_UPDATE_MYCLUB_COACH_CONTRACT");
        update.set_num(coach_key(gen), id);
        let reply = send(&s, update);
        assert_eq!(reply.text("result"), Some("NOERR"));
        assert_eq!(
            reply.num("contract_term"),
            Some(t0 + 2 * t.coach_extend_matches)
        );
        assert_eq!(gp(&s), before - t.coach_extend_gp);

        let mut unknown = request("CMD_UPDATE_MYCLUB_COACH_CONTRACT");
        unknown.set_num(coach_key(gen), 999_999);
        assert_eq!(send(&s, unknown).text("result"), Some("ERR_NOTFOUND"));
    }
}

#[test]
fn players_are_extended_and_sold_unless_a_squad_fields_them() {
    for gen in GENS {
        let (s, _) = service(gen, CardEconomy::default());
        let ids = card_ids(&s);
        assert_eq!(ids.len(), SQUAD_SIZE);
        let t = CardEconomy::default();
        let before = gp(&s);

        let mut extend = cards_request(gen, "CMD_EXTEND_MYCLUB_GAMEPLAYER", &ids[..2]);
        extend.set_text("use_pes_point", "NO");
        let reply = send(&s, extend);
        assert_eq!(reply.text("result"), Some("NOERR"), "{gen:?}");
        let terms = reply.list("contract_term_list").expect("terms");
        assert_eq!(terms.len(), 2);
        assert_eq!(
            terms[0].num("contract_term"),
            Some((50 + t.extend_matches) * 90)
        );
        assert_eq!(reply.num("gp"), Some(before - 2 * t.player_extend_gp));
        let list = ask(&s, "CMD_GET_MYCLUB_GAMEPLAYERLIST");
        let first = &list.list("gameplayer_list").unwrap()[0];
        assert_eq!(
            first.num("contract_term"),
            Some((50 + t.extend_matches) * 90)
        );

        // The starter squad fields all eighteen.
        let refused = send(
            &s,
            cards_request(gen, "CMD_SELL_MYCLUB_GAMEPLAYER", &ids[..1]),
        );
        assert_eq!(refused.text("result"), Some("ERR_REFUSED"), "{gen:?}");
        assert_eq!(card_ids(&s).len(), SQUAD_SIZE);

        let unknown = send(
            &s,
            cards_request(gen, "CMD_SELL_MYCLUB_GAMEPLAYER", &[999_999]),
        );
        assert_eq!(unknown.text("result"), Some("ERR_PLAYERNOTEXIST"));
    }
}

#[test]
fn a_drawn_player_can_be_sold_back() {
    for gen in GENS {
        let (s, _) = service(gen, CardEconomy::default());
        let t = CardEconomy::default();
        let agent = ask(&s, "CMD_GET_MYCLUB_MARKET_AGENTLIST");
        let tile = &agent.list("market_agent_list").expect("agents")[0];
        let (agent_id, price) = if gen.flat_agents() {
            (tile.num("agent_id").unwrap(), tile.num("gp").unwrap())
        } else {
            let a = tile.record("agent").expect("an agent record");
            assert_eq!(a.num("get_player_num"), Some(1));
            (a.num("agent_id").unwrap(), tile.num("gp").unwrap())
        };
        assert_eq!(price, t.agents[0].gp);
        let before = gp(&s);
        let held = card_ids(&s);

        let drawn = if gen.flat_agents() {
            // Used before it is bought, an agent is refused.
            let mut use_it = request("CMD_USE_MYCLUB_AGENT");
            use_it.set_num("agent_id", agent_id);
            assert_eq!(send(&s, use_it.clone()).text("result"), Some("ERR_REFUSED"));

            let mut buy = request("CMD_BUY_MYCLUB_MARKET_AGENT");
            buy.set_num("agent_id", agent_id)
                .set_text("use_pes_point", "NO");
            let bought = send(&s, buy);
            assert_eq!(bought.text("result"), Some("NOERR"));
            assert_eq!(bought.num("gp"), Some(before - price));
            assert_eq!(bought.num("pes_point"), Some(0));
            let owned = ask(&s, "CMD_GET_MYCLUB_AGENTLIST");
            assert_eq!(owned.list("agent_list").unwrap()[0].num("count"), Some(1));

            let used = send(&s, use_it);
            assert_eq!(used.text("result"), Some("NOERR"));
            assert_eq!(
                ask(&s, "CMD_GET_MYCLUB_AGENTLIST").num("agent_list_num"),
                Some(0)
            );
            used.record("gameplayer")
                .and_then(|g| g.num("gameplayer_id"))
                .expect("a player")
        } else {
            let mut use_it = request("CMD_USE_MYCLUB_AGENT");
            use_it
                .set_num("agent_id", agent_id)
                .set_text("use_pes_point", "NO");
            let used = send(&s, use_it);
            assert_eq!(used.text("result"), Some("NOERR"));
            assert_eq!(used.num("gp"), Some(before - price));
            let cards = used.list("gameplayer_list").expect("a card");
            assert_eq!(used.num("gameplayer_list_num"), Some(1));
            assert_eq!(
                cards[0].num("gameplayer_unique_id"),
                cards[0].num("gameplayer_id")
            );
            cards[0].num("gameplayer_id").expect("a player")
        };
        assert!(!held.contains(&drawn), "{gen:?}: a player not yet held");
        assert!(card_ids(&s).contains(&drawn));
        assert_eq!(card_ids(&s).len(), SQUAD_SIZE + 1);

        let money = gp(&s);
        let sold = send(
            &s,
            cards_request(gen, "CMD_SELL_MYCLUB_GAMEPLAYER", &[drawn]),
        );
        assert_eq!(sold.text("result"), Some("NOERR"), "{gen:?}");
        assert_eq!(sold.num("gain_gp"), Some(t.player_sell_gp));
        assert_eq!(sold.num("gp"), Some(money + t.player_sell_gp));
        assert_eq!(card_ids(&s).len(), SQUAD_SIZE);
    }
}

#[test]
fn an_agent_is_refused_when_gp_is_short() {
    for gen in GENS {
        let (s, _) = service(
            gen,
            CardEconomy {
                start_gp: 100,
                ..Default::default()
            },
        );
        let command = if gen.flat_agents() {
            "CMD_BUY_MYCLUB_MARKET_AGENT"
        } else {
            "CMD_USE_MYCLUB_AGENT"
        };
        let mut m = request(command);
        m.set_num("agent_id", 1).set_text("use_pes_point", "NO");
        assert_eq!(send(&s, m).text("result"), Some("ERR_INSUFFICIENT_GP"));
        assert_eq!(gp(&s), 100);
        assert_eq!(card_ids(&s).len(), SQUAD_SIZE);
    }
}

/// A manager the club hired is not on its market list any more, and the next
/// catalogue manager takes its place; selling it puts it back.
#[test]
fn a_hired_manager_leaves_the_market_list_and_returns_when_sold() {
    for gen in GENS {
        let (s, _) = service(gen, CardEconomy::default());
        let offers = |s: &Pes2021Profile| -> Vec<i64> {
            ask(s, "CMD_GET_MYCLUB_MARKET_COACHLIST")
                .list("market_coach_list")
                .unwrap()
                .iter()
                .filter_map(|o| o.num("coach_id"))
                .collect()
        };
        let held = coach_ids(&s);
        let before = offers(&s);
        assert!(
            before.iter().all(|id| !held.contains(id)),
            "a held manager is offered: {gen:?}"
        );
        let id = before[0];
        let mut buy = request("CMD_BUY_MYCLUB_MARKET_COACH");
        buy.set_num("coach_id", id).set_text("use_pes_point", "NO");
        assert_eq!(send(&s, buy).text("result"), Some("NOERR"), "{gen:?}");
        let after = offers(&s);
        assert!(!after.contains(&id), "{gen:?}");
        // The rest keep their order; the next catalogue manager, if the
        // catalogue has one, joins the end (the test catalogue is small).
        assert!(after.starts_with(&before[1..]), "{gen:?}");
        assert!(after.len() <= before.len(), "{gen:?}");
        let mut sell = request("CMD_SELL_MYCLUB_COACH");
        sell.set_num(coach_key(gen), id);
        assert_eq!(send(&s, sell).text("result"), Some("NOERR"), "{gen:?}");
        assert_eq!(offers(&s), before, "{gen:?}");
    }
}

/// PES 2018 asks whether a market manager can still be taken
/// (`CMD_GET_MYCLUB_IS_MARKET_COACH_AVAILABLE`, reading `is_get`): yes for one
/// on the market that the club does not hold, no once it is bought and for one
/// the market does not sell.
#[test]
fn a_market_manager_is_available_until_it_is_held() {
    for gen in [Gen::Pes2018, Gen::Pes2019] {
        let (s, _) = service(gen, CardEconomy::default());
        let held = coach_ids(&s);
        let offers = ask(&s, "CMD_GET_MYCLUB_MARKET_COACHLIST");
        let id = offers
            .list("market_coach_list")
            .unwrap()
            .iter()
            .filter_map(|o| o.num("coach_id"))
            .find(|id| !held.contains(id))
            .expect("a manager not held");
        let available = |id: i64| {
            let mut m = request("CMD_GET_MYCLUB_IS_MARKET_COACH_AVAILABLE");
            m.set_num("coach_id", id);
            send(&s, m).text("is_get").map(str::to_string)
        };
        assert_eq!(available(id).as_deref(), Some("YES"), "{gen:?}");
        assert_eq!(available(999_999).as_deref(), Some("NO"));
        let mut buy = request("CMD_BUY_MYCLUB_MARKET_COACH");
        buy.set_num("coach_id", id).set_text("use_pes_point", "NO");
        assert_eq!(send(&s, buy).text("result"), Some("NOERR"));
        assert_eq!(available(id).as_deref(), Some("NO"));
    }
}

/// On the wire, PES 2018's market agents are PES 2017's flat tiles, and its
/// replies carry only the names its decoders read.
#[test]
fn pes_2018_market_agents_reach_the_wire_in_its_own_shape() {
    use pes_era_keyvalue::pes2018_reply::conform_for;
    let (s, _) = service(Gen::Pes2018, CardEconomy::default());
    let wire = |m: KvMessage| conform_for(Title::Pes2018, &send(&s, m));
    let list = wire(request("CMD_GET_MYCLUB_MARKET_AGENTLIST"));
    let tile = &list.list("market_agent_list").expect("agents")[0];
    assert!(tile.num("agent_id").is_some() && tile.text("name").is_some());
    assert!(tile.get("agent").is_none() && list.get("agent_end_time").is_none());
    let mut buy = request("CMD_BUY_MYCLUB_MARKET_AGENT");
    buy.set_num("agent_id", tile.num("agent_id").unwrap())
        .set_text("use_pes_point", "NO");
    let bought = wire(buy);
    assert_eq!(bought.text("result"), Some("NOERR"));
    assert!(bought.num("gp").is_some() && bought.num("lose_pes_point").is_some());
    let owned = wire(request("CMD_GET_MYCLUB_AGENTLIST"));
    assert_eq!(owned.list("agent_list").unwrap()[0].num("count"), Some(1));
    let mut use_it = request("CMD_USE_MYCLUB_AGENT");
    use_it.set_num("agent_id", tile.num("agent_id").unwrap());
    let used = wire(use_it);
    assert_eq!(used.text("result"), Some("NOERR"));
    let card = used.record("gameplayer").expect("one drawn player");
    assert!(card.num("gameplayer_id").is_some());
    assert!(used.get("gameplayer_list").is_none());
}

/// PES 2019 and PES 2020 market tiles carry every scalar the agent decoder
/// reads, `type` among them: the client resolves the type name through a
/// fixed table of four (READ, PES 2019 decoder `0x14fe4ad67`).
#[test]
fn pes_2019_market_agents_carry_the_decoders_scalars() {
    for gen in [Gen::Pes2019, Gen::Pes2020] {
        let (s, _) = service(gen, CardEconomy::default());
        let list = ask(&s, "CMD_GET_MYCLUB_MARKET_AGENTLIST");
        let m = &list.list("market_agent_list").expect("agents")[0];
        let a = m.record("agent").expect("an agent record");
        assert!(["TA_SINGLE", "SA_SINGLE", "SA_COMP_BOX", "SA_RANDOM_BOX"]
            .contains(&a.text("type").expect("a type")));
        assert!(a.text("name_jp").is_some(), "name_jp");
        for k in [
            "target_level",
            "bgm_id",
            "uniform",
            "token_list_num",
            "get_player_num",
        ] {
            assert!(a.num(k).is_some(), "{k}");
        }
        assert!(m.num("agent_end_time").is_some() && m.num("agent_token_end_time").is_some());
    }
}

fn numbers(m: &KvMessage, key: &str) -> Vec<i64> {
    m.array(key)
        .unwrap_or_else(|| panic!("{key} is an array"))
        .iter()
        .map(|v| match v {
            pes_proto::KvValue::Number(n) => *n,
            other => panic!("{key} holds a number, not {other:?}"),
        })
        .collect()
}

/// PES 2019's decoder (`0x14fb1d920`) copies `main.rate_table` and
/// `main.rate_player_num` as integer arrays; a reply without them left the
/// Signing Conditions screen dividing unset values. Five entries, shares that
/// add up to the whole, and a player count for the entries that have a share.
#[test]
fn the_pes_2019_draw_rate_is_the_arrays_its_decoder_reads() {
    for gen in [Gen::Pes2019] {
        let (s, _) = service(gen, CardEconomy::default());
        let mut m = request("CMD_GET_MYCLUB_AGENT_DRAW_RATE");
        m.set_num("agent_id", 1);
        let reply = send(&s, m);
        assert_eq!(reply.text("result"), Some("NOERR"));
        let main = reply.record("main").expect("main");
        let rates = numbers(main, "rate_table");
        let players = numbers(main, "rate_player_num");
        assert_eq!(rates.len(), 5);
        assert_eq!(players.len(), 5);
        assert_eq!(rates.iter().sum::<i64>(), 100_000);
        assert!(rates.iter().all(|r| *r >= 0 && r % 100 == 0));
        for (r, n) in rates.iter().zip(&players) {
            assert!(*r == 0 || *n > 0, "a share needs players to draw");
        }
        assert!(reply.get("sub1").is_none() && reply.get("sub2").is_none());
        assert!(main.get("rate_table").is_some());

        let mut unknown = request("CMD_GET_MYCLUB_AGENT_DRAW_RATE");
        unknown.set_num("agent_id", 999);
        assert_eq!(send(&s, unknown).text("result"), Some("ERR_REFUSED"));
    }
}

/// PES 2019's decoder (`0x150278cb0`) reads `overall`, `management`,
/// `adaptability_rate` (integers) and `is_use_variable_formation` (text) from
/// every market manager beside `coach_id`, `gp`, `pes_point`, `is_locked`.
#[test]
fn the_pes_2019_market_manager_carries_the_fields_its_decoder_reads() {
    let (s, _) = service(Gen::Pes2019, CardEconomy::default());
    let list = ask(&s, "CMD_GET_MYCLUB_MARKET_COACHLIST");
    let offers = list.list("market_coach_list").expect("managers");
    assert!(!offers.is_empty());
    for o in offers {
        for key in [
            "coach_id",
            "gp",
            "pes_point",
            "overall",
            "management",
            "adaptability_rate",
        ] {
            assert!(o.num(key).is_some(), "{key}");
        }
        for key in ["is_locked", "is_use_variable_formation"] {
            assert_eq!(o.text(key), Some("NO"), "{key}");
        }
    }
    assert!(list.num("now_time").is_some() && list.num("end_time").is_some());
}

fn tuned(
    gp: Option<i64>,
    draws: Option<i64>,
) -> pes_era_keyvalue::pes2017_myclub_tuning::CardAgentTuning {
    pes_era_keyvalue::pes2017_myclub_tuning::CardAgentTuning {
        gp,
        draws,
        ..Default::default()
    }
}

fn market_tile(s: &Pes2021Profile) -> Option<KvMessage> {
    ask(s, "CMD_GET_MYCLUB_MARKET_AGENTLIST")
        .list("market_agent_list")
        .and_then(|l| l.first().cloned())
}

/// A tuned price is what the market lists and what buying (PES 2017, PES
/// 2018) or using (PES 2019) charges, and clearing it returns the
/// configured one.
#[test]
fn a_tuned_agent_price_is_listed_and_charged_and_clearing_it_restores_the_configured_one() {
    for gen in GENS {
        let (s, _, source) = tunable_service(gen, CardEconomy::default());
        let base = CardEconomy::default().agents[0].gp;
        let before = gp(&s);
        source
            .tuning()
            .replace(std::collections::BTreeMap::from([(
                1,
                tuned(Some(777), None),
            )]))
            .unwrap();
        let tile = market_tile(&s).expect("still offered");
        assert_eq!(tile.num("gp"), Some(777), "{gen:?}");
        let id = if gen.flat_agents() {
            tile.num("agent_id").unwrap()
        } else {
            tile.record("agent").unwrap().num("agent_id").unwrap()
        };
        let mut action = request(if gen.flat_agents() {
            "CMD_BUY_MYCLUB_MARKET_AGENT"
        } else {
            "CMD_USE_MYCLUB_AGENT"
        });
        action
            .set_num("agent_id", id)
            .set_text("use_pes_point", "NO");
        assert_eq!(send(&s, action).num("gp"), Some(before - 777), "{gen:?}");
        source
            .tuning()
            .replace(std::collections::BTreeMap::new())
            .unwrap();
        assert_eq!(market_tile(&s).unwrap().num("gp"), Some(base));
    }
}

/// Off, a window that has not opened and one that has closed each take the
/// agent off the market and refuse buying or using it; an open window is
/// told to the client as `agent_end_time`.
#[test]
fn an_off_agent_or_one_outside_its_window_is_not_offered_or_sold() {
    use pes_era_keyvalue::pes2017_myclub_tuning::CardAgentTuning;
    use pes_era_keyvalue::pes2021_myclub_tuning::Window;
    let set = |source: &pes_era_keyvalue::pes2017_myclub::CardSource, t: CardAgentTuning| {
        source
            .tuning()
            .replace(std::collections::BTreeMap::from([(1, t)]))
            .unwrap()
    };
    for gen in [Gen::Pes2017, Gen::Pes2019] {
        let (s, _, source) = tunable_service(gen, CardEconomy::default());
        let act = |s: &Pes2021Profile| {
            let mut m = request(if gen.flat_agents() {
                "CMD_BUY_MYCLUB_MARKET_AGENT"
            } else {
                "CMD_USE_MYCLUB_AGENT"
            });
            m.set_num("agent_id", 1).set_text("use_pes_point", "NO");
            send(s, m).text("result").map(str::to_string)
        };
        for closed in [
            CardAgentTuning {
                off: true,
                ..Default::default()
            },
            CardAgentTuning {
                window: Some(Window {
                    opens: Some(i64::MAX - 1),
                    closes: None,
                }),
                ..Default::default()
            },
            CardAgentTuning {
                window: Some(Window {
                    opens: None,
                    closes: Some(1),
                }),
                ..Default::default()
            },
        ] {
            set(&source, closed);
            assert!(market_tile(&s).is_none(), "{gen:?}: not listed");
            assert_eq!(act(&s).as_deref(), Some("ERR_REFUSED"), "{gen:?}");
        }
        let ends = 4_070_908_800;
        set(
            &source,
            CardAgentTuning {
                window: Some(Window {
                    opens: Some(1),
                    closes: Some(ends),
                }),
                ..Default::default()
            },
        );
        let listed = ask(&s, "CMD_GET_MYCLUB_MARKET_AGENTLIST");
        let tile = &listed.list("market_agent_list").unwrap()[0];
        if !gen.flat_agents() {
            assert_eq!(tile.num("agent_end_time"), Some(ends));
        }
        assert_eq!(act(&s).as_deref(), Some("NOERR"), "{gen:?}");
    }
}

/// An agent bought while it was on the market can still be used after it
/// is turned off (PES 2017, PES 2018: the price was paid at the purchase).
#[test]
fn a_held_flat_agent_stays_usable_after_it_is_turned_off() {
    let (s, _, source) = tunable_service(Gen::Pes2017, CardEconomy::default());
    let mut buy = request("CMD_BUY_MYCLUB_MARKET_AGENT");
    buy.set_num("agent_id", 1).set_text("use_pes_point", "NO");
    assert_eq!(send(&s, buy).text("result"), Some("NOERR"));
    source
        .tuning()
        .replace(std::collections::BTreeMap::from([(
            1,
            pes_era_keyvalue::pes2017_myclub_tuning::CardAgentTuning {
                off: true,
                ..Default::default()
            },
        )]))
        .unwrap();
    let mut use_it = request("CMD_USE_MYCLUB_AGENT");
    use_it.set_num("agent_id", 1);
    assert_eq!(send(&s, use_it).text("result"), Some("NOERR"));
}

/// Draws per use apply to the paying titles only.
#[test]
fn tuned_draws_apply_to_pes_2019_and_flat_agents_still_draw_one() {
    for (gen, want) in [(Gen::Pes2019, 3), (Gen::Pes2017, 1)] {
        let (s, _, source) = tunable_service(gen, CardEconomy::default());
        source
            .tuning()
            .replace(std::collections::BTreeMap::from([(
                1,
                tuned(None, Some(3)),
            )]))
            .unwrap();
        let mut buy = request("CMD_BUY_MYCLUB_MARKET_AGENT");
        buy.set_num("agent_id", 1).set_text("use_pes_point", "NO");
        if gen.flat_agents() {
            send(&s, buy);
        }
        let before = card_ids(&s).len();
        let mut use_it = request("CMD_USE_MYCLUB_AGENT");
        use_it
            .set_num("agent_id", 1)
            .set_text("use_pes_point", "NO");
        assert_eq!(send(&s, use_it).text("result"), Some("NOERR"));
        assert_eq!(card_ids(&s).len(), before + want, "{gen:?}");
    }
}
