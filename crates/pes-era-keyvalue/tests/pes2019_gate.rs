//! PES 2019 gate replies that differ from PES 2021's, and the heartbeat the
//! first launch sent under an unknown `svrtype`.

use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_proto::{KvMessage, Title};

fn ask(title: Title, command: &str, svrtype: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("msg", command)
        .set_num("rqid", 4)
        .set_text("svrtype", svrtype)
        .set_text("client", "NETCLIENT")
        .set_text("lang", "en");
    profile(title, &Pes2021Config::default()).answer(&m)
}

#[test]
fn the_nation_list_carries_the_fields_pes_2019_reads() {
    let reply = ask(Title::Pes2019, "CMD_GET_EULA_NATION_LIST", "GATE");
    assert_eq!(reply.text("result"), Some("NOERR"));
    let list = reply.list("nation_list").expect("a list");
    assert_eq!(reply.num("nation_list_num"), Some(list.len() as i64));
    for entry in list {
        assert!(entry.text("nation_code").is_some());
        assert!(entry.text("name").is_some());
        assert_eq!(entry.text("is_gdpr"), Some("NO"));
    }
}

#[test]
fn pes_2021_keeps_its_own_nation_record() {
    let reply = ask(Title::Pes2021, "CMD_GET_EULA_NATION_LIST", "GATE");
    let entry = &reply.list("nation_list").expect("a list")[0];
    assert!(entry.text("is_gdpr").is_none());
    assert_eq!(entry.text("has_area"), Some("NO"));
}

#[test]
fn a_heartbeat_under_an_unknown_svrtype_is_still_acknowledged() {
    let reply = ask(Title::Pes2019, "CMD_SEND_HEARTBEAT", "NotImplement");
    assert_eq!(reply.text("result"), Some("NOERR"));
}
