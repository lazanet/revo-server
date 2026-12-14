//! What PES 2017's lobby room can ask of a server about who owns it.
//!
//! READ (2026-10): the room menu's "change owner" entry is the flow node
//! `Online/Lobby/LobbyRoomOwnerChange`, a `menu` node with only `proceed` and
//! `return` events and no `command` node after it, and its C++ class
//! (`OnlineLobbyRoomOwnerChange`, vtable `0x23dff74`) overrides none of the
//! menu base class's handlers. The client's vocabulary has no command that
//! names a new owner. Together that leaves the entry nothing to send, so the
//! owner changes only when the World appoints one (the owner leaves) and the
//! server pushes `CMD_WATCH_ROOMSTATE`. If a client run shows the entry
//! sending something, these assertions are the first to revisit.

use pes_era_keyvalue::schema;
use pes_proto::Title;

#[test]
fn no_pes2017_command_names_a_new_room_owner() {
    let schema = schema::for_title(Title::Pes2017).expect("PES 2017's schema");
    for (name, command) in schema {
        let upper = name.to_ascii_uppercase();
        assert!(
            !upper.contains("OWNER") && !upper.contains("APPOINT"),
            "{name} could carry a room owner change"
        );
        for field in &command.sends {
            let field = field.to_ascii_lowercase();
            assert!(
                !field.contains("owner") && !field.contains("appoint"),
                "{name} sends {field}"
            );
        }
    }
}

/// The kick request is named in the client's error table only: nothing builds
/// it, so a server never receives one.
#[test]
fn the_kick_request_is_never_sent() {
    let schema = schema::for_title(Title::Pes2017).expect("PES 2017's schema");
    assert!(schema
        .get("CMD_SEND_KICK_REQUEST")
        .is_none_or(|c| c.sends.is_empty()));
}
