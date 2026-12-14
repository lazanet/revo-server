//! Events leaving the runtime.
//!
//! `Runtime::take_events` was public, correct and called by nobody: every event
//! the World produced accumulated in a `Vec` that nothing ever read, so a
//! deployment with a database wired up would still have stored nothing. These
//! tests are about the channel that closes that gap, not about what a backend
//! then does with what arrives - that is `pes-storage-sqlite`'s.

use pes_proto::{Framing, Packet};
use pes_runtime::{PacketBuf, Parsed, RequestKey, Runtime, RuntimeMsg, TitleProfile};
use pes_world::command::{Command, Event, Message};
use pes_world::ids::{ConnId, LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::World;
use tokio::sync::mpsc;

/// The narrowest profile that satisfies the runtime.
///
/// Commands are fed in directly here rather than parsed off a socket, so this
/// renders nothing and recognises nothing; what is under test is the drain that
/// happens after a turn, not the wire.
#[derive(Debug, Clone, Copy)]
struct SilentProfile {
    framing: Framing,
}

impl TitleProfile for SilentProfile {
    fn framing(&self) -> &Framing {
        &self.framing
    }

    fn variant(&self) -> pes_proto::Title {
        pes_proto::Title::Pes6
    }

    fn render(&self, _message: &Message, _out: &mut PacketBuf) {}

    fn parse(&self, _conn: ConnId, packet: &Packet) -> Parsed {
        Parsed::Unhandled(RequestKey::Id(packet.id))
    }
}

fn profile() -> SilentProfile {
    SilentProfile {
        framing: Framing::PES6,
    }
}

fn world() -> World {
    World::new([pes_world::world::LobbyConfig {
        id: LobbyId(1),
        name: "Test".into(),
        capacity: 50,
        max_rooms: 10,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }])
}

fn account(id: u32) -> Account {
    Account {
        id: UserId(id),
        display_name: Name::new(format!("p{id}")),
        external_id: None,
        relay: RelayPolicy::Direct,
    }
}

/// One turn, one drain. The sink sees what the World produced.
#[tokio::test]
async fn an_event_the_world_produces_reaches_the_sink() {
    let (tx, mut rx) = mpsc::channel(8);
    let (mut rt, handle) = Runtime::new(world(), profile(), 64);
    rt = rt.with_event_sink(tx);

    for (conn, id) in [(1u64, 10u32), (2, 20)] {
        // The session, and with it the connection's title, comes from this.
        // Without it the World has nobody to authenticate.
        let (writer, _rx) = mpsc::channel(8);
        handle
            .send(RuntimeMsg::Connected {
                conn: ConnId(conn),
                writer,
                title: Some(pes_proto::Title::Pes6),
            })
            .await;
        handle
            .send(RuntimeMsg::Command(Command::Authenticated {
                conn: ConnId(conn),
                account: account(id),
                profiles: vec![Profile::new(
                    ProfileId(id as i32),
                    UserId(id),
                    Name::new(format!("p{id}")),
                )],
            }))
            .await;
        handle
            .send(RuntimeMsg::Command(Command::SelectProfile {
                conn: ConnId(conn),
                profile: ProfileId(id as i32),
            }))
            .await;
    }
    // A durable fact, and it takes both sides: asking produces an offer, and
    // only accepting produces the friendship.
    handle
        .send(RuntimeMsg::Command(Command::AddFriend {
            conn: ConnId(1),
            profile: ProfileId(20),
        }))
        .await;
    handle
        .send(RuntimeMsg::Command(Command::RespondToFriendRequest {
            conn: ConnId(2),
            accept: true,
        }))
        .await;
    drop(handle);
    rt.run().await;

    let mut seen: Vec<Event> = Vec::new();
    while let Ok(batch) = rx.try_recv() {
        seen.extend(batch);
    }
    assert!(
        seen.contains(&Event::FriendAdded {
            a: UserId(20),
            b: UserId(10)
        }) || seen.contains(&Event::FriendAdded {
            a: UserId(10),
            b: UserId(20)
        }),
        "the friendship the World recorded must reach the sink: {seen:?}",
    );
}

/// No sink is the default and must stay harmless. A deployment with no database
/// runs exactly as it did before this existed.
#[tokio::test]
async fn a_runtime_with_no_sink_still_runs() {
    let (mut rt, handle) = Runtime::new(world(), profile(), 64);
    let (writer, _rx) = mpsc::channel(8);
    handle
        .send(RuntimeMsg::Connected {
            conn: ConnId(1),
            writer,
            title: Some(pes_proto::Title::Pes6),
        })
        .await;
    handle
        .send(RuntimeMsg::Command(Command::Authenticated {
            conn: ConnId(1),
            account: account(10),
            profiles: Vec::new(),
        }))
        .await;
    drop(handle);
    rt.run().await;
    assert_eq!(
        rt.events_dropped(),
        0,
        "nothing is dropped when nothing is watching"
    );
}

/// A sink that has stopped reading must not stall the World. The events are
/// lost and counted, which is the trade the projector's own queue makes.
#[tokio::test]
async fn a_full_sink_is_dropped_rather_than_waited_on() {
    // Depth one, and never read from.
    let (tx, rx) = mpsc::channel(1);
    let (mut rt, handle) = Runtime::new(world(), profile(), 256);
    rt = rt.with_event_sink(tx);

    for (conn, id) in [(1u64, 10u32), (2, 20), (3, 30)] {
        let (writer, _rx) = mpsc::channel(8);
        handle
            .send(RuntimeMsg::Connected {
                conn: ConnId(conn),
                writer,
                title: Some(pes_proto::Title::Pes6),
            })
            .await;
        handle
            .send(RuntimeMsg::Command(Command::Authenticated {
                conn: ConnId(conn),
                account: account(id),
                profiles: vec![Profile::new(
                    ProfileId(id as i32),
                    UserId(id),
                    Name::new(format!("p{id}")),
                )],
            }))
            .await;
    }
    // Each of these is its own turn, so each drains separately and the second
    // onwards find the channel full.
    for target in [20i32, 30] {
        handle
            .send(RuntimeMsg::Command(Command::AddFriend {
                conn: ConnId(1),
                profile: ProfileId(target),
            }))
            .await;
        tokio::task::yield_now().await;
    }
    drop(handle);
    rt.run().await;
    drop(rx);
    // The point is that `run` returned at all. Whether anything was dropped
    // depends on how the turns coalesced, which is not this test's business.
}
