//! The online competition (`COMPLG`) and event (`COMPEV`) commands of PES 2018,
//! PES 2019 and PES 2020, held against the whole chain of each title.
//!
//! READ from the clients' images (strings of the script table): PES 2018 and
//! PES 2019 carry the `Online/Compe` scripts (entry, main, match, sub) and the
//! myClub `Online/MyClub/EvCompe` event scripts. PES 2020 carries only the
//! event scripts and `Online/Event/EventCategoryList`; its schema has no
//! `COMPLG` request, so the competition league does not exist there.

use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_era_keyvalue::service::ContextHandler;
use pes_era_keyvalue::svrlist::{GateServer, ServerListReply};
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, Title};

const SCHEMA_2018: &str = include_str!("../../../corpus/pes2018/reference/command-schema.txt");
const SCHEMA_2019: &str = include_str!("../../../corpus/pes2019/reference/command-schema.txt");
const SCHEMA_2020: &str = include_str!("../../../corpus/pes2020/reference/command-schema.txt");

fn config() -> Pes2021Config {
    Pes2021Config {
        server_list: Some(ServerListReply::new(vec![GateServer::new(
            Context::Gate,
            "GATE",
            "127.0.0.1",
            10000,
        )])),
        ..Pes2021Config::default()
    }
}

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command)
        .set_num(envelope::RQID, 7)
        .set_text("svrtype", "MENU")
        .set_text("client", "NETCLIENT")
        .set_num("pid", 1);
    m
}

fn commands(schema: &str, needle: &str) -> Vec<String> {
    schema
        .lines()
        .filter(|l| l.starts_with("CMD_") && l.contains(needle))
        .map(|l| l.trim().to_string())
        .collect()
}

fn ask(title: Title, m: &KvMessage) -> Option<KvMessage> {
    let p = profile(title, &config());
    p.handler().answer(m)
}

#[test]
fn every_complg_command_of_2018_and_2019_is_answered() {
    for (title, schema) in [(Title::Pes2018, SCHEMA_2018), (Title::Pes2019, SCHEMA_2019)] {
        let names = commands(schema, "_COMPLG");
        assert!(names.len() >= 25, "{title:?}: {}", names.len());
        for name in names {
            let reply =
                ask(title, &request(&name)).unwrap_or_else(|| panic!("{title:?} {name}: no reply"));
            assert!(reply.text(envelope::RESULT).is_some(), "{title:?} {name}");
        }
    }
}

#[test]
fn the_competition_list_is_empty_until_an_operator_defines_one() {
    for title in [Title::Pes2018, Title::Pes2019] {
        let mut list = request("CMD_GET_COMPLG_LIST");
        list.set_text("compe_list_kind", "NOW_PLAY")
            .set_text("compe_kind", "ALL")
            .set_text("compe_mode", "NORMAL");
        let reply = ask(title, &list).expect("list answered");
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"), "{title:?}");
        assert_eq!(reply.num("compe_num"), Some(0), "{title:?}");
    }
}

#[test]
fn every_compev_command_of_2018_to_2020_is_answered() {
    for (title, schema) in [
        (Title::Pes2018, SCHEMA_2018),
        (Title::Pes2019, SCHEMA_2019),
        (Title::Pes2020, SCHEMA_2020),
    ] {
        let names = commands(schema, "_COMPEV");
        assert!(names.len() >= 8, "{title:?}: {}", names.len());
        for name in names {
            let reply =
                ask(title, &request(&name)).unwrap_or_else(|| panic!("{title:?} {name}: no reply"));
            assert!(reply.text(envelope::RESULT).is_some(), "{title:?} {name}");
        }
    }
}

#[test]
fn pes2020_has_no_competition_league_request() {
    assert!(commands(SCHEMA_2020, "_COMPLG").is_empty());
}
