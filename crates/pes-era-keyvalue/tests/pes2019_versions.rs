//! `CMD_GET_SVRVERSION` for PES 2019: the client is build 1.06.00 (READ from the image),
//! and it must be told neither its patch nor its data pack is out of date. PES 2021's
//! configured `1.07.02` / `7.00` would read as an update. The data pack value is CHOSEN.

use pes_era_keyvalue::gateinfo::{GateInfo, Versions};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_proto::{KvMessage, Title};

fn ask(client: &[(&str, &str)]) -> KvMessage {
    let config = Pes2021Config {
        info: GateInfo::default().with_versions(Versions::pes2019()),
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
    profile(Title::Pes2019, &config).answer(&m)
}

#[test]
fn a_client_that_names_its_build_is_told_that_build() {
    let reply = ask(&[
        ("patch_version", "1.06.00"),
        ("dlc_version", "0.00"),
        ("livedata_version", "0"),
    ]);
    assert_eq!(reply.text("result"), Some("NOERR"));
    assert_eq!(reply.text("version"), Some("1.06.00"));
    assert_eq!(reply.text("patch_version"), Some("1.06.00"));
    assert_eq!(reply.text("dlc_version"), Some("0.00"));
}

#[test]
fn a_client_that_names_none_is_told_pes_2019s_own_not_pes_2021s() {
    let reply = ask(&[]);
    assert_eq!(reply.text("patch_version"), Some("1.06.00"));
    assert_eq!(reply.text("dlc_version"), Some("0.00"));
    assert_ne!(reply.text("version"), Some("1.07.02"));
}
