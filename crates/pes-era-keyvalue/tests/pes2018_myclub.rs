//! PES 2018's myClub cards through the profile a real client of the title
//! runs, as the wire carries them: the starter squad a club is given on its
//! first myClub read, in PES 2017's record shape plus the fields PES 2018's
//! own decoders add (`corpus/pes2018/reference/command-schema.txt`). The
//! catalogue is built from a synthetic database laid out as PES 2018's install
//! is (PES 2017's record sizes); nothing from the game is in the tree.

use std::sync::Arc;

use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2017_myclub::{Catalogue, Gen, SQUAD_SIZE};
use pes_era_keyvalue::pes2018_reply::conform_for;
use pes_era_keyvalue::pes2021::{profile, Pes2021Config, Pes2021Profile};
use pes_era_keyvalue::pes2021_myclub::{SQUADS_KEY_2018, TEAM_KEY};
use pes_era_keyvalue::player_settings::{self, PlayerSettings};
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::{KvMessage, Title};

const PLATFORM: i64 = 141458799;

fn steam_id() -> u64 {
    0x0110_0001_0000_0000 | PLATFORM as u64
}

fn pid() -> i64 {
    pes_era_keyvalue::account::title_pid(Title::Pes2018, &steam_id().to_string())
        .expect("a platform id")
}

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command)
        .set_num(envelope::RQID, 1);
    m
}

fn catalogue() -> Arc<Catalogue> {
    let files = pes_gamedata::pes2018::parse(&pes_gamedata::pes2017::fixture::files(4, 22))
        .expect("parses");
    Arc::new(Catalogue::build_for(Gen::Pes2018, &files).expect("builds"))
}

fn settings() -> PlayerSettings {
    let s = PlayerSettings::default();
    s.save(
        pid(),
        TEAM_KEY,
        player_settings::fields(&[
            ("team_name", "ANDERLECHT".into()),
            ("base_team_id", "174".into()),
        ]),
    );
    s
}

fn logged_in(config: &Pes2021Config) -> Pes2021Profile {
    let service = profile(Title::Pes2018, config);
    config.accounts.remember_steam_id(&steam_id().to_string());
    let mut login = request("CMD_LOGIN");
    login.set_text("username", &format!("{:x}", steam_id()));
    service.handler().answer(&login);
    service
}

/// The reply as the wire carries it.
fn ask(service: &Pes2021Profile, command: &str) -> KvMessage {
    let reply = service
        .handler()
        .answer(&request(command))
        .unwrap_or_else(|| panic!("{command} answered"));
    conform_for(Title::Pes2018, &reply)
}

#[test]
fn a_club_holds_a_starter_squad_in_pes_2018_s_card_shape() {
    let settings = settings();
    let config = Pes2021Config {
        settings: settings.clone(),
        myclub_cards: Some(pes_era_keyvalue::pes2017_myclub::CardSource::ready(
            catalogue(),
        )),
        ..Default::default()
    };
    let service = logged_in(&config);

    let cards = ask(&service, "CMD_GET_MYCLUB_GAMEPLAYERLIST");
    assert_eq!(cards.text("result"), Some("NOERR"));
    let list = cards.list("gameplayer_list").expect("cards");
    assert_eq!(list.len(), SQUAD_SIZE);
    for card in list {
        assert!(card.num("gameplayer_id").is_some_and(|n| n > 0));
        assert!(card.num("default_overall").is_some());
        assert!(
            card.get("gameplayer_unique_id").is_none() && card.get("default_rarity").is_none(),
            "PES 2018's decoders do not read the unique id or the rarity"
        );
    }

    let coaches = ask(&service, "CMD_GET_MYCLUB_COACHLIST");
    assert_eq!(coaches.num("coach_list_num"), Some(1));
    let coach = &coaches.list("coach_list").expect("a manager")[0];
    assert_eq!(coach.num("coach_unique_id"), coach.num("coach_id"));
    // The screens draw Leadership, Management Skills and Adaptability from
    // these four, so a manager without them shows 0 in each column.
    for key in ["overall", "management", "adaptability", "adaptability_rate"] {
        assert!(
            coach.num(key).is_some_and(|n| n > 0),
            "{key} is sent on a held manager"
        );
    }

    let offers = ask(&service, "CMD_GET_MYCLUB_DEFAULT_COACHLIST");
    for offer in offers.list("default_coach_list").expect("managers") {
        for key in ["overall", "management", "adaptability", "adaptability_rate"] {
            assert!(
                offer.num(key).is_some_and(|n| n > 0),
                "{key} is sent on an offered manager"
            );
        }
    }

    let squads = ask(&service, "CMD_GET_MYCLUB_SQUADLIST");
    let squad = &squads.list("squad_list").expect("one squad")[0];
    let members = squad.list("member_list").expect("members");
    assert_eq!(members.len(), SQUAD_SIZE);
    assert!(members[0].get("gameplayer_unique_id").is_none());
    assert!(squad.get("coach_unique_id_list").is_some());

    // PES 2018 reads the scout slots, as PES 2017 does.
    let info = ask(&service, "CMD_GET_MYCLUB_USER_INFO");
    assert!(info.num("scout_agent_max").is_some_and(|n| n > 0));

    // Stored under PES 2018's own keys.
    assert!(settings.get(pid(), "pes2018.myclub.cards").is_some());
    assert!(settings.get(pid(), SQUADS_KEY_2018).is_some());
    assert!(settings.get(pid(), "pes2017.myclub.cards").is_none());
}
