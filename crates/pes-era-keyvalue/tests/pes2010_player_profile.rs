//! PES 2010 sends `CMD_SET_PLAYERPROFILE` bare, and the account server answers.
//!
//! READ from pes2010.exe: the sender (step function 0x7abbf0, command string
//! pushed at 0x7abcc7) sets `svrtype` and nothing else, so unlike PES 2013 the
//! request carries no profile record to store. The step that waits for the
//! reply (0x7abc4c onward, state 2) only asks the message layer whether a
//! reply arrived (0x753240 -> 0x768b90) and reads no field from it. The task
//! belongs to the screen-flow class with ids 0x161, 0x162, 0x323 (constructor
//! 0x799e60), not to a settings editor.

use pes_era_keyvalue::account::AccountHandler;
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::kv::KvMessage;
use pes_proto::Title;

fn bare_set_profile() -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("msg", "CMD_SET_PLAYERPROFILE");
    m.set_text("msgid", "CMD_SET_PLAYERPROFILE");
    m.set_num("rqid", 1);
    m.set_text("svrtype", "ACCOUNT");
    m
}

#[test]
fn the_bare_pes2010_profile_command_is_answered() {
    let handler = AccountHandler::for_title(Title::Pes2010);
    let reply = handler
        .answer(&bare_set_profile())
        .expect("a bare CMD_SET_PLAYERPROFILE must get a reply or the client waits forever");
    assert_eq!(reply.num("rqid"), Some(1));
}
