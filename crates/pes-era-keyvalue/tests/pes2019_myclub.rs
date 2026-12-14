//! PES 2019's and PES 2020's myClub cards through the profile a real client
//! of the title runs: the starter squad a club is given on its first myClub
//! read, and the card, manager and squad lists that read it. Before this the
//! three lists were empty and the client left myClub on its own (OBSERVED on
//! PES 2019, 2026-10-21). The catalogue is built from a synthetic database;
//! nothing from the game is in the tree.

use std::sync::Arc;

use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2017_myclub::{Catalogue, Gen, SQUAD_SIZE};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config, Pes2021Profile};
use pes_era_keyvalue::pes2021_myclub::{SQUADS_KEY_2019, TEAM_KEY};
use pes_era_keyvalue::player_settings::{self, PlayerSettings};
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::{KvMessage, Title};

/// The account's low Steam id bits, which each title salts into its own pid
/// (`pes_era_keyvalue::account::title_pid`).
const PLATFORM: i64 = 141458799;

fn pid_of(title: Title) -> i64 {
    pes_era_keyvalue::account::title_pid(title, &steam_id(PLATFORM).to_string())
        .expect("a platform id")
}

fn steam_id(low: i64) -> u64 {
    0x0110_0001_0000_0000 | low as u64
}

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command)
        .set_num(envelope::RQID, 1);
    m
}

fn catalogue(gen: Gen) -> Arc<Catalogue> {
    let files = match gen {
        Gen::Pes2020 => pes_gamedata::pes2020::fixture::files(4, 22),
        _ => pes_gamedata::pes2019::fixture::files(4, 22),
    };
    let db = match gen {
        Gen::Pes2020 => pes_gamedata::pes2020::parse(&files),
        _ => pes_gamedata::pes2019::parse(&files),
    }
    .expect("parses");
    Arc::new(Catalogue::build_for(gen, &db).expect("builds"))
}

fn settings(title: Title) -> PlayerSettings {
    let s = PlayerSettings::default();
    s.save(
        pid_of(title),
        TEAM_KEY,
        player_settings::fields(&[
            ("team_name", "ANDERLECHT".into()),
            ("base_team_id", "174".into()),
        ]),
    );
    s
}

fn logged_in(title: Title, config: &Pes2021Config) -> Pes2021Profile {
    let service = profile(title, config);
    config
        .accounts
        .remember_steam_id(&steam_id(PLATFORM).to_string());
    let mut login = request("CMD_LOGIN");
    login.set_text("username", &format!("{:x}", steam_id(PLATFORM)));
    service.handler().answer(&login);
    service
}

fn ask(service: &Pes2021Profile, command: &str) -> KvMessage {
    service
        .handler()
        .answer(&request(command))
        .unwrap_or_else(|| panic!("{command} answered"))
}

