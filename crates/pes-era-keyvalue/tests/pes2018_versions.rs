//! `CMD_GET_SVRVERSION` for PES 2018: the retail client reports patch 1.05.02
//! and data pack 4.01 (OBSERVED 2026-10-20), and must be told neither is
//! out of date. PES 2021's configured `1.07.02` / `7.00` would read as an
//! update.

use pes_era_keyvalue::gateinfo::{GateInfo, Versions};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_proto::{KvMessage, Title};

fn ask(client: &[(&str, &str)]) -> KvMessage {
    let config = Pes2021Config {
        info: GateInfo::default().with_versions(Versions::pes2018()),
        ..Pes2021Config::default()
    };
    let mut m = KvMessage::new();
    m.set_text("msg", "CMD_GET_SVRVERSION")
        .set_num("rqid", 3)
        .set_text("svrtype", "GATE")
        .set_text("client", "NETCLIENT");
    for (k, v) in client {
        m.set_text(k, v);
    }
    profile(Title::Pes2018, &config).answer(&m)
}

#[test]
fn a_client_that_names_its_build_is_told_that_build() {
    let reply = ask(&[
        ("patch_version", "1.05.02"),
        ("dlc_version", "4.01"),
        ("livedata_version", "0"),
    ]);
    assert_eq!(reply.text("result"), Some("NOERR"));
    assert_eq!(reply.text("version"), Some("1.05.02"));
    assert_eq!(reply.text("patch_version"), Some("1.05.02"));
    assert_eq!(reply.text("dlc_version"), Some("4.01"));
}

#[test]
fn a_client_that_names_none_is_told_pes_2018s_own_not_pes_2021s() {
    let reply = ask(&[]);
    assert_eq!(reply.text("patch_version"), Some("1.05.02"));
    assert_eq!(reply.text("dlc_version"), Some("4.01"));
    assert_ne!(reply.text("version"), Some("1.07.02"));
}
