//! PES 2015's and PES 2016's myClub cards through the profile a real client
//! of the title runs: a starter squad, the manager lists, the market agents
//! and a signing, in the record shapes each title's own decoders read
//! (`corpus/pes2015/reference/command-schema.txt`,
//! `corpus/pes2016/reference/command-schema.txt`). The catalogue is built from
//! a synthetic database laid out as each install is; nothing from the games
//! is in the tree.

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

fn catalogue(gen: Gen) -> Arc<Catalogue> {
    use pes_gamedata::pes2017::fixture::files_with;
    let db = match gen {
        Gen::Pes2015 => pes_gamedata::pes2015::parse(&files_with(
            4,
            22,
            pes_gamedata::pes2015::PLAYER_RECORD,
            0x00,
            0x84,
        )),
        _ => pes_gamedata::pes2016::parse(&files_with(
            4,
            22,
            pes_gamedata::pes2016::PLAYER_RECORD,
            0x04,
            0x88,
        )),
    }
    .expect("parses");
    Arc::new(
        Catalogue::build_for(gen, &db)
            .expect("builds")
            .with_terms(CardEconomy::default()),
    )
}

fn service(gen: Gen) -> (Pes2021Profile, PlayerSettings) {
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
    let config = Pes2021Config {
        settings: store.clone(),
        myclub_cards: Some(pes_era_keyvalue::pes2017_myclub::CardSource::ready(
            catalogue(gen),
        )),
        ..Default::default()
    };
    let service = profile(title, &config);
    config.accounts.remember_steam_id(&steam_id().to_string());
    let mut login = request("CMD_LOGIN");
    login.set_text("username", &format!("{:x}", steam_id()));
    service.handler().answer(&login);
    (service, store)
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

const BOTH: [Gen; 2] = [Gen::Pes2015, Gen::Pes2016];

#[test]
fn a_club_holds_a_starter_squad_in_each_titles_card_shape() {
    for gen in BOTH {
        let (s, store) = service(gen);
        let cards = ask(&s, "CMD_GET_MYCLUB_GAMEPLAYERLIST");
        assert_eq!(cards.text("result"), Some("NOERR"), "{gen:?}");
        let list = cards.list("gameplayer_list").expect("cards");
        assert_eq!(list.len(), SQUAD_SIZE, "{gen:?}");
        for card in list {
            assert!(card.num("gameplayer_id").is_some_and(|n| n > 0));
            assert!(card.get("gameplayer_unique_id").is_none());
            assert!(card.get("default_overall").is_none());
            // PES 2015 reads `overall` and no `level_info`; PES 2016 the
            // reverse, as PES 2017.
            assert_eq!(
                card.get("overall").is_some(),
                gen == Gen::Pes2015,
                "{gen:?}"
            );
            assert_eq!(card.record("level_info").is_some(), gen == Gen::Pes2016);
        }
        let key = gen.cards_key();
        assert!(store.get(pid_of(gen.title()), key).is_some(), "{key}");
        assert!(store
            .get(pid_of(gen.title()), "pes2017.myclub.cards")
            .is_none());
    }
}

#[test]
fn the_manager_lists_carry_the_titles_columns() {
    for gen in BOTH {
        let (s, _) = service(gen);
        let held = ask(&s, "CMD_GET_MYCLUB_COACHLIST");
        let coach = &held.list("coach_list").expect("a manager")[0];
        assert!(coach.num("coach_id").is_some());
        assert!(coach.num("overall").is_some_and(|n| n > 0));
        assert!(coach.num("management").is_some_and(|n| n > 0));
        // PES 2015's list has no adaptability columns.
        assert_eq!(coach.get("adaptability").is_some(), gen == Gen::Pes2016);
        assert!(coach.get("coach_unique_id").is_none());

        let offers = ask(&s, "CMD_GET_MYCLUB_DEFAULT_COACHLIST");
        assert!(!offers
            .list("default_coach_list")
            .expect("offers")
            .is_empty());
        let market = ask(&s, "CMD_GET_MYCLUB_MARKET_COACHLIST");
        let tiles = market.list("market_coach_list").expect("market");
        assert!(!tiles.is_empty());
        assert!(tiles[0].num("overall").is_some() && tiles[0].num("management").is_some());
    }
}

#[test]
fn the_squad_names_its_manager_as_the_titles_decoder_reads_it() {
    for gen in BOTH {
        let (s, _) = service(gen);
        ask(&s, "CMD_GET_MYCLUB_GAMEPLAYERLIST");
        let squads = ask(&s, "CMD_GET_MYCLUB_SQUADLIST");
        let squad = &squads.list("squad_list").expect("one squad")[0];
        assert_eq!(
            squad.list("member_list").expect("members").len(),
            SQUAD_SIZE
        );
        if gen == Gen::Pes2015 {
            assert!(squad.num("coach_id").is_some_and(|n| n > 0));
        } else {
            assert!(squad.get("coach_id_list").is_some());
        }
        let main = ask(&s, "CMD_GET_MYCLUB_MAIN_SQUAD");
        assert_eq!(
            main.list("gameplayer_list").expect("cards").len(),
            SQUAD_SIZE
        );
        if gen == Gen::Pes2015 {
            let coach = main
                .record("coach")
                .expect("PES 2015 reads one coach record");
            assert!(coach.num("management").is_some());
        } else {
            assert_eq!(main.num("coach_list_num"), Some(1));
        }
    }
}

#[test]
fn an_agent_is_listed_bought_and_used_for_a_new_player() {
    for gen in BOTH {
        let (s, _) = service(gen);
        let before = ask(&s, "CMD_GET_MYCLUB_USER_INFO").num("gp").expect("gp");
        let market = ask(&s, "CMD_GET_MYCLUB_MARKET_AGENTLIST");
        let tiles = market.list("market_agent_list").expect("agents");
        assert!(!tiles.is_empty(), "{gen:?}: the agent list is not empty");
        let tile = &tiles[0];
        assert!(tile.text("name_jp").is_some());
        // READ: the decoders take `rate` as a record holding `rate_table`; a bare
        // number there ended PES 2015's client right after the reply.
        let rate = tile.record("rate").expect("rate is a record");
        assert_eq!(rate.get("rate_table").map(|_| ()), Some(()), "{gen:?}");
        assert!(tile.get("rate_table").is_none(), "{gen:?}");
        // The Top Agent list filters on the text `type`; `rarity` is a number.
        let want = if gen == Gen::Pes2016 { "TOP" } else { "PAY" };
        assert_eq!(tile.text("type"), Some(want), "{gen:?}");
        assert_eq!(tile.num("rarity"), Some(0), "{gen:?}");
        let (agent_id, price) = (
            tile.num("agent_id").expect("an id"),
            tile.num("gp").expect("a price"),
        );

        let mut buy = request("CMD_BUY_MYCLUB_MARKET_AGENT");
        buy.set_num("agent_id", agent_id)
            .set_text("use_pes_point", "NO");
        let bought = send(&s, buy);
        assert_eq!(bought.text("result"), Some("NOERR"), "{gen:?}");
        assert_eq!(bought.num("gp"), Some(before - price));
        let held = ask(&s, "CMD_GET_MYCLUB_AGENTLIST");
        let row = &held.list("agent_list").expect("held agents")[0];
        assert_eq!(row.num("count"), Some(1));
        assert!(row.text("name_jp").is_some());

        let mut use_it = request("CMD_USE_MYCLUB_AGENT");
        if gen == Gen::Pes2015 {
            // OBSERVED: PES 2015 names the agent in an `agent_list` of ids.
            use_it
                .set_num_array("agent_list", &[agent_id])
                .set_num("agent_list_num", 1);
        } else {
            use_it.set_num("agent_id", agent_id);
        }
        let used = send(&s, use_it);
        assert_eq!(used.text("result"), Some("NOERR"), "{gen:?}");
        let drawn = used.record("gameplayer").expect("the signed player");
        assert!(drawn.num("gameplayer_id").is_some_and(|n| n > 0));
        assert_eq!(drawn.get("overall").is_some(), gen == Gen::Pes2015);
        let cards = ask(&s, "CMD_GET_MYCLUB_GAMEPLAYERLIST");
        assert_eq!(cards.list("gameplayer_list").unwrap().len(), SQUAD_SIZE + 1);
    }
}

#[test]
fn a_vs_com_opponent_carries_the_match_length_and_the_home_name() {
    for gen in BOTH {
        let (s, _) = service(gen);
        let opponent = ask(&s, "CMD_GET_MYCLUB_VSCOM_OPPONENT");
        assert_eq!(opponent.text("result"), Some("NOERR"), "{gen:?}");
        // READ in PES 2015's decoder: a top-level number and a record whose
        // `name` heads the HOME side on the matchmaking screen.
        assert_eq!(opponent.num("gametime"), Some(5), "{gen:?}");
        let name = opponent.record("pes_pname").and_then(|p| p.text("name"));
        assert_eq!(name, opponent.text("team_name"), "{gen:?}");
    }
}
