//! The key-value era on the real `World`, end to end.
//!
//! Two connections, one lobby, and a chat message that reaches the other player
//! by answering a watch it armed earlier. That is the whole mechanism of this
//! era in one test: a command changes shared state, and somebody else hears
//! about it on a request they left outstanding.

use pes_era_keyvalue::bridge::{answers, UNSOLICITED};
use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::parked::{Parked, UNCORRELATED};
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Effect, Message};
use pes_world::ids::{LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, ConnId, LobbyConfig, World};

fn profile_service() -> LobbyProfile {
    LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default())
}

fn packet(command: &str, rqid: i64, fields: &[(&str, &str)], nums: &[(&str, i64)]) -> Packet {
    let cipher = LoginCipher::pes2013().unwrap();
    let mut m = KvMessage::new();
    m.set_num(envelope::RQID, rqid);
    m.set_text(envelope::MSG, command);
    m.set_text(envelope::SVRTYPE, Context::Lobby.svrtype());
    for (k, v) in fields {
        m.set_text(k, v);
    }
    for (k, v) in nums {
        m.set_num(k, *v);
    }
    Packet::new(
        ENVELOPE_ID,
        rqid as u32,
        envelope::encode_body(&cipher, &m).unwrap(),
    )
}

fn routed(service: &LobbyProfile, packet: &Packet) -> Command {
    let mut out = PacketBuf::new();
    assert!(
        !service.handle_directly(packet, &mut out),
        "should be routed, not answered"
    );
    match service.parse(ConnId(1), packet) {
        Parsed::Command(c) => c,
        other => panic!("expected a command, got {other:?}"),
    }
}

/// Decode what a render produced.
fn rendered(service: &LobbyProfile, correlation: i64, message: &Message) -> Vec<KvMessage> {
    let mut out = PacketBuf::new();
    service.render_with(correlation, message, &mut out);
    let cipher = LoginCipher::pes2013().unwrap();
    // A long reply goes out split across the chunk ids; put it back together
    // the way the client does before reading it.
    let mut messages = Vec::new();
    let mut pieces: Vec<u8> = Vec::new();
    for (id, body) in out.iter() {
        match envelope::Chunk::of(id) {
            None => {
                assert_eq!(
                    id, ENVELOPE_ID,
                    "replies travel on the envelope or the chunk ids"
                );
                messages.push(
                    envelope::decode_body(&cipher, body).expect("a reply we sent must decode"),
                );
            }
            Some(kind) => {
                let plain = envelope::decrypt_body(&cipher, body).expect("a chunk decrypts");
                let (slice, _) = envelope::chunk_slice(kind, &plain).expect("a chunk parses");
                pieces.extend_from_slice(slice);
                if kind == envelope::Chunk::Last {
                    let text = String::from_utf8_lossy(&pieces)
                        .trim_end_matches('\0')
                        .to_string();
                    messages.push(KvMessage::parse_payload(&text));
                    pieces.clear();
                }
            }
        }
    }
    messages
}

fn world() -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "England".into(),
        capacity: 10,
        max_rooms: 4,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: Title::Pes2013,
    }])
}

fn seat(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(n as u64);
    w.apply(Command::Connected {
        conn,
        title: Title::Pes2013,
    });
    w.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(n),
            display_name: Name::new(format!("user{n}")),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(
            ProfileId(n as i32),
            UserId(n),
            Name::new(format!("p{n}")),
        )],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n as i32),
    });
    conn
}

/// The commands the bridge claims become real `World` commands.
#[test]
fn a_bridged_command_becomes_a_world_command() {
    let s = profile_service();
    assert_eq!(
        routed(&s, &packet("CMD_JOIN_BLOCK", 1, &[], &[("index", 1)])),
        Command::EnterLobby {
            conn: ConnId(1),
            lobby: LobbyId(1)
        },
    );
    assert_eq!(
        routed(
            &s,
            &packet("CMD_CREATEJOIN_ROOM", 2, &[("name", "my room")], &[])
        ),
        Command::CreateRoom {
            conn: ConnId(1),
            name: "my room".into(),
            password: None,
            capacity: None
        },
    );
    assert_eq!(
        routed(
            &s,
            &packet("CMD_SEND_TEXTCHAT", 3, &[("text", "hello")], &[])
        ),
        Command::Chat {
            conn: ConnId(1),
            text: "hello".into()
        },
    );
    assert_eq!(
        routed(&s, &packet("CMD_JOIN_ROOM", 4, &[], &[("room_id", 7)])),
        Command::JoinRoom {
            conn: ConnId(1),
            room: RoomId(7),
            password: None
        },
    );
}

/// An empty password field is not a password. The client sends it either way.
#[test]
fn an_empty_password_is_not_a_password() {
    let s = profile_service();
    let with = routed(
        &s,
        &packet(
            "CMD_CREATEJOIN_ROOM",
            1,
            &[("name", "r"), ("password", "")],
            &[],
        ),
    );
    assert_eq!(
        with,
        Command::CreateRoom {
            conn: ConnId(1),
            name: "r".into(),
            password: None,
            capacity: None
        }
    );
}

/// A command the bridge does not claim is still answered by the handlers behind
/// it, so adding the bridge regressed nothing.
#[test]
fn an_unbridged_command_still_reaches_the_handlers_behind_it() {
    // Named rather than assumed: this test is only meaningful for a command the
    // bridge does not claim, and its previous examples, `CMD_GET_PLAYERINFO`
    // and then `CMD_GET_RANKING`, became bridged ones. Asserting the premise is
    // what makes that visible instead of turning the test into a tautology.
    const UNBRIDGED: &str = "CMD_GET_TOPMENU_INFO";
    assert!(
        !pes_era_keyvalue::bridge::BRIDGED.contains(&UNBRIDGED),
        "{UNBRIDGED} is bridged now; pick another for this test",
    );
    let s = profile_service();
    let mut out = PacketBuf::new();
    assert!(
        s.handle_directly(&packet(UNBRIDGED, 1, &[], &[]), &mut out),
        "the menu handler still answers its own commands",
    );
}

