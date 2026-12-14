//! PES 2015 and PES 2016's gate body: MessagePack behind the 2021 generation's
//! inner header, on PES 2014's frame.
//!
//! OBSERVED, 2026-10-24: the first frame a retail PES 2015 client sent to its
//! gate (TCP 15800). It passes PES 2014's frame digest and decrypts with the
//! same Blowfish key. The hex below is the decrypted body, padding included.

use pes_era_keyvalue::context::Context;
use pes_era_keyvalue::envelope::{self, BodyFormat};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_era_keyvalue::svrlist::{GateServer, ServerListReply};
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::{PacketBuf, TitleProfile};

const PES2015_BODY: &str = "00000073000000730088a56d73676964af434d445f4745545f5356524c495354a47271696402a773767274797065a447415445a6636c69656e74a94e4554434c49454e54a774696d656f757400a46c616e67a25553ad70617463685f76657273696f6ea7312e30312e3030ab646c635f76657273696f6ea4312e30304e7b9501";

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn cipher() -> LoginCipher {
    LoginCipher::pes2013().unwrap()
}

/// The wire form of the observed body: encrypted again, as the client sent it.
fn observed_request_body() -> Vec<u8> {
    let mut body = unhex(PES2015_BODY);
    cipher().encrypt(&mut body).unwrap();
    body
}

#[test]
fn the_first_gate_frame_of_a_retail_pes2015_client_decodes() {
    for title in [Title::Pes2015, Title::Pes2016] {
        assert_eq!(BodyFormat::of(title), BodyFormat::MessagePack);
    }
    let message = envelope::decode_body_for(
        BodyFormat::of(Title::Pes2015),
        &cipher(),
        &observed_request_body(),
    )
    .unwrap();
    assert_eq!(message.text("msg"), Some("CMD_GET_SVRLIST"));
    assert_eq!(message.text("svrtype"), Some("GATE"));
    assert_eq!(message.num("rqid"), Some(2));
    assert_eq!(message.text("patch_version"), Some("1.01.00"));
    assert_eq!(message.text("dlc_version"), Some("1.00"));
}

#[test]
fn the_gate_answers_the_server_list_in_messagepack() {
    let list = ServerListReply::new(vec![
        GateServer::new(Context::Gate, "GATE", "192.0.2.9", 15800),
        GateServer::new(Context::Account, "ACCOUNT", "192.0.2.9", 15801),
        GateServer::new(Context::Menu, "MENU", "192.0.2.9", 15802),
    ]);
    let link = profile(
        Title::Pes2015,
        &Pes2021Config {
            server_list: Some(list),
            ..Default::default()
        },
    );
    let packet = Packet {
        id: 0x0060,
        count: 0,
        body: observed_request_body(),
    };
    let mut direct = PacketBuf::new();
    assert!(link.handle_directly(&packet, &mut direct));
    let (_, body) = direct.iter().next().expect("a reply");
    let reply: KvMessage =
        envelope::decode_body_for(BodyFormat::of(Title::Pes2015), &cipher(), body)
            .expect("the reply decodes in the same format");
    assert_eq!(reply.text("msg"), Some("CMD_GET_SVRLIST"));
    assert_eq!(reply.num("rqid"), Some(2));
    assert_eq!(reply.text("result"), Some("NOERR"));
    assert!(reply.get("svrlist").is_some(), "{reply:?}");
}

/// Send one request through a PES 2015 profile and return the reply it
/// answered directly, if any.
fn ask(link: &impl TitleProfile, command: &str) -> Option<KvMessage> {
    let mut request = KvMessage::new();
    request
        .set_text("msg", command)
        .set_num("rqid", 9)
        .set_text("svrtype", "MENU")
        .set_num("pid", 1);
    let frames = envelope::encode_frames_for(BodyFormat::of(Title::Pes2015), &cipher(), &request);
    let packet = Packet {
        id: frames[0].0,
        count: 0,
        body: frames[0].1.clone(),
    };
    let mut direct = PacketBuf::new();
    if !link.handle_directly(&packet, &mut direct) {
        return None;
    }
    let (_, body) = direct.iter().next()?;
    envelope::decode_body_for(BodyFormat::of(Title::Pes2015), &cipher(), body).ok()
}

/// OBSERVED 2026-10-24: with PES 2014's handlers `CMD_GET_GP_ACHIEVEMENT`
/// was answered `ERR_REFUSED` and the client showed its generic error. READ:
/// the image holds the command and PES 2017's other settings commands.
#[test]
fn settings_commands_of_pes2015_and_pes2016_are_not_refused() {
    for title in [Title::Pes2015, Title::Pes2016] {
        let link = profile(title, &Pes2021Config::default());
        for command in [
            "CMD_GET_GP_ACHIEVEMENT",
            "CMD_SET_GP_ACHIEVEMENT",
            "CMD_GET_GAMEPLAN",
            "CMD_SET_AVATAR",
        ] {
            let reply = ask(&link, command);
            if let Some(reply) = reply {
                assert_ne!(
                    reply.text("result"),
                    Some("ERR_REFUSED"),
                    "{title} {command}"
                );
            }
        }
    }
}
