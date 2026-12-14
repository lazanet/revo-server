//! PES 2014 lists the operator's `[[competitions]]` cups through the chain a
//! PES 2014 listener serves, along the World path, with every reply held to
//! the fields the client's decoder reads.

mod pes2014_net;

use pes2014_net::*;
use pes_world::ConnId;

fn defined() {
    pes_era_keyvalue::pes2013_compe::configure(vec![pes_era_keyvalue::pes2013_compe::Offer {
        compe: 101,
        name: "Test Cup",
        capacity: 2,
        window: Some((0, i64::MAX / 2)),
    }]);
}

#[test]
fn the_now_playing_list_names_the_configured_cup() {
    defined();
    let mut net = Net::new();
    let a = ConnId(60_001);
    net.connect(a, 60_101, "alice");
    let mut list = request("CMD_GET_COMPLG_LIST", 4);
    list.set_text("compe_list_kind", "NOW_PLAY")
        .set_text("compe_kind", "KONAMI_CHAMPIONSHIP")
        .set_text("compe_mode", "NORMAL");
    net.send(a, list);
    let got = net.take(a);
    let reply = one(&got, "CMD_GET_COMPLG_LIST");
    assert_eq!(reply.num("compe_num"), Some(1));
    let cup = &reply.list("compe_list").expect("a list")[0];
    assert_eq!(cup.text("compe_name"), Some("Test Cup"));
    assert_eq!(cup.num("compe_id"), Some(101));
}