/// The whole point. Two players in a lobby, one talks, and the other hears it as
/// a reply to the watch it armed - carrying its own number for that watch.
#[test]
fn a_chat_message_reaches_the_other_player_through_its_own_parked_watch() {
    let mut w = world();
    let speaker = seat(&mut w, 1);
    let listener = seat(&mut w, 2);
    w.apply(Command::JoinLobby {
        conn: speaker,
        lobby: LobbyId(1),
    });
    w.apply(Command::JoinLobby {
        conn: listener,
        lobby: LobbyId(1),
    });

    let service = profile_service();

    // The listener arms its chat watch under rqid 42.
    let arm = packet("CMD_WATCH_TEXTCHAT", 42, &[], &[]);
    let park = service.park(&arm).expect("arming a watch is remembered");
    assert_eq!(park.command, "CMD_WATCH_TEXTCHAT");
    assert_eq!(park.correlation, 42);
    let mut listener_parked = Parked::new();
    listener_parked.park(&park.command, park.correlation);

    // The speaker says something, through the real command path.
    let said = routed(
        &service,
        &packet("CMD_SEND_TEXTCHAT", 7, &[("text", "hello")], &[]),
    );
    let outcome = w.apply(match said {
        Command::Chat { text, .. } => Command::Chat {
            conn: speaker,
            text,
        },
        other => panic!("expected chat, got {other:?}"),
    });

    // Find what the World sends to the listener.
    let message = outcome
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Broadcast { conns, message } if conns.contains(&listener) => Some(message),
            Effect::Send { conn, message } if *conn == listener => Some(message),
            _ => None,
        })
        .expect("the listener must be told");

    // It is delivered on the watch the listener armed, with the listener's own
    // number for it.
    assert_eq!(answers(message), Some("CMD_WATCH_TEXTCHAT"));
    let correlation = service.correlation(&listener_parked, message);
    assert_eq!(
        correlation, 42,
        "the listener's own rqid, not the speaker's 7"
    );

    let replies = rendered(&service, correlation, message);
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].command(), Some("CMD_WATCH_TEXTCHAT"));
    assert_eq!(replies[0].num(envelope::RQID), Some(42));
    // `statement`, the field the PES 2013 parser reads (`FUN_005587a0`).
    assert_eq!(replies[0].text("statement"), Some("hello"));
    assert_eq!(replies[0].text("name"), Some("p1"), "who said it");
}

/// A player with no chat watch armed gets the unsolicited number rather than
/// somebody else's. The client arms a watch only when its screen changes, so this
/// is the common case rather than an edge one.
#[test]
fn a_player_with_nothing_armed_gets_the_unsolicited_number() {
    let service = profile_service();
    let chat = Message::ChatPosted(pes_world::model::ChatMessage {
        from: ProfileId(1),
        from_name: Name::new("p1"),
        text: "hello".into(),
        echo: None,
    });
    assert_eq!(service.correlation(&Parked::new(), &chat), UNSOLICITED);
    assert_eq!(UNSOLICITED, UNCORRELATED);
}

/// Only a watch is remembered. Every other request is answered once and there is
/// nothing outstanding to record.
#[test]
fn every_request_is_remembered_not_only_a_watch() {
    let service = profile_service();
    // Every request is remembered, because an ordinary reply has to carry its
    // request's number just as much as a watch delivery does.
    for (command, rqid) in [
        ("CMD_SEND_TEXTCHAT", 7),
        ("CMD_GET_BLOCKLIST", 8),
        ("CMD_WATCH_ROOMLIST", 9),
    ] {
        let park = service
            .park(&packet(command, rqid, &[("text", "x")], &[]))
            .unwrap_or_else(|| panic!("{command} should be remembered"));
        assert_eq!(park.command, command);
        assert_eq!(park.correlation, rqid);
    }
}

/// A service that reaches shared state must be serialised behind the task that
/// owns it; one that answers from configuration must not be.
#[test]
fn only_the_service_that_reaches_the_world_gives_up_its_own_task() {
    assert!(
        !profile_service().is_stateless(),
        "the lobby reaches the World"
    );
    assert!(
        LobbyProfile::stateless(Title::Pes2013, MenuHandler::default()).is_stateless(),
        "and a deployment without one keeps its own task",
    );
    assert!(
        pes_era_keyvalue::GateProfile::new(Title::Pes2013).is_stateless(),
        "the gate answers from configuration and scales across cores",
    );
}

/// A refusal names the command it refuses, because that is what the client
/// matches a reply to its request by.
#[test]
fn a_refusal_names_the_command_it_refuses() {
    let service = profile_service();
    let replies = rendered(
        &service,
        5,
        &Message::Rejected {
            operation: pes_world::command::Operation::JoinRoom,
            reason: pes_world::command::Reject::RoomFull,
        },
    );
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].command(), Some("CMD_JOIN_ROOM"));
    // The client's own name for a full room, from its table for this command.
    assert_eq!(replies[0].text(envelope::RESULT), Some("ERR_ROOMISFULL"));
    assert_eq!(
        replies[0].num(envelope::RQID),
        Some(5),
        "the request that was refused"
    );
}

/// The bug this found: an ordinary reply went out with `rqid=0` because only
/// watches were remembered. A client matches a reply to its request by that
/// number, so zero means it matches nothing.
#[test]
fn an_ordinary_reply_carries_the_number_of_the_request_that_caused_it() {
    let service = profile_service();

    // The client asked for the block list under 31.
    let park = service
        .park(&packet("CMD_GET_BLOCKLIST", 31, &[], &[]))
        .expect("remembered");
    let mut parked = Parked::new();
    parked.park(&park.command, park.correlation);

    let message = Message::LobbyList(vec![pes_world::model::LobbySummary {
        id: LobbyId(1),
        name: "England".into(),
        occupants: 2,
        capacity: 10,
        type_code: 0,
    }]);
    assert_eq!(answers(&message), Some("CMD_GET_BLOCKLIST"));

    let correlation = service.correlation(&parked, &message);
    assert_eq!(correlation, 31, "not zero, and not somebody else's number");

    let replies = rendered(&service, correlation, &message);
    assert_eq!(replies[0].num(envelope::RQID), Some(31));
    assert_eq!(replies[0].command(), Some("CMD_GET_BLOCKLIST"));
    assert_eq!(replies[0].num("count"), Some(1));
}

