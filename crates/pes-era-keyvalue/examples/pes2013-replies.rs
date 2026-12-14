//! Print every PES 2013 reply this era's handlers render, one per line:
//! `<service>:<command>\t<frame index>\t<payload>`.
//!
//! The input for `tools/pes13/emu/check_replies.py`, which runs each payload
//! through the client's own parser and reply consumer under emulation. The
//! walk is the one `tests/grammar.rs` makes, so the two cover the same frames.

use pes_era_keyvalue::account::{AccountProfile, ACCOUNT_COMMANDS};
use pes_era_keyvalue::envelope;
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler, MENU_COMMANDS};
use pes_era_keyvalue::room::ROOM_COMMANDS;
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::kv::KvMessage;
use pes_proto::Title;

fn main() {
    let lobby = LobbyProfile::stateless(Title::Pes2013, MenuHandler::default());
    let account = AccountProfile::new(Title::Pes2013);
    let commands: Vec<&str> = MENU_COMMANDS
        .iter()
        .chain(ROOM_COMMANDS)
        .chain(ACCOUNT_COMMANDS)
        .copied()
        .collect();
    let handlers: [(&str, &dyn ContextHandler); 2] =
        [("MENU", lobby.handler()), ("ACCOUNT", account.handler())];
    let mut seen = std::collections::HashSet::new();
    for (service, handler) in handlers {
        for command in &commands {
            let mut request = KvMessage::new();
            request.set_text(envelope::MSG, command);
            request.set_num(envelope::RQID, 1);
            request.set_num("pid", 1);
            let Some(reply) = handler.answer(&request) else {
                continue;
            };
            let frames = std::iter::once(reply.clone()).chain(handler.follow_up(&request, &reply));
            for (i, frame) in frames.enumerate() {
                let payload = frame.to_payload();
                if seen.insert((service, command.to_string(), payload.clone())) {
                    println!("{service}:{command}\t{i}\t{payload}");
                }
            }
        }
    }
    // Writers whose lists a stateless handler leaves empty.
    let mut info = KvMessage::new();
    pes_era_keyvalue::gateinfo::GateInfo::default()
        .with_information(vec![pes_era_keyvalue::gateinfo::InformationItem::new(
            1, 1788302759, "Test", "Hello",
        )])
        .write_information(&mut info);
    info.set_text(envelope::MSG, "CMD_GET_INFORMATIONLIST");
    println!("GATE:CMD_GET_INFORMATIONLIST\t0\t{}", info.to_payload());
}
