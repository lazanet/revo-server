//! A created player comes back in `CMD_GET_PLAYERLIST`, for every title.
//!
//! **Confirmed against a captured session**, not inferred from one client. The
//! session in `corpus/seam/captured-kv-session.json` records a real
//! PES 2013 server doing exactly this:
//!
//! ```text
//! CMD_GET_PLAYERLIST -> player_count=0, player_data=[]
//! CMD_CREATE_PLAYER name="P3z3tc" -> NOERR
//! CMD_GET_PLAYERLIST -> player_count=1,
//!     player_data=[{pid=3,date=0,point=0,name="P3z3tc",
//!                   match_num=0,division="D3C",rating=500}]
//! ```
//!
//! This server answered the second list from a statically configured set and so
//! sent nothing, for every title. A retail PES 2017 showed what that costs: it
//! creates a player, asks for the list, does not find it, and creates it again,
//! several times a second, forever, with every reply `NOERR`. A PES 2013 client
//! has the same commands and the same reason to loop.
//!
//! The record's other fields are the recorded session's own values for a
//! brand-new player, which `PlayerSummary::default` already carries.

use pes_era_keyvalue::account::AccountHandler;
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::kv::KvMessage;
use pes_proto::Title;

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("msg", command);
    m.set_text("msgid", command);
    m.set_num("rqid", 1);
    m.set_text("svrtype", "ACCOUNT");
    m
}

#[test]
fn every_title_lists_the_player_it_was_just_told_to_create() {
    for title in [Title::Pes2013, Title::Pes2021] {
        let handler = AccountHandler::for_title(title);
        // A Steam-era connection is answered about the id it logged in as.
        let mut login = request("CMD_LOGIN");
        login.set_text("username", "1100001086e7d6f");
        handler.answer(&login).expect("answered");

        let before = handler
            .answer(&request("CMD_GET_PLAYERLIST"))
            .expect("answered");
        assert_eq!(before.num("player_count"), Some(0), "{title:?}");

        let mut create = request("CMD_CREATE_PLAYER");
        create.set_text("name", "P3z3tc");
        handler.answer(&create).expect("answered");

        let after = handler
            .answer(&request("CMD_GET_PLAYERLIST"))
            .expect("answered");
        assert_eq!(after.num("player_count"), Some(1), "{title:?}");
        let entries = after
            .list("player_data")
            .unwrap_or_else(|| panic!("{title:?}"));
        assert_eq!(entries.len(), 1, "{title:?}");
        assert_eq!(entries[0].text("name"), Some("P3z3tc"), "{title:?}");
        // PES 2013 spells a new player's division from its own table
        // (`pes2013_division`); the recorded session's "D3C" is not in it.
        let division = if title == Title::Pes2013 { "D5" } else { "D3C" };
        assert_eq!(entries[0].text("division"), Some(division), "{title:?}");
        assert_eq!(entries[0].num("rating"), Some(500), "{title:?}");
    }
}