/// And a refusal carries the number of the request it refuses, for the same
/// reason.
#[test]
fn a_refusal_carries_the_number_of_the_request_it_refuses() {
    let service = profile_service();
    let park = service
        .park(&packet("CMD_JOIN_ROOM", 19, &[], &[("room_id", 3)]))
        .unwrap();
    let mut parked = Parked::new();
    parked.park(&park.command, park.correlation);

    let refusal = Message::Rejected {
        operation: pes_world::command::Operation::JoinRoom,
        reason: pes_world::command::Reject::RoomFull,
    };
    assert_eq!(service.correlation(&parked, &refusal), 19);
}

/// A profile id is signed on the wire, so a derived one has to stay positive.
/// The first version hashed into the sign bit and sent `pid=-2027809817`.
#[test]
fn a_derived_profile_id_is_never_negative() {
    let s = profile_service();
    // ASCII only: the payload grammar rejects anything else, which is a property
    // of the protocol rather than of this bridge. See `pes_proto::kv`.
    for name in [
        "alice",
        "bob",
        "",
        "a very long player name indeed",
        "~!@#$%",
    ] {
        let routed = routed(&s, &packet("CMD_LOGIN", 1, &[("loginid", name)], &[]));
        match routed {
            Command::Authenticated {
                profiles, account, ..
            } => {
                assert!(profiles[0].id.0 > 0, "{name} produced {}", profiles[0].id.0);
                assert!(account.id.get() > 0, "{name}");
            }
            other => panic!("expected authentication, got {other:?}"),
        }
    }
}

/// The same name is the same account every time, or a player would be a
/// stranger to their own friends on each login.
#[test]
fn the_same_name_is_the_same_account_each_time() {
    let s = profile_service();
    let id_of = |name: &str| match routed(&s, &packet("CMD_LOGIN", 1, &[("loginid", name)], &[])) {
        Command::Authenticated { account, .. } => account.id,
        other => panic!("{other:?}"),
    };
    assert_eq!(id_of("alice"), id_of("alice"));
    assert_ne!(id_of("alice"), id_of("bob"));
}

/// The payload grammar is ASCII, so a name that is not gets rejected at the
/// frame layer rather than reaching the World mangled.
#[test]
fn a_non_ascii_name_never_reaches_the_world() {
    let s = profile_service();
    let mut out = PacketBuf::new();
    let p = packet("CMD_LOGIN", 1, &[("loginid", "\u{3b6}")], &[]);
    assert!(!s.handle_directly(&p, &mut out));
    assert!(
        matches!(s.parse(ConnId(1), &p), Parsed::Unhandled(_)),
        "a body that is not ASCII does not decode, so nothing is built from it",
    );
}

/// Two paths answer the same command, and they must agree.
///
/// `CMD_GET_BLOCKLIST` is answered from configuration by `MenuHandler` when
/// there is no World behind the service, and from shared state by `WorldBridge`
/// when there is. They drifted: a capture corrected the entry spelling from
/// `bklist[i].svrname` to a list of records with a `name` field, the correction
/// was applied to the handler, and the bridge kept the disproven spelling. No
/// test compared them, so nothing failed.
///
/// The room list had the same split, and the bridge was additionally sending one
/// frame where the recorded session carries four.
mod the_two_paths_agree {
    use super::*;
    use pes_era_keyvalue::bridge::WorldBridge;
    use pes_era_keyvalue::menu::{Block, MenuHandler, BLOCK_LIST};
    use pes_era_keyvalue::service::ContextHandler;
    use pes_world::model::LobbySummary;

    fn blocks() -> Vec<Block> {
        vec![Block::new("Beginner", 100), Block::new("Standard", 100)]
    }

    fn summaries() -> Vec<LobbySummary> {
        blocks()
            .iter()
            .enumerate()
            .map(|(i, b)| LobbySummary {
                id: LobbyId(i as u16 + 1),
                name: b.name.clone(),
                occupants: 0,
                capacity: b.max_players as u16,
                type_code: 0,
            })
            .collect()
    }

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, 4);
        m.set_text(envelope::MSG, command);
        m
    }

    #[test]
    fn the_block_list_has_one_shape_whichever_path_answers() {
        let stateless = MenuHandler::default()
            .with_blocks(blocks())
            .answer(&request("CMD_GET_BLOCKLIST"))
            .expect("answered");
        let bridged = WorldBridge::default().render(&Message::LobbyList(summaries()));
        assert_eq!(bridged.len(), 1);

        // Both paths carry `rqid` differently - the bridge leaves it to the
        // service - so the comparison is of the keys that spell the list.
        let from_handler = block_keys(&stateless);
        let from_bridge = block_keys(&bridged[0]);
        assert_eq!(from_handler, from_bridge);
        assert_eq!(stateless.num("count"), Some(2));
        assert_eq!(
            stateless.list(BLOCK_LIST).unwrap()[0].text("name"),
            Some("Beginner")
        );
        let ids: Vec<_> = bridged[0]
            .list(BLOCK_LIST)
            .unwrap()
            .iter()
            .map(|b| b.num("block_id"))
            .collect();
        let world: Vec<_> = summaries()
            .iter()
            .map(|l| Some(i64::from(l.id.0)))
            .collect();
        assert_eq!(ids, world, "the bridge lists the World's lobby ids");
    }

    /// The block list and its count as the payload spells them, entries in order.
    ///
    /// Without `block_id`, the one field the two paths number differently on
    /// purpose: the stateless handler has only positions, and the bridge sends
    /// the World's own lobby id so that `CMD_JOIN_BLOCK` maps straight back.
    fn block_keys(reply: &KvMessage) -> Vec<String> {
        let mut out = vec![format!("count={:?}", reply.num("count"))];
        for entry in reply.list(BLOCK_LIST).expect("a nested list") {
            let fields: Vec<String> = entry
                .to_payload()
                .split(',')
                .filter(|f| !f.starts_with("block_id="))
                .map(str::to_string)
                .collect();
            out.push(fields.join(","));
        }
        out
    }

    /// The field name that was disproven, asserted absent. A payload carrying it
    /// looks well-formed and sends the client nowhere.
    #[test]
    fn neither_path_writes_the_wrong_name_field() {
        let bridged = WorldBridge::default().render(&Message::LobbyList(summaries()));
        let payload = bridged[0].to_payload();
        assert!(!payload.contains("svrname"), "{payload}");
        assert!(payload.contains("bklist=[{"), "a nested literal: {payload}");
        assert!(
            !payload.contains("bklist["),
            "never an indexed key: {payload}"
        );
    }

    /// The room list is four frames, and its entries are records rather than
    /// indexed keys.
    #[test]
    fn the_room_list_is_a_four_frame_run_of_records() {
        use pes_era_keyvalue::lists::ROOM_LIST;
        let frames = WorldBridge::default().render(&Message::RoomList(Vec::new()));
        assert_eq!(
            frames.len(),
            4,
            "an acknowledgement, a start, the data, an end"
        );
        assert_eq!(frames[0].command(), Some(ROOM_LIST.request));
        assert_eq!(frames[1].command(), Some(ROOM_LIST.start));
        assert_eq!(frames[2].command(), Some(ROOM_LIST.data));
        assert_eq!(frames[3].command(), Some(ROOM_LIST.end));
        assert_eq!(frames[2].num(ROOM_LIST.count), Some(0));
        assert!(
            frames[2].list(ROOM_LIST.entries).is_some(),
            "records, not indexed keys"
        );
        assert!(!frames[2].to_payload().contains("roomlist["));
    }
}

