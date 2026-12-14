//! PES 2017's way into its lobby rooms, through the chain a PES 2017
//! listener serves.
//!
//! The client asks for the blocks inside a lobby and goes on to the room list
//! only when there is at least one: an empty `bklist` takes its `nodata` branch
//! to "block not found" (inferred, read from the client: decoder `0x400b31a`,
//! reply handler `0x3536f38`).

use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_proto::{KvMessage, Title};

#[test]
fn the_block_list_is_never_empty() {
    let p = profile(Title::Pes2017, &Pes2021Config::default());
    let mut request = KvMessage::new();
    request
        .set_text("msg", "CMD_GET_BLOCKLIST")
        .set_num("rqid", 4)
        .set_text("svrtype", "MENU");
    let reply = p.answer(&request);
    assert_eq!(reply.text("result"), Some("NOERR"));
    let blocks = reply.list("bklist").expect("a block list");
    assert_eq!(blocks.len(), 1);
    assert!(blocks[0].num("block_id").is_some() && blocks[0].text("name").is_some());
}
