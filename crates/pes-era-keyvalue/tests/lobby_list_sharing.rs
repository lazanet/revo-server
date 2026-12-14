//! A lobby arrival is pushed to every occupant as the whole player list. The
//! list is built and encoded once and shared, and each recipient must be
//! sent the same bytes the per-recipient path produced: the same frames, the
//! same split, the same ciphertext, the recipient's own request number.

use pes_era_keyvalue::bridge::WorldBridge;
use pes_era_keyvalue::envelope;
use pes_era_keyvalue::ContextService;
use pes_proto::{LoginCipher, Title};
use pes_runtime::{PacketBuf, TitleProfile};
use pes_world::command::Message;
use pes_world::ids::{ProfileId, UserId};
use pes_world::model::{Name, Profile};
use pes_world::ConnId;

fn p(n: i32) -> Profile {
    Profile::new(
        ProfileId(n),
        UserId(n as u32),
        Name::new(format!("player{n}")),
    )
}

/// What the per-recipient path sent: render for the connection, stamp the
/// request number, encode and split.
fn unshared(
    bridge: &WorldBridge,
    conn: ConnId,
    correlation: i64,
    message: &Message,
) -> Vec<(u16, Vec<u8>)> {
    let cipher = LoginCipher::pes2013().unwrap();
    bridge
        .render_to(Some(conn), message)
        .into_iter()
        .flat_map(|mut reply| {
            reply.set_num(envelope::RQID, correlation);
            envelope::encode_frames_for(envelope::BodyFormat::Text, &cipher, &reply)
        })
        .collect()
}

#[test]
fn recipients_of_one_arrival_get_the_bytes_the_per_recipient_path_made() {
    let service = ContextService::bind(Title::Pes2013, WorldBridge::default().with_list_watches());
    let reference = WorldBridge::default().with_list_watches();
    let entered = Message::LobbyUserList {
        users: (1..=40).map(p).collect(),
        seated: vec![],
    };
    // Shared recipients and their reference twins, one pair per connection.
    let pairs: Vec<(ConnId, ConnId, i64)> = (0..6)
        .map(|i| {
            (
                ConnId(71_000 + i),
                ConnId(72_000 + i),
                if i < 4 { 0 } else { 9 },
            )
        })
        .collect();
    for (shared, twin, _) in &pairs {
        let mut out = PacketBuf::new();
        service.render_for(*shared, 0, &entered, &mut out);
        reference.render_to(Some(*twin), &entered);
    }
    for newcomer in [41, 42] {
        let arrived = Message::LobbyOccupantArrived {
            profile: p(newcomer),
        };
        for (shared, twin, correlation) in &pairs {
            let mut out = PacketBuf::new();
            service.render_for(*shared, *correlation, &arrived, &mut out);
            let got: Vec<(u16, Vec<u8>)> = out.iter().map(|(id, b)| (id, b.to_vec())).collect();
            let want = unshared(&reference, *twin, *correlation, &arrived);
            assert!(want.len() > 1, "the list is long enough to be split");
            assert_eq!(got, want, "bytes for {shared:?} after player {newcomer}");
        }
    }
}

#[test]
fn a_lobby_of_connections_holds_one_copy_of_the_list() {
    let bridge = WorldBridge::default().with_list_watches();
    let entered = Message::LobbyUserList {
        users: (501..=510).map(p).collect(),
        seated: vec![],
    };
    for i in 0..50 {
        bridge.render_to(Some(ConnId(73_000 + i)), &entered);
    }
    let arrived = Message::LobbyOccupantArrived { profile: p(511) };
    let lists: Vec<_> = (0..50)
        .map(|i| {
            bridge.render_to(Some(ConnId(73_000 + i)), &arrived);
            pes_era_keyvalue::bridge::users_of(ConnId(73_000 + i))
        })
        .collect();
    assert!(lists.iter().all(|l| std::sync::Arc::ptr_eq(l, &lists[0])));
    assert_eq!(lists[0].len(), 11);
}