// --- Commands that used to be refused by a rule ---
//
// `crate::catalog` refuses a mutation nobody mapped, because answering one with
// success is a claim the server cannot back. These commands are no longer in
// that position: they reach the World, which changes real state and emits the
// durable event `pes_storage` persists. The tests below are about that chain,
// not about the reply's field names, most of which the client's own tables do
// not settle.

/// The whole point, in one test: a friendship made over this era's wire, the
/// durable fact that comes out of it, and both players' lists agreeing.
#[test]
fn a_friendship_made_over_the_wire_produces_the_event_that_gets_persisted() {
    let s = profile_service();
    let mut w = world();
    let a = seat(&mut w, 1);
    let b = seat(&mut w, 2);

    // One asks.
    let ask = routed(
        &s,
        &packet("CMD_SEND_FRIENDREQ", 1, &[("to_pid", "2")], &[]),
    );
    assert_eq!(
        ask,
        Command::AddFriend {
            conn: a,
            profile: ProfileId(2)
        }
    );
    let out = w.apply(ask);
    assert!(out.events.is_empty(), "asking is not yet a durable fact");

    // The other accepts, on their own connection.
    let reply = routed(
        &s,
        &packet("CMD_REPLY_FRIENDREQ", 2, &[("answer", "YES")], &[]),
    );
    // The harness routes every packet as connection one; the World needs this
    // to arrive as connection two, which is who the offer went to.
    let reply = match reply {
        Command::RespondToFriendRequest { accept, .. } => {
            Command::RespondToFriendRequest { conn: b, accept }
        }
        other => panic!("expected a friend-request response, got {other:?}"),
    };
    let out = w.apply(reply);

    assert!(
        out.events
            .contains(&pes_world::command::Event::FriendAdded {
                a: UserId(2),
                b: UserId(1),
            }),
        "the durable fact the database stores: {:?}",
        out.events,
    );
}

/// PES 2013's answer names the asker, so one of several waiting offers can be
/// answered; without `from_pid` the oldest is.
#[test]
fn a_friend_reply_naming_its_asker_carries_the_asker() {
    let s = profile_service();
    let named = routed(
        &s,
        &packet(
            "CMD_REPLY_FRIENDREQ",
            2,
            &[("answer", "NO"), ("from_pid", "7")],
            &[],
        ),
    );
    assert!(matches!(
        named,
        Command::RespondToFriendRequestFrom {
            from: ProfileId(7),
            accept: false,
            ..
        }
    ));
    let unnamed = routed(
        &s,
        &packet("CMD_REPLY_FRIENDREQ", 2, &[("answer", "YES")], &[]),
    );
    assert!(matches!(
        unnamed,
        Command::RespondToFriendRequest { accept: true, .. }
    ));
}

/// Removing a friend reaches the World too, which is the case
/// `crate::catalog`'s refusal rule names by name.
#[test]
fn removing_a_friend_is_a_world_command_and_not_a_refusal() {
    let s = profile_service();
    assert_eq!(
        routed(&s, &packet("CMD_DEL_FRIEND", 1, &[], &[("from_pid", 9)])),
        Command::RemoveFriend {
            conn: ConnId(1),
            profile: ProfileId(9)
        },
    );
}

/// The blacklist pair has no request fields in the extraction at all, so the
/// player id is read under whichever spelling arrives. Both are exercised.
#[test]
fn a_player_id_is_read_under_any_of_this_eras_spellings() {
    let s = profile_service();
    for (field, as_text) in [("pid", false), ("to_pid", true), ("from_pid", false)] {
        let p = if as_text {
            packet("CMD_ADD_BLACKLIST", 1, &[(field, "4")], &[])
        } else {
            packet("CMD_ADD_BLACKLIST", 1, &[], &[(field, 4)])
        };
        assert_eq!(
            routed(&s, &p),
            Command::BlockPlayer {
                conn: ConnId(1),
                profile: ProfileId(4)
            },
            "{field}",
        );
    }
}

/// One list in the World, two commands here. Both counts go out, and the client
/// reads whichever belongs to the request it made.
#[test]
fn the_social_list_answers_the_friends_and_the_blocked_halves_separately() {
    let s = profile_service();
    let entries = vec![
        pes_world::model::SocialEntry {
            profile: ProfileId(2),
            name: Name::new("friend"),
            blocked: false,
            online: true,
            location: None,
        },
        pes_world::model::SocialEntry {
            profile: ProfileId(3),
            name: Name::new("blocked"),
            blocked: true,
            online: false,
            location: None,
        },
    ];
    let replies = rendered(&s, 1, &Message::FriendList(entries));
    let friends = replies
        .iter()
        .find(|m| m.text("msg") == Some("CMD_GET_FRIENDLIST"))
        .unwrap();
    let blocked = replies
        .iter()
        .find(|m| m.text("msg") == Some("CMD_GET_BLACKLIST"))
        .unwrap();
    assert_eq!(friends.num("friend_num"), Some(1), "one friend, not two");
    assert_eq!(blocked.num("count"), Some(1), "one blocked, not two");
}

