//! Every reply to a community challenge request carries the request's rqid,
//! on PES 2011 and PES 2012, driven through the real lobby chain.

use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::parked::Parked;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::Effect;
use pes_world::ids::{ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, ConnId, World};

fn frames(out: &PacketBuf) -> Vec<KvMessage> {
    let cipher = LoginCipher::pes2013().unwrap();
    out.iter()
        .filter(|(id, _)| envelope::Chunk::of(*id).is_none())
        .map(|(_, b)| envelope::decode_body(&cipher, b).expect("decodes"))
        .collect()
}

fn run(title: Title, command: &str, extra: &[(&str, i64)]) -> Vec<KvMessage> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(500);
    let conn = ConnId(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let mut world = World::new([]);
    world.apply(Command::Connected { conn, title });
    world.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(1),
            display_name: Name::new("user1"),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(ProfileId(1), UserId(1), Name::new("p1"))],
    });
    world.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(1),
    });
    let service = LobbyProfile::menu_and_rooms(title, MenuHandler::default());
    let cipher = LoginCipher::pes2013().unwrap();
    let mut m = KvMessage::new();
    m.set_num(envelope::RQID, 30);
    m.set_text(envelope::MSG, command);
    m.set_text(envelope::SVRTYPE, Context::Lobby.svrtype());
    m.set_num("list_max", 20);
    m.set_text("list_name", "match_list");
    m.set_text("listid_name", "versusmatch_id");
    m.set_text("listnum_name", "match_list_num");
    for (k, v) in extra {
        m.set_num(k, *v);
    }
    let packet = Packet::new(ENVELOPE_ID, 30, envelope::encode_body(&cipher, &m).unwrap());
    let mut parked = Parked::new();
    let park = service.park(&packet).expect("parked");
    parked.park(&park.command, park.correlation);
    let mut direct = PacketBuf::new();
    let mut out = Vec::new();
    if service.handle_directly(&packet, &mut direct) {
        out.extend(frames(&direct));
    } else {
        let routed = match service.parse(conn, &packet) {
            Parsed::Command(c) => c,
            other => panic!("{command} not routed: {other:?}"),
        };
        for effect in world.apply(routed).effects {
            if let Effect::Send { conn: c, message } = effect {
                if c == conn {
                    let corr = service.correlation(&parked, &message);
                    let mut buf = PacketBuf::new();
                    service.render_for(c, corr, &message, &mut buf);
                    out.extend(frames(&buf));
                }
            }
        }
    }
    out
}

#[test]
fn every_challenge_reply_carries_the_request_rqid() {
    let cases: &[(Title, &str)] = &[
        (Title::Pes2011, "CMD_APPLY_COMMU_MATCH"),
        (Title::Pes2011, "CMD_REPLY_COMMU_MATCH"),
        (Title::Pes2011, "CMD_CANCEL_COMMU_MATCH"),
        (Title::Pes2011, "CMD_REQWATCHL_COMMU_PLAYABLEMATCHLIST"),
        (Title::Pes2012, "CMD_APPLY_COMMU_MATCH"),
        (Title::Pes2012, "CMD_REPLY_COMMU_MATCH"),
        (Title::Pes2012, "CMD_CANCEL_COMMU_MATCH"),
        (Title::Pes2012, "CMD_REQWATCHL_COMMU_PLAYABLEMATCHLIST"),
        (Title::Pes2012, "CMD_APPLY_COMMU_VERSUSMATCH"),
        (Title::Pes2012, "CMD_REPLY_COMMU_VERSUSMATCH"),
        (Title::Pes2012, "CMD_CANCEL_COMMU_VERSUSMATCH"),
        (
            Title::Pes2012,
            "CMD_REQWATCHL_COMMU_PLAYABLEVERSUSMATCHLIST",
        ),
    ];
    for (title, command) in cases {
        let got = run(*title, command, &[]);
        assert!(!got.is_empty(), "{title:?} {command}: silent");
        let named: Vec<_> = got
            .iter()
            .filter(|f| f.command() == Some(*command))
            .collect();
        assert!(
            !named.is_empty(),
            "{title:?} {command}: no reply by name: {got:?}"
        );
        for f in named {
            assert_eq!(
                f.num(envelope::RQID),
                Some(30),
                "{title:?} {command}: {f:?}"
            );
            // The client's generic list watch fails without list_type.
            if command.contains("REQWATCHL") && f.text("result") == Some("NOERR") {
                assert_eq!(
                    f.text("list_type"),
                    Some("ADD"),
                    "{title:?} {command}: {f:?}"
                );
                assert_eq!(
                    f.num("match_list_num"),
                    Some(0),
                    "{title:?} {command}: {f:?}"
                );
            }
        }
    }
}