#[test]
fn the_lists_pes2019_left_empty_hold_a_starter_squad() {
    let settings = settings(Title::Pes2019);
    let config = Pes2021Config {
        settings: settings.clone(),
        myclub_cards: Some(pes_era_keyvalue::pes2017_myclub::CardSource::ready(
            catalogue(Gen::Pes2019),
        )),
        ..Default::default()
    };
    let service = logged_in(Title::Pes2019, &config);

    let cards = ask(&service, "CMD_GET_MYCLUB_GAMEPLAYERLIST");
    assert_eq!(cards.text("result"), Some("NOERR"));
    let list = cards.list("gameplayer_list").expect("cards");
    assert_eq!(list.len(), SQUAD_SIZE);
    assert_eq!(cards.num("gameplayer_list_num"), Some(SQUAD_SIZE as i64));
    assert!(cards.num("gameplayer_list_max").is_some_and(|n| n > 0));
    for card in list {
        assert!(card.num("gameplayer_unique_id").is_some_and(|n| n > 0));
        assert_eq!(
            card.num("gameplayer_unique_id"),
            card.num("gameplayer_id"),
            "a club holds one card per player"
        );
        assert_eq!(card.text("default_rarity"), Some("PLAYER_RARITY_WHITE"));
        assert!(card.num("default_overall").is_some());
    }

    let coaches = ask(&service, "CMD_GET_MYCLUB_COACHLIST");
    assert_eq!(coaches.num("coach_list_num"), Some(1));
    let coach = &coaches.list("coach_list").expect("a manager")[0];
    assert_eq!(coach.num("coach_unique_id"), coach.num("coach_id"));
    assert!(coach.num("coach_id").is_some_and(|n| n > 0));

    let squads = ask(&service, "CMD_GET_MYCLUB_SQUADLIST");
    assert_eq!(squads.num("squad_list_num"), Some(1));
    assert_eq!(squads.num("main_squad_id"), Some(1));
    assert_eq!(squads.num("cloud_squad_id"), Some(1));
    let squad = &squads.list("squad_list").expect("one squad")[0];
    assert_eq!(squad.text("name"), Some("ANDERLECHT"));
    let members = squad.list("member_list").expect("members");
    assert_eq!(members.len(), SQUAD_SIZE);
    assert!(members[0].num("gameplayer_unique_id").is_some());
    assert_eq!(
        members[0].text("default_rarity"),
        Some("PLAYER_RARITY_WHITE")
    );
    assert!(squad.get("coach_unique_id_list").is_some());

    let main = ask(&service, "CMD_GET_MYCLUB_MAIN_SQUAD");
    assert_eq!(
        main.list("gameplayer_list").map(<[KvMessage]>::len),
        Some(SQUAD_SIZE)
    );
    assert_eq!(main.num("coach_list_num"), Some(1));

    // No scouts field in PES 2019's user info; the base club is one its own
    // database holds.
    let info = ask(&service, "CMD_GET_MYCLUB_USER_INFO");
    assert!(info.get("scout_agent_max").is_none());
    let base = info.num("base_team_id").expect("a base club");
    assert!(config
        .myclub_cards
        .as_ref()
        .expect("cards")
        .get()
        .expect("loaded")
        .clubs
        .contains_key(&base));

    // Asked again, the same cards: the grant is once.
    assert_eq!(
        ask(&service, "CMD_GET_MYCLUB_GAMEPLAYERLIST").list("gameplayer_list"),
        Some(list)
    );

    // Stored under PES 2019's own keys.
    assert!(settings
        .get(pid_of(Title::Pes2019), "pes2019.myclub.cards")
        .is_some());
    assert!(settings
        .get(pid_of(Title::Pes2019), SQUADS_KEY_2019)
        .is_some());
    assert!(settings
        .get(pid_of(Title::Pes2019), "pes2017.myclub.cards")
        .is_none());
}

#[test]
fn a_vs_com_opponent_is_made_of_cards_the_client_can_resolve() {
    let config = Pes2021Config {
        settings: settings(Title::Pes2019),
        myclub_cards: Some(pes_era_keyvalue::pes2017_myclub::CardSource::ready(
            catalogue(Gen::Pes2019),
        )),
        ..Default::default()
    };
    let service = logged_in(Title::Pes2019, &config);
    let opponent = ask(&service, "CMD_GET_MYCLUB_VSCOM_OPPONENT");
    let team = opponent.record("team_data").expect("the opponent's squad");
    let members = team.list("member_list").expect("members");
    assert_eq!(members.len(), SQUAD_SIZE);
    assert!(members[0].num("gameplayer_unique_id").is_some());
}

#[test]
fn pes2020_has_its_own_keys() {
    let settings = settings(Title::Pes2020);
    let config = Pes2021Config {
        settings: settings.clone(),
        myclub_cards: Some(pes_era_keyvalue::pes2017_myclub::CardSource::ready(
            catalogue(Gen::Pes2020),
        )),
        ..Default::default()
    };
    let service = logged_in(Title::Pes2020, &config);
    let cards = ask(&service, "CMD_GET_MYCLUB_GAMEPLAYERLIST");
    assert_eq!(
        cards.list("gameplayer_list").map(<[KvMessage]>::len),
        Some(SQUAD_SIZE)
    );
    assert!(settings
        .get(pid_of(Title::Pes2020), "pes2020.myclub.cards")
        .is_some());
    assert!(settings
        .get(pid_of(Title::Pes2020), "pes2019.myclub.cards")
        .is_none());
}

#[test]
fn a_catalogue_built_for_another_title_is_not_served() {
    let config = Pes2021Config {
        settings: settings(Title::Pes2020),
        myclub_cards: Some(pes_era_keyvalue::pes2017_myclub::CardSource::ready(
            catalogue(Gen::Pes2019),
        )),
        ..Default::default()
    };
    let service = logged_in(Title::Pes2020, &config);
    let cards = ask(&service, "CMD_GET_MYCLUB_GAMEPLAYERLIST");
    assert!(cards.list("gameplayer_list").is_none());
}