/// A message that could answer either command is correlated against what the
/// connection actually has outstanding, not against a fixed choice.
#[test]
fn a_social_list_is_correlated_to_whichever_half_was_asked_for() {
    let s = profile_service();
    let message = Message::FriendList(Vec::new());

    let mut parked = Parked::default();
    parked.park("CMD_GET_BLACKLIST", 77);
    assert_eq!(
        s.correlation(&parked, &message),
        77,
        "the blacklist request is the one outstanding, so it is the one answered",
    );

    let mut parked = Parked::default();
    parked.park("CMD_GET_FRIENDLIST", 88);
    assert_eq!(s.correlation(&parked, &message), 88);
}

/// Ordinary requests stay parked after they are answered, so an older
/// `CMD_GET_FRIENDLIST` must not outrank a newer `CMD_GET_BLACKLIST`, in every
/// title that shares the bridge.
#[test]
fn every_title_answers_the_newest_of_the_social_requests() {
    for title in [
        Title::Pes2010,
        Title::Pes2011,
        Title::Pes2012,
        Title::Pes2013,
        Title::Pes2021,
    ] {
        let s = LobbyProfile::menu_and_rooms(title, MenuHandler::default());
        let message = Message::FriendList(Vec::new());
        let mut parked = Parked::default();
        parked.park("CMD_GET_FRIENDLIST", 7);
        parked.park("CMD_GET_BLACKLIST", 266);
        assert_eq!(s.correlation(&parked, &message), 266, "{title:?}");
        parked.park("CMD_GET_FRIENDLIST", 267);
        assert_eq!(s.correlation(&parked, &message), 267, "{title:?}");
    }
}

/// A room created at login-time numbering and a later join: the join reply
/// carries the join's `rqid`, not the earlier create's.
#[test]
fn a_room_join_reply_is_not_stamped_with_an_earlier_create() {
    for title in [Title::Pes2013, Title::Pes2021] {
        let s = LobbyProfile::menu_and_rooms(title, MenuHandler::default());
        let message = Message::RoomJoined {
            room: pes_world::ids::RoomId(1),
            match_time: None,
        };
        let mut parked = Parked::default();
        parked.park("CMD_CREATEJOIN_ROOM", 12);
        parked.park("CMD_JOIN_ROOM", 40);
        assert_eq!(s.correlation(&parked, &message), 40, "{title:?}");
    }
}

/// A watch's push keeps the watch's own `rqid` even when a later one-shot
/// request is parked: watch sets are not newest-wins.
#[test]
fn a_watch_push_keeps_the_watch_rqid() {
    let s = LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default());
    let mut parked = Parked::default();
    parked.park("CMD_REQWATCHL_BLOCKPLAYERLIST", 5);
    parked.park("MSG_REQBLOCKPLAYERLIST", 90);
    let message = Message::LobbyUserList {
        users: Vec::new(),
        seated: Vec::new(),
    };
    assert_eq!(s.correlation(&parked, &message), 5);
}

/// Communities are the World's groups. Creating one reaches it, with its
/// description, and joining one needs nobody's approval in this title. See
/// `pes_era_keyvalue::pes2013_commu`.
#[test]
fn a_community_is_a_group() {
    let s = profile_service();
    assert_eq!(
        routed(
            &s,
            &packet("CMD_CREATE_COMMU", 1, &[("commu_name", "House")], &[])
        ),
        Command::FoundGroup {
            conn: ConnId(1),
            name: "House".into(),
            comment: String::new()
        },
    );
    assert_eq!(
        routed(&s, &packet("CMD_JOIN_COMMU", 2, &[], &[("commu_id", 3)])),
        Command::JoinGroup {
            conn: ConnId(1),
            group: pes_world::ids::GroupId(3)
        },
    );
}

/// Every command the bridge claims must actually map to something. A name in
/// `BRIDGED` that produces no command is worse than one that is absent: the
/// bridge swallows it and the handlers behind it never see it.
#[test]
fn every_bridged_command_produces_a_world_command() {
    let s = profile_service();
    for command in pes_era_keyvalue::bridge::BRIDGED {
        // Fields for every spelling any of them wants, so one packet serves all.
        let p = packet(
            command,
            1,
            &[
                ("name", "x"),
                ("commu_name", "x"),
                ("answer", "YES"),
                ("pname", "x"),
            ],
            &[("pid", 1), ("index", 1), ("room_id", 1), ("commu_id", 1)],
        );
        let mut out = PacketBuf::new();
        assert!(
            !s.handle_directly(&p, &mut out),
            "{command} should be routed"
        );
        assert!(
            matches!(s.parse(ConnId(1), &p), Parsed::Command(_)),
            "{command} is claimed by the bridge and maps to nothing",
        );
    }
}

/// Both paths answer `CMD_SET_CURRENTPLAYER` with the same shape.
///
/// The World's path sent `pid` and nothing else while the stateless handler sent
/// the whole session model, so which of the twenty-six fields a client got
/// depended on whether a World was configured. That is the drift
/// `menu::write_block_list` exists to prevent, in the other command.
#[test]
fn selecting_a_player_carries_the_session_model_on_either_path() {
    let s = profile_service();
    let routed = rendered(
        &s,
        1,
        &Message::LobbyProfileSelected(Box::new(Profile::new(
            ProfileId(1),
            UserId(1),
            Name::new("tester"),
        ))),
    );
    let reply = routed
        .iter()
        .find(|m| m.text("msg") == Some("CMD_SET_CURRENTPLAYER"))
        .unwrap();
    for field in ["useable_team_size", "mailcount", "chat_probi"] {
        assert!(
            reply.get(field).is_some(),
            "the World's path must send {field}"
        );
    }
    assert!(reply.num("pid").is_some(), "and still the pid");
    assert!(
        reply.len() > 20,
        "the session model is twenty-six fields, not one"
    );
}

