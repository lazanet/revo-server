//! No reply may be too long to send.
//!
//! This family frames in at most [`envelope::MAX_FRAME_BODY`] bytes and splits
//! anything longer across three chunk ids. This era decodes that framing and
//! cannot produce it, so a reply that grows past the limit is undeliverable -
//! and the client does not report it as an error. It closes the connection,
//! which a retail PES 2013 showed as "Unable to connect.", one of five
//! unrelated failures sharing that message.
//!
//! That cost this project every session it ever drove until the player record
//! was measured. The guard is cheap and it is per title, because PES 2021
//! shares the framing and would fail the same way with no new evidence to
//! explain it.

use pes_era_keyvalue::account::{AccountProfile, ACCOUNT_COMMANDS};
use pes_era_keyvalue::envelope;
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler, MENU_COMMANDS};
use pes_era_keyvalue::room::ROOM_COMMANDS;
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::kv::KvMessage;
use pes_proto::Title;

/// A request carrying only what every command in this era needs.
fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command);
    m.set_num(envelope::RQID, 1);
    m
}

/// The inner body a payload becomes: the nine-byte header, then padding to the
/// eight-byte block the cipher works in.
fn framed_len(payload: &str) -> usize {
    let unpadded = 9 + payload.len();
    unpadded + (8 - unpadded % 8) % 8
}

fn check(
    title: Title,
    handler: &dyn ContextHandler,
    commands: &[&str],
    failures: &mut Vec<String>,
    checked: &mut usize,
) {
    for command in commands {
        let request = request(command);
        let Some(reply) = handler.answer(&request) else {
            continue;
        };
        for frame in std::iter::once(reply.clone()).chain(handler.follow_up(&request, &reply)) {
            *checked += 1;
            let len = framed_len(&frame.to_payload());
            if len > envelope::MAX_FRAME_BODY {
                failures.push(format!(
                    "{title:?} {command}: {len} bytes, over the {} the framing carries",
                    envelope::MAX_FRAME_BODY
                ));
            }
        }
    }
}

#[test]
fn no_reply_is_too_long_for_one_frame() {
    let mut failures = Vec::new();
    let mut checked = 0usize;
    for title in [Title::Pes2013, Title::Pes2017, Title::Pes2021] {
        let lobby = LobbyProfile::stateless(title, MenuHandler::default());
        let account = AccountProfile::new(title);
        let commands: Vec<&str> = MENU_COMMANDS
            .iter()
            .chain(ROOM_COMMANDS)
            .chain(ACCOUNT_COMMANDS)
            .copied()
            .collect();
        check(
            title,
            lobby.handler(),
            &commands,
            &mut failures,
            &mut checked,
        );
        check(
            title,
            account.handler(),
            &commands,
            &mut failures,
            &mut checked,
        );
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    // A guard that measured nothing passes for the wrong reason.
    assert!(
        checked > 100,
        "only {checked} frames were rendered; the walk is not reaching them"
    );
}
