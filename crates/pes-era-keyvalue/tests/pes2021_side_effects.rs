//! A PES 2021 request reaches the World through the same path the runtime
//! takes: an encoded frame handed to the profile's `side_effect`.

use pes_era_keyvalue::envelope::{self, BodyFormat};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::TitleProfile;
use pes_world::{Command, ConnId};

fn frames(message: &KvMessage) -> Vec<Packet> {
    let cipher = LoginCipher::pes2013().unwrap();
    envelope::encode_frames_for(BodyFormat::of(Title::Pes2021), &cipher, message)
        .into_iter()
        .map(|(id, body)| Packet { id, count: 0, body })
        .collect()
}

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command)
        .set_num(envelope::RQID, 1)
        .set_text("svrtype", "MENU");
    m
}

/// A stateless profile is served without the runtime, so its side effects are
/// never asked for. PES 2021 was, silently, until two real clients searched
/// and neither was ever paired.
#[test]
fn a_pes2021_connection_is_served_through_the_world() {
    for title in [Title::Pes2021, Title::Pes2017] {
        assert!(
            !profile(title, &Pes2021Config::default()).is_stateless(),
            "{title:?}"
        );
    }
}

#[test]
fn a_search_in_one_frame_reaches_the_world() {
    let p = profile(Title::Pes2021, &Pes2021Config::default());
    let mut search = request("CMD_START_MATCHING");
    search.set_num("pid", 141458799);
    let packets = frames(&search);
    assert_eq!(packets.len(), 1);
    let mut out = pes_runtime::PacketBuf::default();
    assert!(p.handle_directly(&packets[0], &mut out));
    assert!(matches!(
        p.side_effect(ConnId(1), &packets[0]),
        Some(Command::QuickMatch { .. })
    ));
}