/// One player, one id, whichever context answers.
///
/// The account context reports the player list and the World keys profiles for
/// the menu. They derived the id differently - 1 from a missing Steam id here,
/// `stable_id` of the name there - so a client was told `pid=1`, asked the menu
/// about `pid=1`, and got `NoSuchRoom` back from a World that had the same
/// player under a different number.
#[test]
fn a_player_has_the_same_id_in_the_account_context_and_the_world() {
    use pes_era_keyvalue::account::{AccountHandler, AccountStore};
    use pes_era_keyvalue::service::ContextHandler;

    let store = AccountStore::default();
    store.create("tester");
    let account = AccountHandler::for_title(Title::Pes2013).with_store(store);

    let mut ask = KvMessage::new();
    ask.set_text(envelope::MSG, "CMD_GET_PLAYERLIST");
    ask.set_num(envelope::RQID, 1);
    let reply = account.answer(&ask).expect("answered");
    let entries = reply.list("player_data").expect("a player list");
    let listed = entries[0].num("pid").expect("an id");

    // What the World would call the same player, through the same helper the
    // bridge uses when it invents a profile for a name.
    let mut w = world();
    let conn = seat(&mut w, 1);
    let _ = conn;
    let expected = i64::from(pes_era_keyvalue::bridge::stable_id_for("tester"));
    assert_eq!(
        listed, expected,
        "the account context and the World must agree"
    );
}

/// Everything the bridge actually routes is declared in `BRIDGED`.
///
/// The companion test above checks the other direction - that a declared
/// command maps to something. This one catches the slip that direction misses:
/// a command added to `command_for` and not to the list. Routing does not read
/// `BRIDGED`, so such a command is routed correctly while `commands()`,
/// `fidelity()` and every coverage count that reads the list are quietly wrong
/// about it.
///
/// `CMD_GET_PLAYERINFO` was in that state: mapped, correlated, rendered and
/// confirmed on the wire, and absent from the list it is supposed to be
/// declared in.
#[test]
fn every_command_the_bridge_routes_is_declared_in_bridged() {
    let s = profile_service();
    let mut undeclared = Vec::new();
    for command in pes_era_keyvalue::catalog::REQUESTS {
        let p = packet(
            command,
            1,
            &[
                ("name", "x"),
                ("commu_name", "x"),
                ("answer", "YES"),
                ("pname", "x"),
            ],
            &[("pid", 1), ("index", 1), ("room_id", 1), ("commu_id", 1)],
        );
        let mut out = PacketBuf::new();
        if s.handle_directly(&p, &mut out) {
            continue;
        }
        // PES 2013's community reads, team-rank matching and competitions are
        // routed by handlers in front of the bridge, which declare their own.
        if matches!(s.parse(ConnId(1), &p), Parsed::Command(_))
            && !pes_era_keyvalue::bridge::BRIDGED.contains(command)
            && !pes_era_keyvalue::pes2013_commu::COMMANDS.contains(command)
            && !pes_era_keyvalue::pes2013_teamrank::COMMANDS.contains(command)
            && !pes_era_keyvalue::pes2013_compe::COMMANDS.contains(command)
            && !pes_era_keyvalue::pes2013_session::COMMANDS.contains(command)
        {
            undeclared.push(*command);
        }
    }
    assert!(
        undeclared.is_empty(),
        "routed to the World and not in BRIDGED: {undeclared:?}"
    );
}

/// A PES 2013 room member is reachable only if its NTL report survives the trip
/// through the World and comes back out verbatim in the room player list.
mod ntl_addresses {
    use pes_era_keyvalue::bridge::WorldBridge;
    use pes_era_keyvalue::service::ContextHandler;
    use pes_proto::kv::KvMessage;
    use pes_world::command::{Command, Message};
    use pes_world::ids::{ProfileId, RoomId};
    use pes_world::model::PeerRecord;
    use pes_world::ConnId;

    /// The report a retail PES 2013 sends, fields as observed on the wire.
    fn report() -> KvMessage {
        let payload = r#"rqid=4,svrtype="MENU",ntl_nat_type=271581233,host_addr={address_family=1,sa_data="16620000C0A80095000000000000"},reflexive_addr={address_family=1,sa_data="16620000C0A80095000000000000"},relayed_addr={address_family=1,sa_data="0000000000000000000000000000"},client="NETCLIENT",msg="CMD_SEND_IPANDPORT_NTL""#;
        KvMessage::parse_payload(payload)
    }

    #[test]
    fn a_report_is_kept_as_it_was_sent() {
        let bridge = WorldBridge::default();
        let Some(Command::ReportAddresses { conn, addresses }) =
            bridge.world_side_effect(ConnId(9), &report())
        else {
            panic!("the report must reach the World");
        };
        assert_eq!(conn, ConnId(9));
        let ntl = addresses.ntl.expect("the NTL half");
        assert_eq!(ntl.nat_type, 271581233);
        assert_eq!(ntl.host, "16620000C0A80095000000000000");
        assert_eq!(ntl.relayed, "0000000000000000000000000000");
    }

    #[test]
    fn the_room_player_list_hands_each_member_on() {
        let bridge = WorldBridge::default();
        let Some(Command::ReportAddresses { addresses, .. }) =
            bridge.world_side_effect(ConnId(9), &report())
        else {
            panic!("no report");
        };
        let peers = vec![PeerRecord {
            profile: ProfileId(7),
            addresses,
            participant_slot: Some(0),
        }];
        let frames = bridge.render_world(&Message::PeerAddresses {
            room: RoomId(1),
            peers,
            relay: None,
            arrived: None,
        });
        assert_eq!(frames.len(), 1);
        let reply = &frames[0];
        assert_eq!(reply.command(), Some("CMD_REQWATCHL_ROOMPLAYERLIST_NTL"));
        assert_eq!(reply.num("roomplayer_list_num"), Some(1));
        assert_eq!(reply.text("list_type"), Some("ADD"));
        let member = &reply.list("roomplayer_list").unwrap()[0];
        assert_eq!(member.num("pid"), Some(7));
        assert_eq!(
            member.record("host_addr").and_then(|a| a.text("sa_data")),
            Some("16620000C0A80095000000000000")
        );
        let payload = reply.to_payload();
        assert!(
            payload
                .contains(r#"host_addr={address_family=1,sa_data="16620000C0A80095000000000000"}"#),
            "{payload}"
        );
    }
}

mod phantom {
    use pes_era_keyvalue::bridge::Phantom;