#[test]
fn a_player_with_no_club_is_sent_to_club_creation_and_gets_cards_after() {
    // No club saved: each title has its own pid, so a club made in another
    // title is not this one's.
    let config = Pes2021Config {
        settings: PlayerSettings::default(),
        myclub_cards: Some(pes_era_keyvalue::pes2017_myclub::CardSource::ready(
            catalogue(Gen::Pes2019),
        )),
        ..Default::default()
    };
    let service = logged_in(Title::Pes2019, &config);
    let info = ask(&service, "CMD_GET_MYCLUB_USER_INFO");
    assert_eq!(info.text("result"), Some("NOERR"));
    assert_eq!(info.text("progress_status"), Some("PROGRESS_CREATE_TEAM"));
    assert_eq!(info.num("gp"), Some(0));
    assert!(info.get("team_name").is_none());
    assert_eq!(
        ask(&service, "CMD_GET_MYCLUB_GAMEPLAYERLIST").num("gameplayer_list_num"),
        Some(0)
    );

    // The client stores the club at its name step, before the offers
    // (OBSERVED, PES 2019 and 2020).
    let mut name = request("CMD_SET_MYCLUB_TEAM_NAME");
    name.set_text("team_name", "REVO FC")
        .set_text("team_name_short", "REV");
    service.handler().answer(&name).expect("answered");

    let coaches = ask(&service, "CMD_GET_MYCLUB_DEFAULT_COACHLIST");
    let offered = coaches.list("default_coach_list").expect("managers");
    assert!(!offered.is_empty());
    assert_eq!(
        coaches.num("default_coach_list_num"),
        Some(offered.len() as i64)
    );
    let coach = offered
        .last()
        .and_then(|c| c.num("coach_id"))
        .expect("an id");
    let rentals = ask(&service, "CMD_GET_MYCLUB_DEFAULT_RENTAL_GAMEPLAYERLIST");
    let loans = rentals
        .list("rental_gameplayer_list")
        .expect("loan players");
    assert!(!loans.is_empty());
    let loan = loans[0].record("gameplayer").expect("a card");
    assert_eq!(loan.text("is_rental"), Some("YES"));
    let rental = loan.num("gameplayer_id").expect("an id");

    let mut create = request("CMD_CREATE_MYCLUB_TEAM");
    create
        .set_text("team_name", "REVO FC")
        .set_text("team_name_short", "REV")
        .set_num("base_team_id", 174)
        .set_num("coach_id", coach)
        .set_num("rental_gameplayer_id", rental);
    let created = service.handler().answer(&create).expect("answered");
    assert_eq!(created.text("result"), Some("NOERR"));

    let info = ask(&service, "CMD_GET_MYCLUB_USER_INFO");
    assert_eq!(info.text("team_name"), Some("REVO FC"));
    assert_eq!(
        info.text("progress_status"),
        Some("PROGRESS_CONTINUE_MYCLUB")
    );
    let held = ask(&service, "CMD_GET_MYCLUB_GAMEPLAYERLIST");
    let held = held.list("gameplayer_list").expect("cards");
    assert!(held.len() >= SQUAD_SIZE);
    assert!(held.iter().any(|c| c.num("gameplayer_id") == Some(rental)));
    let managers = ask(&service, "CMD_GET_MYCLUB_COACHLIST");
    assert_eq!(
        managers.list("coach_list").expect("a manager")[0].num("coach_id"),
        Some(coach)
    );
}

/// A lazy source builds nothing until asked, builds once however often it is
/// asked, and a prefetch is claimed by one caller only.
#[test]
fn a_lazy_card_source_loads_on_first_use_and_once() {
    use pes_era_keyvalue::pes2017_myclub::CardSource;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let built = Arc::new(AtomicUsize::new(0));
    let counted = built.clone();
    let source = CardSource::lazy(Gen::Pes2019, move || {
        counted.fetch_add(1, Ordering::SeqCst);
        let catalogue = catalogue(Gen::Pes2019);
        Ok(Arc::try_unwrap(catalogue).expect("one owner"))
    });
    assert_eq!(built.load(Ordering::SeqCst), 0, "not at construction");
    assert!(!source.is_loaded());
    assert_eq!(source.gen(), Gen::Pes2019, "the generation needs no load");
    assert!(source.claim_prefetch());
    assert!(!source.claim_prefetch(), "one prefetch");

    let first = source.get().expect("loads");
    let again = source.get().expect("loaded");
    assert!(Arc::ptr_eq(first, again));
    assert_eq!(built.load(Ordering::SeqCst), 1);
    assert!(source.is_loaded());
}

#[test]
fn a_card_source_that_fails_to_load_serves_none_and_does_not_retry() {
    use pes_era_keyvalue::pes2017_myclub::CardSource;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let tries = Arc::new(AtomicUsize::new(0));
    let counted = tries.clone();
    let source = CardSource::lazy(Gen::Pes2018, move || {
        counted.fetch_add(1, Ordering::SeqCst);
        Err("no database".into())
    });
    assert!(source.get().is_none());
    assert!(source.get().is_none());
    assert_eq!(tries.load(Ordering::SeqCst), 1);
}
