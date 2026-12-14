//! The chain must record what the client says it is running, and send it back.
//!
//! Wiring this through the handlers silently did nothing once already: the
//! capture was in the handshake's `follow_up`, which never runs when a World is
//! wired because the handshake is routed instead of answered locally. Nothing
//! failed - the client simply kept being told a version it did not have. This
//! exercises the real chain rather than the pieces.

use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::kv::KvMessage;
use pes_proto::Title;
use pes_world::command::Message;
use pes_world::ids::{ProfileId, UserId};
use pes_world::model::{Name, Profile};

fn reqauth() -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("msg", "MSG_REQAUTH");
    m.set_num("rqid", 2);
    m.set_text("uname", "tester");
    m.set_text("ver", "PC  1.00");
    m.set_text("szPatchVersion", "1.04");
    m.set_text("szDLContentsVersion", "0.00");
    m
}

#[test]
fn the_chain_records_the_handshake_versions_and_echoes_them() {
    let profile =
        LobbyProfile::menu_and_rooms_with_profiles(Title::Pes2013, MenuHandler::default(), None);
    let handler = profile.handler();

    // The handshake, through the path a routed login actually takes.
    let routed = handler.world_command(pes_world::ids::ConnId(1), &reqauth());
    assert!(routed.is_some(), "the handshake must reach the World path");

    let replies = handler.render_world(&Message::ProfileDetail(Profile::new(
        ProfileId(1),
        UserId(1),
        Name::new("tester"),
    )));
    let record = replies.first().expect("a player record");
    assert_eq!(
        record.text("dlcontent"),
        Some("0.00"),
        "the record must carry the client's own data-pack version, not one of ours"
    );
    assert_eq!(record.text("patch_version"), Some("1.04"));
}