    /// The same layout as a real report: 192.168.0.149:5730 is what a retail
    /// client sent as `16620000C0A80095000000000000`.
    #[test]
    fn its_address_is_spelled_like_a_real_report() {
        let p = Phantom::parse("900@192.168.0.149:5730").expect("parses");
        assert_eq!(p.pid, 900);
        assert_eq!(p.sa_data(), "16620000C0A80095000000000000");
    }
}

/// A paired client's accept is routed to the World, which holds the
/// reservation, and the room it joins is answered as the accept, listing the
/// pairing's members.
#[test]
fn a_paired_players_accept_joins_the_reserved_room() {
    let s = profile_service();
    assert_eq!(
        routed(
            &s,
            &packet(
                "MSG_QUICK_ACCEPT_MATCH_OFFER_NTL",
                53,
                &[("result", "NOERR")],
                &[]
            )
        ),
        Command::AcceptQuickMatch { conn: ConnId(1) },
    );
    let member = |n: i32| pes_world::command::QuickMatchMember {
        profile: Profile::new(ProfileId(n), UserId(n as u32), Name::new(format!("p{n}"))),
        addresses: Default::default(),
        guests: false,
    };
    let conn = ConnId(4242);
    let paired = Message::QuickMatchPaired {
        room: RoomId(7),
        members: vec![member(2), member(1)],
    };
    let mut out = PacketBuf::new();
    s.render_for(conn, UNCORRELATED, &paired, &mut out);
    let mut out = PacketBuf::new();
    s.render_for(
        conn,
        UNCORRELATED,
        &Message::RoomJoined {
            room: RoomId(7),
            match_time: None,
        },
        &mut out,
    );
    let cipher = LoginCipher::pes2013().unwrap();
    let replies: Vec<KvMessage> = out
        .iter()
        .map(|(_, body)| envelope::decode_body(&cipher, body).expect("decodes"))
        .collect();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].command(),
        Some("MSG_QUICK_ACCEPT_MATCH_OFFER_RES_NTL")
    );
}

/// On the titles without list watches, a join is answered as a join: the
/// client matches the reply to its request by the command name.
#[test]
fn a_join_is_answered_under_its_own_name_on_every_title() {
    let service = LobbyProfile::menu_and_rooms(Title::Pes2011, MenuHandler::default());
    let conn = ConnId(77);
    let _ = service.parse(conn, &packet("CMD_JOIN_ROOM", 4, &[], &[("room_id", 3)]));
    let mut out = PacketBuf::new();
    service.render_for(
        conn,
        4,
        &Message::RoomJoined {
            room: pes_world::ids::RoomId(3),
            match_time: None,
        },
        &mut out,
    );
    let cipher = LoginCipher::pes2013().unwrap();
    let replies: Vec<KvMessage> = out
        .iter()
        .map(|(_, b)| envelope::decode_body(&cipher, b).unwrap())
        .collect();
    assert_eq!(replies[0].command(), Some("CMD_JOIN_ROOM"));
}

/// PES 2010's join reply names the room's owner, which only the member
/// addresses that follow the join carry: it is sent with them, first.
#[test]
fn a_pes2010_join_is_answered_with_the_owner_when_the_members_arrive() {
    let service = LobbyProfile::menu_and_rooms(Title::Pes2010, MenuHandler::default());
    let conn = ConnId(78);
    let _ = service.parse(conn, &packet("CMD_JOIN_ROOM", 4, &[], &[("room_id", 3)]));
    let cipher = LoginCipher::pes2013().unwrap();
    let decode = |out: &PacketBuf| -> Vec<KvMessage> {
        out.iter()
            .map(|(_, b)| envelope::decode_body(&cipher, b).unwrap())
            .collect()
    };
    let mut out = PacketBuf::new();
    service.render_for(
        conn,
        4,
        &Message::RoomJoined {
            room: pes_world::ids::RoomId(3),
            match_time: None,
        },
        &mut out,
    );
    assert!(decode(&out).is_empty(), "held for the owner's addresses");
    let owner = pes_world::model::PeerRecord {
        profile: ProfileId(9),
        addresses: Default::default(),
        participant_slot: None,
    };
    let mut out = PacketBuf::new();
    service.render_for(
        conn,
        UNCORRELATED,
        &Message::PeerAddresses {
            room: pes_world::ids::RoomId(3),
            peers: vec![owner],
            relay: None,
            arrived: None,
        },
        &mut out,
    );
    let replies = decode(&out);
    assert_eq!(replies[0].command(), Some("CMD_JOIN_ROOM"));
    assert_eq!(
        replies[0].record("room_owner").and_then(|o| o.num("pid")),
        Some(9)
    );
    assert_eq!(replies[1].command(), Some("MSG_REQRMEMBERLIST"));
}

fn decode_all(out: &PacketBuf) -> Vec<KvMessage> {
    let cipher = LoginCipher::pes2013().unwrap();
    out.iter()
        .map(|(_, b)| envelope::decode_body(&cipher, b).unwrap())
        .collect()
}

/// PES 2011's quick-match option reply needs its own four keys (READ, parser
/// 0x600637: any missing one is its error path), none of PES 2013's.
#[test]
fn pes2011_quick_match_options_carry_the_keys_its_client_reads() {
    let service = LobbyProfile::menu_and_rooms(Title::Pes2011, MenuHandler::default());
    let ask = packet("CMD_GET_QUICKMATCHOPTION", 9, &[], &[]);
    let mut out = PacketBuf::new();
    assert!(service.handle_directly(&ask, &mut out));
    let reply = &decode_all(&out)[0];
    assert_eq!(reply.text("opp_lang"), Some("ANY"));
    for flag in ["oc_is_rating_rank", "oc_is_rating_free", "ml_is_division"] {
        assert_eq!(reply.text(flag), Some("NO"), "{flag}");
    }
    assert_eq!(reply.text("is_rating"), None);

    let other = LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default());
    let mut out = PacketBuf::new();
    assert!(other.handle_directly(&ask, &mut out));
    assert_eq!(
        decode_all(&out)[0].text("is_rating"),
        Some("0"),
        "PES 2013 unchanged"
    );
}

