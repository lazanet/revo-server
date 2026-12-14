//! PES 2020 gate replies. PES 2020 is served by PES 2021's handlers; these pin
//! the places where its client reads something PES 2021's does not, and that
//! PES 2021's own replies were left alone.

use pes_era_keyvalue::gateinfo::{GateInfo, Versions};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_proto::{KvMessage, Title};

fn ask_with(title: Title, config: &Pes2021Config, fields: &[(&str, &str)]) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("rqid", 4)
        .set_text("svrtype", "GATE")
        .set_text("client", "NETCLIENT")
        .set_text("lang", "en");
    for (k, v) in fields {
        m.set_text(k, v);
    }
    profile(title, config).answer(&m)
}

fn ask(title: Title, command: &str) -> KvMessage {
    ask_with(title, &Pes2021Config::default(), &[("msg", command)])
}

#[test]
fn the_nation_list_carries_the_fields_pes_2020_reads() {
    // READ: PES 2020's decoder for the entry reads `is_gdpr` (schema
    // `CMD_GET_EULA_NATION_LIST`), not PES 2021's `has_area`/`privacy_kind`.
    let reply = ask(Title::Pes2020, "CMD_GET_EULA_NATION_LIST");
    assert_eq!(reply.text("result"), Some("NOERR"));
    let list = reply.list("nation_list").expect("a list");
    assert_eq!(reply.num("nation_list_num"), Some(list.len() as i64));
    for entry in list {
        assert!(entry.text("nation_code").is_some());
        assert!(entry.text("name").is_some());
        assert_eq!(entry.text("is_gdpr"), Some("NO"));
        assert!(entry.text("has_area").is_none());
    }
}

#[test]
fn pes_2021_keeps_its_own_nation_record() {
    let reply = ask(Title::Pes2021, "CMD_GET_EULA_NATION_LIST");
    let entry = &reply.list("nation_list").expect("a list")[0];
    assert!(entry.text("is_gdpr").is_none());
    assert_eq!(entry.text("has_area"), Some("NO"));
}

#[test]
fn the_gate_commands_of_the_first_session_are_answered() {
    for command in [
        "CMD_GET_URLLIST",
        "CMD_GET_SVRTIME",
        "CMD_GET_EULA_NATION_CODE",
        "CMD_GET_GLOBALINFOTITLELIST",
        "CMD_SEND_HEARTBEAT",
    ] {
        let reply = ask(Title::Pes2020, command);
        assert_eq!(reply.text("result"), Some("NOERR"), "{command}");
    }
}

#[test]
fn a_client_that_names_its_build_is_told_that_build() {
    // READ: the image is build 1.08.01. PES 2021's configured 1.07.02 would
    // be an older build than the client's own.
    let config = Pes2021Config {
        info: GateInfo::default().with_versions(Versions::pes2020()),
        ..Pes2021Config::default()
    };
    let reply = ask_with(
        Title::Pes2020,
        &config,
        &[
            ("msg", "CMD_GET_SVRVERSION"),
            ("patch_version", "1.08.01"),
            ("dlc_version", "0.00"),
            ("livedata_version", "0"),
        ],
    );
    assert_eq!(reply.text("result"), Some("NOERR"));
    assert_eq!(reply.text("version"), Some("1.08.01"));
    assert_eq!(reply.text("patch_version"), Some("1.08.01"));
    assert_eq!(reply.text("dlc_version"), Some("0.00"));
}

#[test]
fn a_client_that_names_none_is_told_pes_2020s_own_not_pes_2021s() {
    let config = Pes2021Config {
        info: GateInfo::default().with_versions(Versions::pes2020()),
        ..Pes2021Config::default()
    };
    let reply = ask_with(Title::Pes2020, &config, &[("msg", "CMD_GET_SVRVERSION")]);
    assert_eq!(reply.text("patch_version"), Some("1.08.01"));
    assert_eq!(reply.text("dlc_version"), Some("0.00"));
    assert_ne!(reply.text("version"), Some("1.07.02"));
}

#[test]
fn pes_2020_has_the_2021_vocabulary_and_not_pes_2019s() {
    // READ: no CMD_GET_PLAYERLIST, CMD_GET_GAMEPLAN or CMD_SET_GAMEPLAN in the
    // image (PES 2019 has all three), and the same identity record as PES 2021.
    let names = include_str!("../../../corpus/pes2020/reference/command-names.txt");
    for gone in ["CMD_GET_PLAYERLIST", "CMD_GET_GAMEPLAN", "CMD_SET_GAMEPLAN"] {
        assert!(!names.lines().any(|l| l == gone), "{gone}");
    }
    assert!(!Title::Pes2020.is_2017_dialect());
}
