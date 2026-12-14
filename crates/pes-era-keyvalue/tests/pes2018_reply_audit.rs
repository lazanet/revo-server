//! The replies a PES 2018 client reads on the way from the main menu to Quick
//! Match, held against the types its own decoders read.
//!
//! `src/pes2018_reply.rs` lists, per command, the type each field is read as
//! (from the decoder function in the client's image). These tests send each
//! listed command through the PES 2018 service as a real frame and decode the
//! reply, so a handler that writes a field in another type, or a conforming
//! step that stops running, fails here and not on a retail client (where a
//! mistyped string field is a wild read and a mistyped array a garbage walk).

use pes_era_keyvalue::envelope::{self, BodyFormat, ENVELOPE_ID};
use pes_era_keyvalue::pes2018_reply::{Reads, DECODERS};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_era_keyvalue::playerinfo::{
    write_player_info_2017, write_player_record, PlayerInfo, PlayerSummary,
};
use pes_era_keyvalue::svrlist::{GateServer, ServerListReply};
use pes_era_keyvalue::Context;
use pes_proto::crypt::{BlowfishOrder, LoginCipher, BLOWFISH_PES2013};
use pes_proto::{KvMessage, KvValue, Packet, Title};
use pes_runtime::{PacketBuf, TitleProfile};

fn cipher() -> LoginCipher {
    LoginCipher::with_order(&BLOWFISH_PES2013, BlowfishOrder::Standard).expect("key")
}

fn config() -> Pes2021Config {
    Pes2021Config {
        server_list: Some(ServerListReply::new(vec![GateServer::new(
            Context::Gate,
            "GATE",
            "127.0.0.1",
            10000,
        )])),
        ..Pes2021Config::default()
    }
}

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command)
        .set_num(envelope::RQID, 7)
        .set_text("svrtype", "MENU")
        .set_text("client", "NETCLIENT")
        .set_num("pid", 1);
    m
}

/// The reply a PES 2018 service puts on the wire for `command`, decoded the way
/// the client's MessagePack reader sees it.
fn on_the_wire(command: &str) -> Option<KvMessage> {
    let service = profile(Title::Pes2018, &config());
    let body = envelope::encode_body_for(BodyFormat::MessagePack, &cipher(), &request(command))?;
    let mut out = PacketBuf::new();
    if !service.handle_directly(&Packet::new(ENVELOPE_ID, 0, body), &mut out) {
        return None;
    }
    let (_, reply) = out.get(0)?;
    envelope::decode_body_for(BodyFormat::MessagePack, &cipher(), reply).ok()
}

fn lookup<'a>(reply: &'a KvMessage, path: &str) -> Option<&'a KvValue> {
    match path.split_once('.') {
        None => reply.get(path),
        Some((head, rest)) => match reply.get(head)? {
            KvValue::Record(inner) => lookup(inner, rest),
            _ => None,
        },
    }
}

fn agrees(value: &KvValue, reads: Reads) -> bool {
    match reads {
        Reads::Text => matches!(value, KvValue::Text(_)),
        Reads::Int => matches!(value, KvValue::Number(_)),
        Reads::IntArray => {
            matches!(value, KvValue::Array(a) if a.iter().all(|v| matches!(v, KvValue::Number(_))))
        }
        Reads::Unsent => false,
    }
}

fn check(command: &str, reply: &KvMessage) {
    let decoder = DECODERS
        .iter()
        .find(|d| d.command == command)
        .expect("a listed decoder");
    for (path, reads) in decoder.fields {
        match (lookup(reply, path), reads) {
            (None, _) => {}
            (Some(_), Reads::Unsent) => {
                panic!("{command}: {path} is sent and the client reads it for nothing")
            }
            (Some(v), r) => assert!(
                agrees(v, *r),
                "{command}: {path} is {v:?} on the wire and the client (decoder {:#x}) reads {r:?}",
                decoder.address
            ),
        }
    }
}

/// Commands whose replies a handler answers without the World.
#[test]
fn every_direct_reply_has_the_types_its_decoder_reads() {
    let mut seen = 0;
    for decoder in DECODERS {
        let Some(reply) = on_the_wire(decoder.command) else {
            continue;
        };
        check(decoder.command, &reply);
        seen += 1;
    }
    assert!(
        seen >= 6,
        "only {seen} listed commands were answered directly"
    );
}

/// Commands the World renders: the handler's reply, conformed on the way out.
#[test]
fn world_rendered_replies_have_the_types_their_decoders_read() {
    let mut info = KvMessage::new();
    info.set_text("msg", "CMD_GET_PLAYERINFO");
    write_player_info_2017(&mut info, &PlayerInfo::default());
    check(
        "CMD_GET_PLAYERINFO",
        &pes_era_keyvalue::pes2018_reply::conform(&info),
    );

    let mut list = KvMessage::new();
    list.set_text("msg", "CMD_GET_PLAYERLIST");
    write_player_record(&mut list, &[PlayerSummary::default()]);
    let list = pes_era_keyvalue::pes2018_reply::conform(&list);
    check("CMD_GET_PLAYERLIST", &list);
    assert!(
        matches!(list.get("player_data"), Some(KvValue::Record(_))),
        "the client walks player_data as one map"
    );
}

#[test]
fn the_login_session_reply_holds_no_key_and_an_array_of_teams() {
    let reply = on_the_wire("CMD_SET_CURRENTPLAYER").expect("answered");
    assert!(reply.get("key").is_none(), "the plain frame is kept");
    assert!(reply.get("key_size").is_none());
    assert_eq!(reply.array("useable_team_id"), Some(&[][..]));
    assert_eq!(reply.num("useable_team_size"), Some(0));
}