/// The survivor of a killed opponent sat on a black screen after Close
/// (OBSERVED 2026-10-13): its next scene waits for the room to be `WAITING`
/// (READ, 0x7a00c0 through 0x74db90), which on this path no client reports.
/// The push follows the forfeit report, never the `RESULT` push itself, since
/// the client keeps only the latest room state.
#[test]
fn a_pes2010_survivor_s_room_goes_back_to_waiting_after_its_forfeit_report() {
    let service = LobbyProfile::menu_and_rooms(Title::Pes2010, MenuHandler::default());
    let conn = ConnId(32);
    let result = Message::MatchResult {
        room: RoomId(3),
        winner: Some(pes_world::model::Side::Home),
        reason: pes_world::command::MatchEndReason::Forfeited,
        score: Default::default(),
        home: Some(ProfileId(11)),
        away: Some(ProfileId(12)),
        lines: Vec::new(),
        session: None,
    };
    let mut out = PacketBuf::new();
    service.render_for(conn, UNCORRELATED, &result, &mut out);
    let pushed = decode_all(&out);
    assert_eq!(pushed.len(), 1, "{pushed:?}");
    assert_eq!(pushed[0].text("state"), Some("RESULT"));

    let _ = service.parse(conn, &packet("CMD_GET_GAMEADDPOINT", 21, &[], &[]));
    let mut out = PacketBuf::new();
    service.render_for(conn, UNCORRELATED, &result, &mut out);
    assert_eq!(decode_all(&out)[0].command(), Some("CMD_GET_GAMEADDPOINT"));

    let forfeit = packet("CMD_SET_FORFEITEDGAMEEND", 22, &[], &[]);
    let mut direct = PacketBuf::new();
    assert!(service.handle_directly(&forfeit, &mut direct));
    let sent = decode_all(&direct);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0].command(), Some("CMD_SET_FORFEITEDGAMEEND"));
    assert_eq!(sent[1].command(), Some("CMD_WATCH_ROOMSTATE"));
    assert_eq!(sent[1].text("event"), Some("StateChanged"));
    assert_eq!(sent[1].text("state"), Some("WAITING"));
    assert_eq!(sent[1].num("owner_pid"), Some(11));

    let mut again = PacketBuf::new();
    assert!(service.handle_directly(&forfeit, &mut again));
    assert_eq!(decode_all(&again).len(), 1, "once per result");
}

/// The survivor of a match whose opponent's client was killed (OBSERVED
/// 2026-10-08) asks for the result before it reports the forfeit. Its result
/// scene advances once any answer to `CMD_GET_GAMEADDPOINT` arrives (READ,
/// 0x7c1e00 state 2 sets 0x16f2ad1, polled at 0x95c86f), and the report
/// machine goes on once `CMD_SET_FORFEITEDGAMEEND` is answered with
/// `result="NOERR"` (READ, 0x7c1f80 state 2, compare at 0x753a50).
#[test]
fn a_pes2010_survivor_is_answered_to_both_its_requests() {
    let service = LobbyProfile::menu_and_rooms(Title::Pes2010, MenuHandler::default());
    let conn = ConnId(31);
    let _ = service.parse(conn, &packet("CMD_GET_GAMEADDPOINT", 21, &[], &[]));
    let forfeit = packet("CMD_SET_FORFEITEDGAMEEND", 22, &[], &[]);
    let mut direct = PacketBuf::new();
    let handled = service.handle_directly(&forfeit, &mut direct);
    let command = service.parse(conn, &forfeit);
    let acked = decode_all(&direct);
    let ack_in_catalog = handled
        && acked.len() == 1
        && acked[0].command() == Some("CMD_SET_FORFEITEDGAMEEND")
        && acked[0].text("result") == Some("NOERR");
    assert!(
        ack_in_catalog || matches!(command, Parsed::Command(_)),
        "the forfeit report is answered directly or routed: {command:?}"
    );
    let result = Message::MatchResult {
        room: RoomId(3),
        winner: Some(pes_world::model::Side::Home),
        reason: pes_world::command::MatchEndReason::Forfeited,
        score: Default::default(),
        home: Some(ProfileId(1)),
        away: Some(ProfileId(2)),
        lines: Vec::new(),
        session: None,
    };
    let mut out = PacketBuf::new();
    service.render_for(conn, UNCORRELATED, &result, &mut out);
    let replies = decode_all(&out);
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert_eq!(replies[0].command(), Some("CMD_GET_GAMEADDPOINT"));
    assert_eq!(replies[0].num(envelope::RQID), Some(21));
    assert_eq!(replies[0].text("result"), Some("NOERR"));
    assert_eq!(replies[0].text("gameend_reason"), Some("DISCONN_FORFEITED"));
}

/// A connection served as PES 2013 (the default of a shared port) that cancels
/// with the plain `CMD_CANCEL_STARTQUICKMATCH` of PES 2010 to PES 2012 was
/// answered `ERR_REFUSED` by the catalog (OBSERVED, live run). It reaches the
/// World now, and is answered under its own name, also when it was not
/// searching.
#[test]
fn a_plain_quick_match_cancel_reaches_the_world_and_is_answered_noerr() {
    use pes_world::command::{Operation, Reject};
    let s = profile_service();
    let conn = ConnId(9_100_001);
    let p = packet("CMD_CANCEL_STARTQUICKMATCH", 7, &[], &[]);
    match s.parse(conn, &p) {
        Parsed::Command(Command::CancelQuickMatch { conn: c }) => assert_eq!(c, conn),
        other => panic!("expected a cancel, got {other:?}"),
    }
    let bridge = pes_era_keyvalue::bridge::WorldBridge::default().with_list_watches();
    for message in [
        Message::QuickMatchCancelled,
        Message::Rejected {
            operation: Operation::CancelQuickMatch,
            reason: Reject::NotSearching,
        },
    ] {
        let out = bridge.render_to(Some(conn), &message);
        assert_eq!(out.len(), 1, "{message:?}");
        assert_eq!(out[0].command(), Some("CMD_CANCEL_STARTQUICKMATCH"));
        assert_eq!(out[0].text(envelope::RESULT), Some("NOERR"));
    }
    // The correlation finds the plain-named cancel the connection has parked.
    let mut parked = Parked::default();
    parked.park("CMD_CANCEL_STARTQUICKMATCH", 7);
    use pes_runtime::TitleProfile as _;
    let _ = &s;
    assert_eq!(
        pes_era_keyvalue::service::ContextHandler::correlation(
            &bridge,
            &parked,
            &Message::Rejected {
                operation: Operation::CancelQuickMatch,
                reason: Reject::NotSearching,
            },
        ),
        7
    );
}
